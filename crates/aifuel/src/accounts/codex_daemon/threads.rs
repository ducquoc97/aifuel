use std::{
    os::unix::net::UnixStream,
    path::Path,
    time::{Duration, Instant},
};
use tungstenite::{Message, WebSocket};

pub(super) fn latest_thread(endpoint: &Path, cwd: &Path) -> Result<Option<String>, String> {
    let Some(cwd) = cwd.to_str() else {
        return Ok(None);
    };
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut ws =
        connect(endpoint, deadline).map_err(|e| format!("could not inspect Codex history: {e}"))?;
    initialize(&mut ws, deadline, "aifuel-resume")?;

    for (sequence, use_state_db_only) in (2_u64..).zip([true, false]) {
        let params = serde_json::json!({
            "currentAccountOnly": false,
            "cursor": null,
            "limit": 1,
            "modelProviders": [],
            "sortKey": "updated_at",
            "sortDirection": "desc",
            "sourceKinds": ["cli", "vscode"],
            "archived": false,
            "cwd": cwd,
            "useStateDbOnly": use_state_db_only,
        });
        let page = rpc(&mut ws, sequence, deadline, "thread/list", params);
        let page = match page {
            Ok(page) => page,
            Err(_) if use_state_db_only => continue,
            Err(error) => return Err(error),
        };
        let threads = page
            .get("data")
            .and_then(serde_json::Value::as_array)
            .ok_or("Codex did not return its saved threads")?;
        let Some(thread) = threads.first() else {
            continue;
        };
        let id = thread
            .get("id")
            .and_then(serde_json::Value::as_str)
            .filter(|id| is_thread_id(id))
            .ok_or("Codex returned an invalid thread ID")?;
        let path = thread
            .get("path")
            .and_then(serde_json::Value::as_str)
            .map(Path::new);
        if path.is_some_and(|path| path.is_absolute() && rollout_exists(path)) {
            return Ok(Some(id.to_owned()));
        }
    }

    Ok(None)
}

fn rollout_exists(path: &Path) -> bool {
    path.is_file()
        || (path
            .extension()
            .is_some_and(|extension| extension == "jsonl")
            && path.with_extension("jsonl.zst").is_file())
}

pub(super) fn preserve_threads(backend: &Path) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut ws =
        connect(backend, deadline).map_err(|e| format!("could not inspect Codex threads: {e}"))?;
    initialize(&mut ws, deadline, "aifuel-switch")?;
    let mut cursor: Option<String> = None;
    let mut sequence = 2_u64;
    loop {
        let page = rpc(
            &mut ws,
            sequence,
            deadline,
            "thread/loaded/list",
            serde_json::json!({"cursor":cursor}),
        )?;
        sequence += 1;
        let threads = page
            .get("data")
            .and_then(serde_json::Value::as_array)
            .ok_or("Codex did not return its loaded threads")?;
        for thread in threads {
            let id = thread
                .as_str()
                .ok_or("Codex returned an invalid thread id")?;
            let read =
                |ws: &mut tungstenite::WebSocket<UnixStream>, sequence: u64, include: bool| {
                    rpc(
                        ws,
                        sequence,
                        deadline,
                        "thread/read",
                        serde_json::json!({"threadId":id,"includeTurns":include}),
                    )
                };
            let mut snapshot = read(&mut ws, sequence, false)?;
            sequence += 1;
            let thread = snapshot
                .get("thread")
                .ok_or("Codex did not return thread state")?;
            if thread.get("ephemeral").and_then(serde_json::Value::as_bool) != Some(false) {
                if thread
                    .get("threadSource")
                    .and_then(serde_json::Value::as_str)
                    == Some("thread_title")
                {
                    if thread
                        .pointer("/status/type")
                        .and_then(serde_json::Value::as_str)
                        == Some("idle")
                    {
                        continue;
                    }
                    return Err("Codex is generating a thread title; retry when it finishes".into());
                }
                return Err("cannot switch while an ephemeral Codex thread is open".into());
            }
            if thread
                .pointer("/status/type")
                .and_then(serde_json::Value::as_str)
                != Some("idle")
            {
                return Err("Codex has active work; retry the switch when it finishes".into());
            }
            let persisted = |snapshot: &serde_json::Value| {
                snapshot
                    .pointer("/thread/path")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|path| Path::new(path).is_file())
            };
            if !persisted(&snapshot) {
                // Codex 0.174 may persist a new thread before returning an
                // unsupported-history error, so verify the file afterward.
                let _ = read(&mut ws, sequence, true);
                sequence += 1;
                snapshot = read(&mut ws, sequence, false)?;
                sequence += 1;
                if !persisted(&snapshot) {
                    return Err("Codex could not save an open thread; switch canceled".into());
                }
            }
        }
        cursor = page
            .get("nextCursor")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        if cursor.is_none() {
            return Ok(());
        }
    }
}

fn rpc(
    ws: &mut tungstenite::WebSocket<UnixStream>,
    id: u64,
    deadline: Instant,
    method: &str,
    params: serde_json::Value,
) -> Result<serde_json::Value, String> {
    set_deadline(ws, deadline)?;
    let message = serde_json::json!({"id":id,"method":method,"params":params});
    ws.send(tungstenite::Message::Text(message.to_string().into()))
        .map_err(|e| e.to_string())?;
    loop {
        set_deadline(ws, deadline)?;
        let message = match ws.read() {
            Ok(message) => message,
            Err(tungstenite::Error::Io(error))
                if error.kind() == std::io::ErrorKind::WouldBlock =>
            {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            Err(error) => return Err(format!("Codex {method} failed: {error}")),
        };
        let tungstenite::Message::Text(text) = message else {
            continue;
        };
        let response: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        if response.get("method").is_some()
            || response.get("id").and_then(serde_json::Value::as_u64) != Some(id)
        {
            continue;
        }
        return response
            .get("result")
            .cloned()
            .ok_or_else(|| format!("Codex {method} was rejected"));
    }
}

fn set_deadline(ws: &tungstenite::WebSocket<UnixStream>, deadline: Instant) -> Result<(), String> {
    let remaining = deadline
        .checked_duration_since(Instant::now())
        .filter(|duration| !duration.is_zero())
        .ok_or("Codex thread inspection timed out")?;
    ws.get_ref()
        .set_read_timeout(Some(remaining))
        .map_err(|e| e.to_string())?;
    ws.get_ref()
        .set_write_timeout(Some(remaining))
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn connect(backend: &Path, deadline: Instant) -> Result<WebSocket<UnixStream>, String> {
    let stream = UnixStream::connect(backend).map_err(|e| e.to_string())?;
    stream.set_nonblocking(true).map_err(|e| e.to_string())?;
    let handshake = tungstenite::client("ws://localhost", stream);
    match handshake {
        Ok((ws, _)) => Ok(ws),
        Err(tungstenite::HandshakeError::Failure(error)) => Err(error.to_string()),
        Err(tungstenite::HandshakeError::Interrupted(mut handshake)) => loop {
            if Instant::now() >= deadline {
                return Err("Codex thread inspection timed out".into());
            }
            std::thread::sleep(Duration::from_millis(5));
            match handshake.handshake() {
                Ok((ws, _)) => break Ok(ws),
                Err(tungstenite::HandshakeError::Failure(error)) => break Err(error.to_string()),
                Err(tungstenite::HandshakeError::Interrupted(next)) => handshake = next,
            }
        },
    }
}

fn initialize(ws: &mut WebSocket<UnixStream>, deadline: Instant, name: &str) -> Result<(), String> {
    rpc(
        ws,
        1,
        deadline,
        "initialize",
        serde_json::json!({
            "clientInfo": {"name":name, "version":"0.1"},
            "capabilities": {"experimentalApi":true}
        }),
    )?;
    ws.send(Message::Text(
        serde_json::json!({"method":"initialized"})
            .to_string()
            .into(),
    ))
    .map_err(|e| e.to_string())
}

fn is_thread_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(index, byte)| {
            if [8, 13, 18, 23].contains(&index) {
                *byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    #[test]
    fn non_utf8_working_directory_skips_cross_account_lookup() {
        let cwd = Path::new(&OsString::from_vec(b"/tmp/project-\xff".to_vec())).to_path_buf();

        assert!(cwd.to_str().is_none());
        assert_eq!(
            latest_thread(Path::new("missing-socket"), &cwd).unwrap(),
            None
        );
    }
}

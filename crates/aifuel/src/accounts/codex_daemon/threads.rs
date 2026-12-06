use nix::{
    errno::Errno,
    sys::socket::{AddressFamily, SockFlag, SockType, UnixAddr, connect as unix_connect, socket},
};
use std::{
    io,
    os::{fd::AsRawFd, unix::net::UnixStream},
    path::Path,
    time::{Duration, Instant},
};
use tungstenite::{Message, WebSocket};

#[derive(Debug, PartialEq)]
pub(super) struct ThreadCandidate {
    pub(super) id: String,
    pub(super) rollout: std::path::PathBuf,
}

pub(super) fn latest_thread_candidate(
    endpoint: &Path,
    cwd: &Path,
    use_state_db_only: bool,
    deadline: Instant,
) -> Result<Option<ThreadCandidate>, String> {
    let Some(cwd) = cwd.to_str() else {
        return Ok(None);
    };
    let mut ws =
        connect(endpoint, deadline).map_err(|e| format!("could not inspect Codex history: {e}"))?;
    initialize(&mut ws, deadline, "aifuel-resume")?;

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
    let page = rpc(&mut ws, 2, deadline, "thread/list", params)?;
    let threads = page
        .get("data")
        .and_then(serde_json::Value::as_array)
        .ok_or("Codex did not return its saved threads")?;
    let Some(thread) = threads.first() else {
        return Ok(None);
    };
    let id = thread
        .get("id")
        .and_then(serde_json::Value::as_str)
        .filter(|id| is_thread_id(id))
        .ok_or("Codex returned an invalid thread ID")?;
    let rollout = thread
        .get("path")
        .and_then(serde_json::Value::as_str)
        .map(Path::new)
        .filter(|path| path.is_absolute());
    Ok(rollout.map(|rollout| ThreadCandidate {
        id: id.to_owned(),
        rollout: rollout.to_path_buf(),
    }))
}

pub(super) fn rollout_exists(path: &Path) -> bool {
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
    let stream = connect_socket(backend, deadline).map_err(|e| e.to_string())?;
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

pub(super) fn connect_socket(backend: &Path, deadline: Instant) -> io::Result<UnixStream> {
    let address =
        UnixAddr::new(backend).map_err(|error| io::Error::from_raw_os_error(error as i32))?;
    let socket = socket(
        AddressFamily::Unix,
        SockType::Stream,
        SockFlag::SOCK_NONBLOCK | SockFlag::SOCK_CLOEXEC,
        None,
    )
    .map_err(|error| io::Error::from_raw_os_error(error as i32))?;
    match unix_connect(socket.as_raw_fd(), &address) {
        Ok(()) => {}
        Err(Errno::EINPROGRESS | Errno::EALREADY | Errno::EINTR | Errno::EAGAIN) => {
            wait_for_socket_connect(socket.as_raw_fd(), deadline)?;
        }
        Err(error) => return Err(io::Error::from_raw_os_error(error as i32)),
    }
    Ok(UnixStream::from(socket))
}

fn wait_for_socket_connect(fd: std::os::fd::RawFd, deadline: Instant) -> io::Result<()> {
    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .filter(|remaining| !remaining.is_zero())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::TimedOut, "Codex socket connect timed out")
            })?;
        let timeout_ms = remaining.as_millis().clamp(1, i32::MAX as u128) as i32;
        let mut descriptor = nix::libc::pollfd {
            fd,
            events: nix::libc::POLLOUT,
            revents: 0,
        };
        let ready = unsafe { nix::libc::poll(&mut descriptor, 1, timeout_ms) };
        if ready == 0 {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Codex socket connect timed out",
            ));
        }
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }

        let mut socket_error: nix::libc::c_int = 0;
        let mut length = std::mem::size_of_val(&socket_error) as nix::libc::socklen_t;
        let result = unsafe {
            nix::libc::getsockopt(
                fd,
                nix::libc::SOL_SOCKET,
                nix::libc::SO_ERROR,
                &mut socket_error as *mut _ as *mut nix::libc::c_void,
                &mut length,
            )
        };
        if result < 0 {
            return Err(io::Error::last_os_error());
        }
        if socket_error != 0 {
            return Err(io::Error::from_raw_os_error(socket_error));
        }
        return Ok(());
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
            latest_thread_candidate(
                Path::new("missing-socket"),
                &cwd,
                true,
                Instant::now() + Duration::from_secs(3),
            )
            .unwrap(),
            None
        );
    }
}

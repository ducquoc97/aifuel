use std::{
    collections::HashSet,
    io,
    os::unix::net::{UnixListener, UnixStream},
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tungstenite::{Error, Message, WebSocket};

#[derive(Default)]
struct State {
    frozen: bool,
    pending: usize,
    connections: usize,
    uncertain: bool,
}

#[derive(Clone, Default)]
pub(super) struct Gate(Arc<Mutex<State>>);

pub(super) struct Freeze(Gate);

impl Drop for Freeze {
    fn drop(&mut self) {
        self.0.0.lock().unwrap().frozen = false;
    }
}

impl Gate {
    pub(super) fn wait_disconnected(&self) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(15);
        while self.0.lock().unwrap().connections != 0 {
            if Instant::now() >= deadline {
                return Err("Codex clients did not disconnect from the previous server".into());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    pub(super) fn freeze(&self) -> Result<Freeze, String> {
        {
            let mut state = self.0.lock().unwrap();
            if state.frozen || state.uncertain {
                return Err(
                    "cannot safely pause Codex requests; restart the managed server".into(),
                );
            }
            state.frozen = true;
        }
        let guard = Freeze(self.clone());
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.0.lock().unwrap().pending != 0 {
            if Instant::now() >= deadline {
                return Err("Codex has pending requests; retry after they finish".into());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if self.0.lock().unwrap().uncertain {
            return Err("a Codex connection closed with a request pending".into());
        }
        Ok(guard)
    }
}

pub(super) fn start(public: &Path, backend: &Path) -> Result<Gate, String> {
    let listener =
        UnixListener::bind(public).map_err(|e| format!("could not bind Codex proxy: {e}"))?;
    let gate = Gate::default();
    let shared = gate.clone();
    let backend = backend.to_owned();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            let gate = shared.clone();
            let backend = backend.clone();
            {
                let mut state = gate.0.lock().unwrap();
                if state.frozen {
                    continue;
                }
                state.connections += 1;
            }
            std::thread::spawn(move || {
                let _ = relay(stream, &backend, &gate);
                gate.0.lock().unwrap().connections -= 1;
            });
        }
    });
    Ok(gate)
}

fn relay(stream: UnixStream, backend: &Path, gate: &Gate) -> Result<(), String> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(5))).ok();
    let mut client = tungstenite::accept(stream).map_err(|e| e.to_string())?;
    let server_stream = UnixStream::connect(backend).map_err(|e| e.to_string())?;
    server_stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .ok();
    server_stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .ok();
    let (mut server, _) =
        tungstenite::client("ws://localhost", server_stream).map_err(|e| e.to_string())?;
    client
        .get_mut()
        .set_nonblocking(true)
        .map_err(|e| e.to_string())?;
    server
        .get_mut()
        .set_nonblocking(true)
        .map_err(|e| e.to_string())?;
    let mut pending = HashSet::new();
    let result = relay_loop(&mut client, &mut server, gate, &mut pending);
    if !pending.is_empty() {
        let mut state = gate.0.lock().unwrap();
        state.pending -= pending.len();
        state.uncertain = true;
    }
    result
}

fn relay_loop(
    client: &mut WebSocket<UnixStream>,
    server: &mut WebSocket<UnixStream>,
    gate: &Gate,
    pending: &mut HashSet<String>,
) -> Result<(), String> {
    loop {
        match client.read() {
            Ok(Message::Text(text)) => {
                let value: serde_json::Value =
                    serde_json::from_str(&text).map_err(|_| "invalid client JSON-RPC message")?;
                if !value.is_object() {
                    return Err("unsupported client JSON-RPC batch".into());
                }
                if value.get("method").is_some() {
                    let mut state = gate.0.lock().unwrap();
                    if state.frozen {
                        if let Some(id) = value.get("id") {
                            let reply = serde_json::json!({"id":id,"error":{"code":-32001,"message":"Codex account switch in progress; retry"}});
                            send(client, Message::Text(reply.to_string().into()))?;
                        } else if matches!(
                            value.get("method").and_then(serde_json::Value::as_str),
                            Some("initialized" | "$/cancelRequest")
                        ) {
                            send(server, Message::Text(text))?;
                        } else {
                            return Err("unsupported notification during account switch".into());
                        }
                        continue;
                    }
                    if let Some(id) = value.get("id") {
                        let id = id.to_string();
                        if !pending.insert(id) {
                            return Err("duplicate client request id".into());
                        }
                        state.pending += 1;
                    }
                    send(server, Message::Text(text))?;
                } else {
                    send(server, Message::Text(text))?;
                }
            }
            Ok(Message::Close(_)) => return Ok(()),
            Ok(Message::Ping(_)) | Ok(Message::Pong(_)) => {}
            Ok(_) => return Err("unsupported client WebSocket message".into()),
            Err(e) if would_block(&e) => {}
            Err(Error::ConnectionClosed | Error::AlreadyClosed) => return Ok(()),
            Err(e) => return Err(e.to_string()),
        }
        match server.read() {
            Ok(Message::Text(text)) => {
                let value: serde_json::Value =
                    serde_json::from_str(&text).map_err(|_| "invalid server JSON-RPC message")?;
                if !value.is_object() {
                    return Err("unsupported server JSON-RPC batch".into());
                }
                if value.get("method").is_none() {
                    if let Some(id) = value.get("id") {
                        if pending.remove(&id.to_string()) {
                            gate.0.lock().unwrap().pending -= 1;
                        }
                    }
                }
                send(client, Message::Text(text))?;
            }
            Ok(Message::Close(_)) => return Ok(()),
            Ok(Message::Ping(_)) | Ok(Message::Pong(_)) => {}
            Ok(_) => return Err("unsupported server WebSocket message".into()),
            Err(e) if would_block(&e) => {}
            Err(Error::ConnectionClosed | Error::AlreadyClosed) => return Ok(()),
            Err(e) => return Err(e.to_string()),
        }
        flush(client)?;
        flush(server)?;
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn would_block(error: &Error) -> bool {
    matches!(error, Error::Io(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut))
}

fn send(ws: &mut WebSocket<UnixStream>, message: Message) -> Result<(), String> {
    match ws.send(message) {
        Ok(()) => Ok(()),
        Err(e) if would_block(&e) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

fn flush(ws: &mut WebSocket<UnixStream>) -> Result<(), String> {
    match ws.flush() {
        Ok(()) => Ok(()),
        Err(e) if would_block(&e) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn switch_gate_rejects_new_requests_until_unfrozen() {
        let path = std::env::temp_dir().join(format!("aifuel-proxy-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        let backend = path.join("backend.sock");
        let public = path.join("public.sock");
        let listener = UnixListener::bind(&backend).unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            for _ in 0..2 {
                let Message::Text(text) = ws.read().unwrap() else {
                    panic!("expected request")
                };
                let value: serde_json::Value = serde_json::from_str(&text).unwrap();
                ws.send(Message::Text(
                    json!({"id":value["id"],"result":{}}).to_string().into(),
                ))
                .unwrap();
            }
        });
        let gate = start(&public, &backend).unwrap();
        let stream = UnixStream::connect(&public).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let (mut client, _) = tungstenite::client("ws://localhost", stream).unwrap();
        let request = |id| {
            Message::Text(
                json!({"id":id,"method":"turn/start","params":{}})
                    .to_string()
                    .into(),
            )
        };
        client.send(request(1)).unwrap();
        let Message::Text(first) = client.read().unwrap() else {
            panic!("expected response")
        };
        assert!(
            serde_json::from_str::<serde_json::Value>(&first)
                .unwrap()
                .get("result")
                .is_some()
        );
        let frozen = gate.freeze().unwrap();
        client.send(request(2)).unwrap();
        let Message::Text(blocked) = client.read().unwrap() else {
            panic!("expected error")
        };
        assert!(
            serde_json::from_str::<serde_json::Value>(&blocked)
                .unwrap()
                .get("error")
                .is_some()
        );
        drop(frozen);
        client.send(request(3)).unwrap();
        let Message::Text(last) = client.read().unwrap() else {
            panic!("expected response")
        };
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&last).unwrap()["id"],
            3
        );
        server.join().unwrap();
        std::fs::remove_dir_all(path).unwrap();
    }
}

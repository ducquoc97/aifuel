use super::*;

pub(super) fn recover_orphan(store: &Store) -> Result<(), String> {
    let Ok(stream) = UnixStream::connect(backend(store)) else {
        return Ok(());
    };
    let owner = nix::sys::socket::getsockopt(&stream, nix::sys::socket::sockopt::PeerCredentials)
        .map_err(|e| format!("cannot identify orphan app-server: {e}"))?
        .pid() as u32;
    let environment = std::fs::read(format!("/proc/{owner}/environ"))
        .map_err(|e| format!("cannot inspect orphan app-server: {e}"))?;
    let login_root = root(store).join("logins");
    let owned = environment
        .split(|byte| *byte == 0)
        .filter_map(|field| field.strip_prefix(b"CODEX_HOME="))
        .filter_map(|field| std::str::from_utf8(field).ok())
        .any(|home| Path::new(home).starts_with(&login_root));
    if !owned {
        return Err("managed socket is owned by an unrelated process".into());
    }
    let status = Command::new("kill")
        .arg("-HUP")
        .arg(owner.to_string())
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("could not drain orphan app-server".into());
    }
    while super::super::fsutil::is_running(owner) {
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

pub(super) fn start_server(
    store: &Store,
    home: &Path,
    cancel: &AtomicBool,
) -> Result<Child, String> {
    if UnixStream::connect(backend(store)).is_ok() {
        return Err("another Codex app-server is already using the managed socket".into());
    }
    let marker_path = root(store).join("startup.pending");
    let marker = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker_path)
        .map_err(|e| {
            format!(
                "Codex startup recovery required ({}): {e}",
                marker_path.display()
            )
        })?;
    let _marker_guard = SocketGuard(marker_path);
    let url = format!("unix://{}", backend(store).display());
    let codex_binary = binary()?;
    let mut child = Command::new(&codex_binary)
        .args([
            "app-server",
            "-c",
            "cli_auth_credentials_store=\"file\"",
            "--listen",
            &url,
        ])
        .env_remove("TMUX")
        .env_remove("TMUX_PANE")
        .env_remove("CODEX_ACCESS_TOKEN")
        .env_remove("CODEX_API_KEY")
        .env_remove("OPENAI_API_KEY")
        .env("AIFUEL_CODEX_BIN", &codex_binary)
        .env("AIFUEL_CODEX_DAEMON", "1")
        .env("AIFUEL_CODEX_ENDPOINT", endpoint(store))
        .env("AIFUEL_CODEX_BACKEND_SOCKET", backend(store))
        .env("CODEX_HOME", home)
        .env(
            "CODEX_SQLITE_HOME",
            std::env::var_os("CODEX_SQLITE_HOME")
                .unwrap_or_else(|| store.home().join(".codex").into_os_string()),
        )
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|e| format!("could not start Codex app-server: {e}"))?;
    let mut marker = marker;
    writeln!(marker, "{}", child.id()).map_err(|e| {
        let _ = child.kill();
        let _ = child.wait();
        format!("could not record Codex startup: {e}")
    })?;
    marker.sync_all().map_err(|e| {
        let _ = child.kill();
        let _ = child.wait();
        format!("could not persist Codex startup: {e}")
    })?;
    loop {
        if cancel.load(Ordering::SeqCst) {
            child
                .kill()
                .map_err(|e| format!("could not stop startup: {e}"))?;
            child
                .wait()
                .map_err(|e| format!("could not reap startup: {e}"))?;
            return Err("Codex server startup was canceled".into());
        }
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return Err(format!("Codex app-server exited during startup: {status}"));
        }
        if let Ok(stream) = UnixStream::connect(backend(store)) {
            let Ok(peer) =
                nix::sys::socket::getsockopt(&stream, nix::sys::socket::sockopt::PeerCredentials)
            else {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            };
            let owner = peer.pid() as u32;
            if !super::super::fsutil::process_tree(child.id()).contains(&owner) {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
            stream.set_write_timeout(Some(Duration::from_secs(2))).ok();
            if let Ok((mut ws, _)) = tungstenite::client("ws://localhost", stream) {
                let request = serde_json::json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"aifuel","version":"0.1"}}});
                if ws
                    .send(tungstenite::Message::Text(request.to_string().into()))
                    .is_ok()
                {
                    if let Ok(tungstenite::Message::Text(reply)) = ws.read() {
                        if serde_json::from_str::<serde_json::Value>(&reply)
                            .ok()
                            .is_some_and(|v| v.get("result").is_some())
                        {
                            return Ok(child);
                        }
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub(super) fn switch_server(
    store: &Store,
    child: &mut Child,
    running_home: &mut PathBuf,
    id: &str,
    gate: &proxy::Gate,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let home = checked_home(store, id)?;
    let active = store
        .active(Provider::Codex)?
        .ok_or("default Codex login is not registered")?;
    if active.id != id {
        return Err("default Codex account changed during the switch".into());
    }
    if *running_home == home && startup::server_is_ready(store, child)? {
        return Ok(());
    }
    let old_home = running_home.clone();
    drain_server(store, child)?;
    gate.wait_disconnected()?;
    if cancel.load(Ordering::SeqCst) {
        return Err("Codex switch canceled while stopping".into());
    }
    match start_server(store, &home, cancel) {
        Ok(next) => {
            *child = next;
            *running_home = home;
            Ok(())
        }
        Err(error) if error.starts_with("UNCERTAIN:") => Err(error),
        Err(error) if cancel.load(Ordering::SeqCst) => Err(error),
        Err(error) if home == old_home => Err(error),
        Err(error) => match start_server(store, &old_home, cancel) {
            Ok(previous) => {
                *child = previous;
                Err(format!("{error}; previous server restored"))
            }
            Err(restore) => Err(format!(
                "{error}; previous server could not restart: {restore}"
            )),
        },
    }
}

pub(super) fn drain_server(store: &Store, child: &mut Child) -> Result<(), String> {
    if child
        .try_wait()
        .map_err(|e| format!("could not check Codex server: {e}"))?
        .is_some()
    {
        return Ok(());
    }
    let stream = UnixStream::connect(backend(store))
        .map_err(|e| format!("cannot contact app-server: {e}"))?;
    let owner = nix::sys::socket::getsockopt(&stream, nix::sys::socket::sockopt::PeerCredentials)
        .map_err(|e| format!("cannot identify app-server: {e}"))?
        .pid() as u32;
    if !super::super::fsutil::process_tree(child.id()).contains(&owner) {
        return Err("managed socket belongs to a different process".into());
    }
    let status = Command::new("kill")
        .arg("-HUP")
        .arg(owner.to_string())
        .status()
        .map_err(|e| format!("could not drain Codex server: {e}"))?;
    if !status.success() {
        return Err("could not drain Codex server".into());
    }
    let status = child
        .wait()
        .map_err(|e| format!("could not wait for Codex server: {e}"))?;
    if !status.success() {
        return Err(format!("Codex launcher exited during drain: {status}"));
    }
    while super::super::fsutil::is_running(owner) {
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

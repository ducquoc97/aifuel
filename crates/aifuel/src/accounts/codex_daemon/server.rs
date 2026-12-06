use super::*;

type SwitchOutcome = (ServerGuard, PathBuf, Result<(), String>);

pub(super) fn transition(store: &Store, status: &str, account: &str) -> Result<(), String> {
    let value = serde_json::json!({"status":status,"account":account});
    super::super::fsutil::write_private(
        &root(store).join("transition.json"),
        value.to_string().as_bytes(),
    )
}

fn launch_switch(
    mut child: ServerGuard,
    mut home: PathBuf,
    id: String,
    gate: proxy::Gate,
    cancel: Arc<AtomicBool>,
) -> std::sync::mpsc::Receiver<SwitchOutcome> {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let ServerGuard(ref mut process, ref store) = child;
        let result = switch_server(store, process, &mut home, &id, &gate, &cancel);
        let _ = sender.send((child, home, result));
    });
    receiver
}

pub(super) fn serve(store: &Store) -> Result<u8, String> {
    if !cfg!(target_os = "linux") {
        return Err("managed Codex daemon requires Linux process inspection".into());
    }
    let version = Command::new("timeout")
        .arg("10s")
        .arg(binary()?)
        .arg("--version")
        .output()
        .map_err(|e| format!("could not get Codex version: {e}"))?;
    let text = String::from_utf8_lossy(&version.stdout);
    let minor = text
        .split_whitespace()
        .last()
        .and_then(|v| v.split('.').nth(1))
        .and_then(|v| v.parse::<u32>().ok());
    if !version.status.success() || minor != Some(174) {
        return Err("Codex 0.174 is required for verified graceful switching".into());
    }
    create_private_dir(&root(store))?;
    let daemon_lock = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(root(store).join("daemon.lock"))
        .map_err(|e| e.to_string())?;
    fs4::FileExt::try_lock(&daemon_lock)
        .map_err(|e| format!("managed Codex daemon already running: {e}"))?;
    transition(store, "starting", "")?;
    startup::validate_socket_paths(store)?;
    let startup_gate = switch_lock(store)?;
    let active = store
        .active(Provider::Codex)?
        .ok_or("save the active Codex account before starting the daemon")?;
    let home = checked_home(store, &active.id)?;
    create_private_dir(&root(store))?;
    if control(store).exists() {
        std::fs::remove_file(control(store))
            .map_err(|e| format!("could not remove stale control socket: {e}"))?;
    }
    let listener = UnixListener::bind(control(store))
        .map_err(|e| format!("could not bind Codex control socket: {e}"))?;
    let _socket = SocketGuard(control(store));
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let stopping = startup::stop_signal();
    drop(startup_gate);
    let Some(server) = startup::wait_startup(&listener, store, &home, &stopping)? else {
        return Ok(0);
    };
    let mut child = Some(server);
    if endpoint(store).exists() {
        std::fs::remove_file(endpoint(store))
            .map_err(|e| format!("could not remove stale Codex proxy socket: {e}"))?;
    }
    let gate = proxy::start(&endpoint(store), &backend(store))?;
    let _proxy_socket = SocketGuard(endpoint(store));
    let mut frozen = None;
    let mut pending: Option<(
        String,
        std::sync::mpsc::Receiver<SwitchOutcome>,
        Arc<AtomicBool>,
    )> = None;
    let mut next_recovery = Instant::now();
    let mut rollback = None;
    let mut running_home = home.clone();
    transition(store, "server-ready", &active.id)?;
    eprintln!("Managed Codex server started for {}", active.id);
    loop {
        let completed = match pending.as_ref() {
            Some((_, receiver, _)) => match receiver.try_recv() {
                Ok(outcome) => Some(outcome),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    return Err(
                        "Codex switch worker stopped unexpectedly; restart the daemon".into(),
                    );
                }
            },
            None => None,
        };
        if let Some((next, home, result)) = completed {
            let (id, _, _) = pending.take().expect("completed worker has a target");
            child = Some(next);
            running_home = home;
            match result {
                Ok(()) => {
                    transition(store, "server-ready", &id)?;
                    frozen = None;
                }
                Err(error) => {
                    rollback = Some(id.clone());
                    transition(store, "recovery-pending", &id)?;
                    eprintln!("managed Codex recovery pending: {error}");
                }
            }
        }
        if stopping.load(Ordering::SeqCst) {
            if let Some((_, _, cancel)) = &pending {
                if !cancel.swap(true, Ordering::SeqCst) {
                    transition(store, "stopping", "")?;
                }
            } else {
                drain_server(store, &mut child.as_mut().expect("server is owned").0)?;
                break;
            }
        }
        if frozen.is_some() && pending.is_none() && Instant::now() >= next_recovery {
            next_recovery = Instant::now() + Duration::from_secs(1);
            if let Some(_owner) = startup::try_switch_lock(store)? {
                if let Some(id) = rollback.as_deref() {
                    match startup::rollback_failed_switch(store, id, &running_home) {
                        Ok(()) => rollback = None,
                        Err(error) => {
                            eprintln!("managed Codex rollback pending: {error}");
                            continue;
                        }
                    }
                }
                match store.active(Provider::Codex) {
                    Ok(Some(active))
                        if account_home(store, &active.identity) == running_home
                            && startup::server_is_ready(
                                store,
                                &mut child.as_mut().expect("server is owned").0,
                            )? =>
                    {
                        transition(store, "server-ready", &active.id)?;
                        frozen = None;
                    }
                    Ok(Some(active)) => {
                        transition(store, "recovery-pending", &active.id)?;
                        let id = active.id;
                        let cancel = Arc::new(AtomicBool::new(false));
                        let receiver = launch_switch(
                            child.take().expect("server is owned"),
                            running_home.clone(),
                            id.clone(),
                            gate.clone(),
                            Arc::clone(&cancel),
                        );
                        pending = Some((id, receiver, cancel));
                    }
                    Ok(None) => {
                        eprintln!("managed Codex recovery pending: default login is not registered")
                    }
                    Err(error) => eprintln!("managed Codex recovery pending: {error}"),
                }
            }
        }
        if frozen.is_none()
            && let Some(server) = child.as_mut()
        {
            if let Some(status) = server.0.try_wait().map_err(|e| e.to_string())? {
                return Err(format!("Codex app-server launcher exited: {status}"));
            }
        }
        let mut stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            Err(error) => return Err(error.to_string()),
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .map_err(|e| e.to_string())?;
        let mut request = String::new();
        if BufReader::new(&stream).read_line(&mut request).is_err() {
            continue;
        }
        if request.trim() == "STOP" {
            if let Some((_, _, cancel)) = &pending {
                cancel.store(true, Ordering::SeqCst);
            }
            stopping.store(true, Ordering::SeqCst);
            transition(store, "stopping", "")?;
            let _ = stream.write_all(b"PENDING\n");
            continue;
        }
        let mut response_override = None;
        let result = if pending.is_some() {
            Err("account switch is still pending".into())
        } else if request.trim() == "PING" {
            if frozen.is_some()
                || !startup::server_is_ready(
                    store,
                    &mut child.as_mut().expect("server is owned").0,
                )?
            {
                Err("managed Codex server is not ready".into())
            } else {
                Ok(())
            }
        } else if request.trim() == "RENAME-CHECK" {
            if frozen.is_some() {
                Err("managed Codex recovery is pending".into())
            } else {
                Ok(())
            }
        } else if request.trim() == "CANCEL" {
            if startup::server_is_ready(store, &mut child.as_mut().expect("server is owned").0)? {
                frozen = None;
                Ok(())
            } else {
                Err("managed Codex recovery is pending".into())
            }
        } else if request.trim().starts_with("REMOVE-CHECK ") && frozen.is_some() {
            Err("managed Codex recovery is pending".into())
        } else if let Some(id) = request.trim().strip_prefix("REMOVE-CHECK ") {
            match store.find(Provider::Codex, id) {
                Ok(account) if account_home(store, &account.identity) == running_home => Err("cannot remove the login used by the managed Codex server; switch or stop it first".into()),
                Ok(_) => Ok(()),
                Err(error) => Err(error),
            }
        } else if let Some(id) = request.trim().strip_prefix("CHECK ") {
            match store.active(Provider::Codex) {
                Ok(Some(active)) if account_home(store, &active.identity) == running_home => {
                    checked_home(store, id).and_then(|_| {
                        let guard = gate.freeze()?;
                        threads::preserve_threads(&backend(store))?;
                        frozen = Some(guard);
                        Ok(())
                    })
                }
                Ok(_) => Err("default Codex login no longer matches the managed server".into()),
                Err(error) => Err(error),
            }
        } else {
            if frozen.is_some() {
                let id = request.trim().to_owned();
                transition(store, "pending", &id)?;
                let cancel = Arc::new(AtomicBool::new(false));
                let receiver = launch_switch(
                    child.take().expect("server is owned"),
                    running_home.clone(),
                    id.clone(),
                    gate.clone(),
                    Arc::clone(&cancel),
                );
                match receiver.recv_timeout(Duration::from_secs(1)) {
                    Ok((next, home, result)) => {
                        child = Some(next);
                        running_home = home;
                        match result {
                            Ok(()) => {
                                transition(store, "server-ready", &id)?;
                                frozen = None;
                                Ok(())
                            }
                            Err(error) => {
                                rollback = Some(id.clone());
                                transition(store, "recovery-pending", &id)?;
                                Err(error)
                            }
                        }
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        pending = Some((id, receiver, cancel));
                        response_override = Some("PENDING\n".to_owned());
                        Ok(())
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        return Err(
                            "Codex switch worker stopped unexpectedly; restart the daemon".into(),
                        );
                    }
                }
            } else {
                Err("Codex requests were not paused for this switch".into())
            }
        };
        let response = response_override.unwrap_or_else(|| match result {
            Ok(()) => "OK\n".to_owned(),
            Err(e) => format!("ERROR {e}\n"),
        });
        let _ = stream.write_all(response.as_bytes());
    }
    Ok(0)
}

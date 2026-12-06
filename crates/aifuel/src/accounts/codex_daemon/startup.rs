use super::*;

pub(super) fn stop_signal() -> Arc<AtomicBool> {
    let stopping = Arc::new(AtomicBool::new(false));
    let signal_stop = Arc::clone(&stopping);
    std::thread::spawn(move || {
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        runtime.block_on(async {
            use tokio::signal::unix::{signal, SignalKind};
            let (Ok(mut term), Ok(mut interrupt), Ok(mut hangup)) =
                (signal(SignalKind::terminate()), signal(SignalKind::interrupt()), signal(SignalKind::hangup()))
            else { return };
            tokio::select! { _ = term.recv() => (), _ = interrupt.recv() => (), _ = hangup.recv() => () }
            signal_stop.store(true, Ordering::SeqCst);
        });
    });
    stopping
}

pub(super) fn wait_startup(
    listener: &UnixListener,
    store: &Store,
    home: &Path,
    stopping: &AtomicBool,
) -> Result<Option<ServerGuard>, String> {
    let initial_store = Store::new(store.home.clone(), store.config_dir.clone());
    let initial_home = home.to_path_buf();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = recover_orphan(&initial_store)
            .and_then(|_| clear_finished_startup(&initial_store))
            .and_then(|_| {
                if worker_cancel.load(Ordering::SeqCst) {
                    return Err("Codex server startup was canceled".into());
                }
                start_server(&initial_store, &initial_home, &worker_cancel)
            })
            .map(|child| ServerGuard(child, initial_store));
        let _ = sender.send(result);
    });
    loop {
        if stopping.load(Ordering::SeqCst) {
            cancel.store(true, Ordering::SeqCst);
        }
        match receiver.try_recv() {
            Ok(Ok(mut server)) => {
                if cancel.load(Ordering::SeqCst) {
                    drain_server(store, &mut server.0)?;
                    return Ok(None);
                }
                return Ok(Some(server));
            }
            Ok(Err(_)) if cancel.load(Ordering::SeqCst) => return Ok(None),
            Ok(Err(error)) => return Err(error),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                return Err("Codex startup worker stopped unexpectedly".into());
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_read_timeout(Some(Duration::from_secs(1))).ok();
                let mut request = String::new();
                if BufReader::new(&stream).read_line(&mut request).is_ok() {
                    if request.trim() == "STOP" {
                        cancel.store(true, Ordering::SeqCst);
                        transition(store, "stopping", "")?;
                        let _ = stream.write_all(b"PENDING\n");
                    } else {
                        let _ = stream.write_all(b"ERROR managed Codex server is starting\n");
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(error) => return Err(error.to_string()),
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn clear_finished_startup(store: &Store) -> Result<(), String> {
    let marker = root(store).join("startup.pending");
    let value = match std::fs::read_to_string(&marker) {
        Ok(value) => value,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("cannot read startup recovery marker: {error}")),
    };
    let pid = value.trim().parse::<i32>().ok().filter(|pid| *pid > 1)
        .ok_or_else(|| format!("Codex startup recovery required: find app-server processes using CODEX_HOME under {}/logins and let their work finish; after confirming none remain, remove {} and retry serve", root(store).display(), marker.display()))?;
    // The child starts in its own process group. ESRCH proves that neither the
    // recorded process nor any of its descendants remain in that group.
    let result = unsafe { nix::libc::kill(-pid, 0) };
    if result == -1 && std::io::Error::last_os_error().raw_os_error() == Some(nix::libc::ESRCH) {
        std::fs::remove_file(&marker)
            .map_err(|e| format!("cannot clear startup recovery marker: {e}"))?;
        return Ok(());
    }
    Err(format!(
        "Codex startup recovery required: inspect managed process group {pid}; after confirming it has stopped, retry serve (marker: {})",
        marker.display()
    ))
}

pub(super) fn validate_socket_paths(store: &Store) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    for path in [control(store), endpoint(store), backend(store)] {
        if path.as_os_str().as_bytes().len() >= 108 {
            return Err(
                "managed Codex socket path is too long; move the AI Fuel configuration to a shorter directory before changing XDG_CONFIG_HOME"
                    .into(),
            );
        }
    }
    Ok(())
}

pub(super) fn ensure_no_orphan(store: &Store) -> Result<(), String> {
    if root(store)
        .join("startup.pending")
        .try_exists()
        .map_err(|e| e.to_string())?
        || UnixStream::connect(backend(store)).is_ok()
    {
        return Err("managed Codex recovery is required before changing accounts; restart the daemon to recover it".into());
    }
    Ok(())
}

pub(super) fn ensure_daemon_absent(store: &Store) -> Result<(), String> {
    let lock = match std::fs::OpenOptions::new()
        .write(true)
        .open(root(store).join("daemon.lock"))
    {
        Ok(lock) => Some(lock),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.to_string()),
    };
    if let Some(lock) = &lock {
        fs4::FileExt::try_lock(lock)
            .map_err(|_| "managed Codex daemon is starting or unavailable")?;
    }
    ensure_no_orphan(store)
}

pub(super) fn server_is_ready(store: &Store, child: &mut Child) -> Result<bool, String> {
    if child
        .try_wait()
        .map_err(|e| format!("could not inspect Codex server: {e}"))?
        .is_some()
    {
        return Ok(false);
    }
    let Ok(stream) = UnixStream::connect(backend(store)) else {
        return Ok(false);
    };
    let peer = nix::sys::socket::getsockopt(&stream, nix::sys::socket::sockopt::PeerCredentials)
        .map_err(|e| format!("cannot identify app-server: {e}"))?;
    Ok(super::super::fsutil::process_tree(child.id()).contains(&(peer.pid() as u32)))
}

pub(super) fn try_switch_lock(store: &Store) -> Result<Option<std::fs::File>, String> {
    create_private_dir(&root(store))?;
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(root(store).join("switch.lock"))
        .map_err(|e| e.to_string())?;
    match fs4::FileExt::try_lock(&file) {
        Ok(()) => Ok(Some(file)),
        Err(fs4::TryLockError::WouldBlock) => Ok(None),
        Err(error) => Err(format!("could not inspect Codex switch owner: {error}")),
    }
}

pub(super) fn rollback_failed_switch(
    store: &Store,
    failed_id: &str,
    previous_home: &Path,
) -> Result<(), String> {
    let failed = store.find(Provider::Codex, failed_id)?;
    let previous = store
        .load()?
        .accounts
        .into_iter()
        .find(|account| {
            account.provider == Provider::Codex
                && account_home(store, &account.identity) == previous_home
        })
        .ok_or("previous managed Codex account is no longer registered")?;
    match store.active(Provider::Codex)? {
        Some(active) if active.identity == previous.identity => Ok(()),
        Some(active) if active.identity == failed.identity => {
            super::super::switch::rollback_codex_locked(
                store,
                &failed.identity,
                &previous.id,
                &previous.identity,
            )
        }
        _ => Err("default Codex account changed during recovery".into()),
    }
}

pub(crate) fn preflight_rename(store: &Store) -> Result<(), String> {
    send(store, "RENAME-CHECK")?;
    Ok(())
}

pub(crate) fn preflight_remove(store: &Store, id: &str) -> Result<(), String> {
    send(store, &format!("REMOVE-CHECK {id}"))?;
    Ok(())
}

pub(crate) fn preflight(store: &Store, id: &str) -> Result<bool, String> {
    send(store, &format!("CHECK {id}"))
}

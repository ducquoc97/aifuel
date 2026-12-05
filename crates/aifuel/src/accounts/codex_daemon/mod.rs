mod arguments;
mod proxy;
mod startup;
pub(super) use startup::{preflight, preflight_remove, preflight_rename};
mod threads;
use super::{fsutil::create_private_dir, spec::Provider, store::Store};
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::{
        net::{UnixListener, UnixStream},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

struct SocketGuard(PathBuf);
impl Drop for SocketGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
struct ServerGuard(Child, Store);
impl Drop for ServerGuard {
    fn drop(&mut self) {
        let _ = drain_server(&self.1, &mut self.0);
    }
}

pub(super) fn switch_lock(store: &Store) -> Result<std::fs::File, String> {
    create_private_dir(&root(store))?;
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(root(store).join("switch.lock"))
        .map_err(|e| e.to_string())?;
    fs4::FileExt::lock(&file).map_err(|e| format!("could not lock Codex switches: {e}"))?;
    Ok(file)
}

fn binary() -> Result<std::ffi::OsString, String> {
    std::env::var_os("AIFUEL_CODEX_BIN").ok_or_else(|| {
        "set AIFUEL_CODEX_BIN to the native Codex executable (not a shell wrapper)".to_owned()
    })
}

fn root(store: &Store) -> PathBuf {
    store.config_dir.join("accounts/codex-daemon")
}
fn control(store: &Store) -> PathBuf {
    root(store).join("control.sock")
}
fn endpoint(store: &Store) -> PathBuf {
    root(store).join("app.sock")
}
fn backend(store: &Store) -> PathBuf {
    root(store).join("backend.sock")
}
fn account_home(store: &Store, identity: &str) -> PathBuf {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(identity.as_bytes());
    let name: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    root(store).join("logins").join(name)
}

fn checked_home(store: &Store, id: &str) -> Result<PathBuf, String> {
    let account = store.find(Provider::Codex, id)?;
    let home = account_home(store, &account.identity);
    let login = Provider::Codex
        .spec()
        .read_login(&Provider::Codex.spec().profile_layout(&home))?;
    if login.identity != account.identity {
        return Err(format!(
            "dedicated Codex login for {} belongs to another account",
            account.id
        ));
    }
    Ok(home)
}

pub(super) fn command(args: &[String]) -> Result<u8, String> {
    let store = Store::from_environment()?;
    match args {
        [cmd, id] if cmd == "login" => login(&store, id),
        [cmd] if cmd == "serve" => serve(&store),
        [cmd] if cmd == "status" => status(&store),
        [cmd] if cmd == "stop" => {
            match request(&store, "STOP")?.as_deref() {
                Some("OK") => println!("Managed Codex server stopped."),
                Some("PENDING") => println!("Stopping after current Codex work finishes."),
                None => return Err("managed Codex server is not running".into()),
                Some(error) => return Err(format!("could not stop managed Codex server: {error}")),
            }
            Ok(0)
        }
        [cmd, rest @ ..] if cmd == "run" => run_tui(&store, rest),
        _ => Err(
            "usage: aifuel account codex-daemon login ID | serve | status | stop | run [CODEX OPTIONS]"
                .into(),
        ),
    }
}

fn status(store: &Store) -> Result<u8, String> {
    let lock = match std::fs::OpenOptions::new()
        .write(true)
        .open(root(store).join("daemon.lock"))
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            println!("{{\"status\":\"stopped\"}}");
            return Ok(0);
        }
        Err(error) => return Err(error.to_string()),
    };
    match fs4::FileExt::try_lock(&lock) {
        Ok(()) => {
            let orphan = UnixStream::connect(backend(store)).is_ok()
                || root(store).join("startup.pending").exists();
            println!(
                "{}",
                serde_json::json!({"status":"stopped", "recoveryRequired":orphan})
            );
        }
        Err(fs4::TryLockError::WouldBlock) => {
            let value = std::fs::read_to_string(root(store).join("transition.json"))
                .unwrap_or_else(|_| "{\"status\":\"starting\"}".into());
            println!("{value}");
        }
        Err(error) => return Err(error.to_string()),
    }
    Ok(0)
}

fn login(store: &Store, id: &str) -> Result<u8, String> {
    let _gate = switch_lock(store)?;
    let account = store.find(Provider::Codex, id)?;
    let home = account_home(store, &account.identity);
    create_private_dir(&home)?;
    if home.join("auth.json").exists() {
        checked_home(store, &account.id)?;
        println!(
            "Dedicated Codex login already exists for {}; reusing it.",
            account.id
        );
        return Ok(0);
    }
    let shared = store.home().join(".codex");
    for directory in [
        "sessions",
        "archived_sessions",
        "skills",
        "prompts",
        "rules",
    ] {
        create_private_dir(&shared.join(directory))?;
    }
    for name in [
        "sessions",
        "archived_sessions",
        "config.toml",
        "AGENTS.md",
        "skills",
        "prompts",
        "rules",
        "hooks.json",
    ] {
        let source = shared.join(name);
        let target = home.join(name);
        if target.symlink_metadata().is_err() {
            std::os::unix::fs::symlink(&source, &target)
                .map_err(|e| format!("could not share {name}: {e}"))?;
        }
    }
    let status = Command::new(binary()?)
        .args(["-c", "cli_auth_credentials_store=\"file\"", "login"])
        .env_remove("CODEX_ACCESS_TOKEN")
        .env_remove("CODEX_API_KEY")
        .env_remove("OPENAI_API_KEY")
        .env("CODEX_HOME", &home)
        .status()
        .map_err(|e| format!("could not start codex login: {e}"))?;
    if !status.success() {
        quarantine_login(&home)?;
        return Ok(status.code().unwrap_or(1).clamp(0, 255) as u8);
    }
    if let Err(error) = checked_home(store, &account.id) {
        quarantine_login(&home)?;
        return Err(error);
    }
    println!("Dedicated Codex login ready for {}", account.id);
    Ok(0)
}

fn quarantine_login(home: &Path) -> Result<(), String> {
    let path = home.join("auth.json");
    if path.exists() {
        std::fs::rename(
            &path,
            home.join(format!("auth.rejected-{}.json", std::process::id())),
        )
        .map_err(|e| format!("could not preserve rejected login: {e}"))?;
    }
    Ok(())
}

fn run_tui(store: &Store, args: &[String]) -> Result<u8, String> {
    if !send(store, "PING")? {
        return Err("start `aifuel account codex-daemon serve` first".into());
    }
    let mut args = args.to_vec();
    let resume = arguments::resume_last(&args);
    let has_explicit_cwd = args.iter().any(|arg| {
        arg == "-C"
            || arg == "--cd"
            || arg.starts_with("--cd=")
            || (arg.starts_with("-C") && arg.len() > 2)
    });
    let needs_current_dir = !has_explicit_cwd
        || resume
            .as_ref()
            .is_some_and(|resume| resume.cwd.as_deref().is_none_or(|cwd| !cwd.is_absolute()));
    let current_dir = needs_current_dir
        .then(std::env::current_dir)
        .transpose()
        .map_err(|e| format!("could not determine current directory: {e}"))?;
    if let Some(resume) = resume {
        let cwd = arguments::resolve_resume_cwd(resume.cwd.clone(), current_dir.as_deref())?;
        let thread_id = threads::latest_thread(&endpoint(store), &cwd).map_err(|error| {
            format!(
                "could not resolve the latest Codex conversation; retry when the managed server is ready: {error}"
            )
        })?;
        if let Some(thread_id) = thread_id {
            resume.replace_with_thread_id(&mut args, thread_id);
        }
    }
    let remote = format!("unix://{}", endpoint(store).display());
    let mut command = Command::new(binary()?);
    command.arg("--remote").arg(remote);
    if !has_explicit_cwd {
        command
            .arg("--cd")
            .arg(current_dir.ok_or("could not determine current directory")?);
    }
    let status = command
        .args(args)
        .status()
        .map_err(|e| format!("could not start codex: {e}"))?;
    Ok(status.code().unwrap_or(1).clamp(0, 255) as u8)
}

fn recover_orphan(store: &Store) -> Result<(), String> {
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
    while super::fsutil::is_running(owner) {
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

fn start_server(store: &Store, home: &Path, cancel: &AtomicBool) -> Result<Child, String> {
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
    let mut child = Command::new(binary()?)
        .args([
            "app-server",
            "-c",
            "cli_auth_credentials_store=\"file\"",
            "--listen",
            &url,
        ])
        .env_remove("CODEX_ACCESS_TOKEN")
        .env_remove("CODEX_API_KEY")
        .env_remove("OPENAI_API_KEY")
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
            if !super::fsutil::process_tree(child.id()).contains(&owner) {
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

type SwitchOutcome = (ServerGuard, PathBuf, Result<(), String>);

fn transition(store: &Store, status: &str, account: &str) -> Result<(), String> {
    let value = serde_json::json!({"status":status,"account":account});
    super::fsutil::write_private(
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

fn serve(store: &Store) -> Result<u8, String> {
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
                if !cancel.swap(true, Ordering::SeqCst) { transition(store, "stopping", "")?; }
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
                    Ok(Some(active)) if account_home(store, &active.identity) == running_home
                        && startup::server_is_ready(store, &mut child.as_mut().expect("server is owned").0)? => {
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
            if frozen.is_some() || !startup::server_is_ready(store, &mut child.as_mut().expect("server is owned").0)? { Err("managed Codex server is not ready".into()) } else { Ok(()) }
        } else if request.trim() == "RENAME-CHECK" {
            if frozen.is_some() { Err("managed Codex recovery is pending".into()) } else { Ok(()) }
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


fn switch_server(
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

fn drain_server(store: &Store, child: &mut Child) -> Result<(), String> {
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
    if !super::fsutil::process_tree(child.id()).contains(&owner) {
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
    while super::fsutil::is_running(owner) {
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

pub(super) enum Follow {
    Absent,
    Complete,
    Pending,
}

pub(super) fn follow_switch(store: &Store, id: &str) -> Result<Follow, String> {
    match request(store, id)?.as_deref() {
        None => Ok(Follow::Absent),
        Some("OK") => Ok(Follow::Complete),
        Some("PENDING") => Ok(Follow::Pending),
        Some(response) => Err(format!("managed Codex switch failed: {response}")),
    }
}

pub(super) fn cancel_switch(store: &Store) {
    let _ = send(store, "CANCEL");
}

fn send(store: &Store, id: &str) -> Result<bool, String> {
    match request(store, id)?.as_deref() {
        None => Ok(false),
        Some("OK") => Ok(true),
        Some(response) => Err(format!("managed Codex switch failed: {response}")),
    }
}

fn request(store: &Store, id: &str) -> Result<Option<String>, String> {
    if !control(store).exists() {
        startup::ensure_daemon_absent(store)?;
        return Ok(None);
    }
    let mut stream = match UnixStream::connect(control(store)) {
        Ok(stream) => stream,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            startup::ensure_daemon_absent(store)?;
            return Ok(None);
        }
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
            let lock = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .open(root(store).join("daemon.lock"))
                .map_err(|e| e.to_string())?;
            fs4::FileExt::try_lock(&lock)
                .map_err(|_| "managed Codex daemon is starting or unavailable")?;
            startup::ensure_no_orphan(store)?;
            std::fs::remove_file(control(store))
                .map_err(|e| format!("could not remove stale control socket: {e}"))?;
            return Ok(None);
        }
        Err(e) => return Err(format!("could not contact managed Codex server: {e}")),
    };
    stream
        .set_read_timeout(Some(Duration::from_secs(3600)))
        .map_err(|e| e.to_string())?;
    writeln!(stream, "{id}").map_err(|e| e.to_string())?;
    let mut response = String::new();
    BufReader::new(stream)
        .read_line(&mut response)
        .map_err(|e| e.to_string())?;
    Ok(Some(response.trim().to_owned()))
}

mod lifecycle;
mod server;
mod tui;
use lifecycle::{drain_server, recover_orphan, start_server, switch_server};
use server::{serve, transition};
use tui::run_tui;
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
        .args([
            "-c",
            "cli_auth_credentials_store=\"file\"",
            "login",
            "--device-auth",
        ])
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

fn send_tui_request(store: &Store, id: &str) -> Result<bool, String> {
    match request_with_timeout(store, id, Some(Duration::from_secs(3)))?.as_deref() {
        None => Ok(false),
        Some("OK") => Ok(true),
        Some(response) => Err(format!("managed Codex server request failed: {response}")),
    }
}

fn request(store: &Store, id: &str) -> Result<Option<String>, String> {
    request_with_timeout(store, id, None)
}

fn request_with_timeout(
    store: &Store,
    id: &str,
    timeout: Option<Duration>,
) -> Result<Option<String>, String> {
    if !control(store).exists() {
        startup::ensure_daemon_absent(store)?;
        return Ok(None);
    }
    let connect_result = match timeout {
        Some(duration) => threads::connect_socket(&control(store), Instant::now() + duration),
        None => UnixStream::connect(control(store)),
    };
    let mut stream = match connect_result {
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
    if timeout.is_some() {
        stream
            .set_nonblocking(false)
            .map_err(|e| format!("could not configure managed Codex server request: {e}"))?;
    }
    let timeout = timeout.unwrap_or(Duration::from_secs(3600));
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    writeln!(stream, "{id}").map_err(|e| e.to_string())?;
    let mut response = String::new();
    BufReader::new(stream)
        .read_line(&mut response)
        .map_err(|e| e.to_string())?;
    Ok(Some(response.trim().to_owned()))
}

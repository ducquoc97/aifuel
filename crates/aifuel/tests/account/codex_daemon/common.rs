pub(super) use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{ffi::OsStrExt, fs::PermissionsExt, net::UnixStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[path = "../../support/test_directory.rs"]
mod test_directory;
pub(super) use test_directory::TestDirectory;

pub(super) fn cmd(home: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_aifuel"));
    c.env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("AIFUEL_CODEX_BIN", home.join("bin/codex"))
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", home.join("bin").display()),
        )
        .env_remove("CODEX_HOME")
        .env_remove("CODEX_SQLITE_HOME")
        .env_remove("AIFUEL_CODEX_DAEMON")
        .env_remove("AIFUEL_CODEX_ENDPOINT")
        .env_remove("AIFUEL_CODEX_BACKEND_SOCKET")
        .args(args);
    c
}

pub(super) fn ok(home: &Path, args: &[&str]) -> String {
    let out = cmd(home, args).output().unwrap();
    assert!(
        out.status.success(),
        "{:?}: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

pub(super) fn auth(account: &str, token: &str) -> String {
    format!(
        r#"{{"tokens":{{"account_id":"{account}","access_token":"{token}","refresh_token":"{token}-refresh"}}}}"#
    )
}

pub(super) struct Server(pub(super) Child, PathBuf);

impl Server {
    pub(super) fn new(child: Child, home: &Path) -> Self {
        Self(child, home.to_path_buf())
    }

    pub(super) fn stop(&mut self) -> Result<(), String> {
        if self
            .0
            .try_wait()
            .map_err(|error| error.to_string())?
            .is_none()
        {
            let control = self
                .1
                .join(".config/aifuel/accounts/codex-daemon/control.sock");
            let mut stream = UnixStream::connect(control).map_err(|error| error.to_string())?;
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .map_err(|error| error.to_string())?;
            stream
                .set_write_timeout(Some(Duration::from_secs(2)))
                .map_err(|error| error.to_string())?;
            writeln!(stream, "STOP").map_err(|error| error.to_string())?;
            let mut response = String::new();
            BufReader::new(stream)
                .read_line(&mut response)
                .map_err(|error| error.to_string())?;
            if !matches!(response.trim(), "OK" | "PENDING") {
                return Err(format!("unexpected daemon stop response: {response}"));
            }
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                if let Some(status) = self.0.try_wait().map_err(|error| error.to_string())? {
                    if !status.success() {
                        return Err(format!("daemon exited during cleanup: {status}"));
                    }
                    break;
                }
                if Instant::now() >= deadline {
                    return Err("daemon did not stop within ten seconds".into());
                }
                thread::sleep(Duration::from_millis(25));
            }
        }
        self.kill_fixture_codex()
    }

    fn kill_fixture_codex(&self) -> Result<(), String> {
        let backend = self
            .1
            .join(".config/aifuel/accounts/codex-daemon/backend.sock");
        let pid = UnixStream::connect(backend)
            .ok()
            .and_then(|stream| {
                nix::sys::socket::getsockopt(&stream, nix::sys::socket::sockopt::PeerCredentials)
                    .ok()
            })
            .map(|credentials| credentials.pid() as i32);
        let startup = self
            .1
            .join(".config/aifuel/accounts/codex-daemon/startup.pending");
        let startup_pid = fs::read_to_string(startup)
            .ok()
            .and_then(|value| value.trim().parse::<i32>().ok());
        for pid in [pid, startup_pid].into_iter().flatten() {
            if pid <= 1 || unsafe { nix::libc::getpgid(pid) } != pid {
                continue;
            }
            let command_line = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
            let fixture_path = self.1.as_os_str().as_bytes();
            if !command_line
                .windows(fixture_path.len())
                .any(|part| part == fixture_path)
            {
                continue;
            }
            if unsafe { nix::libc::kill(-pid, nix::libc::SIGKILL) } != 0 {
                let error = std::io::Error::last_os_error();
                if error.raw_os_error() != Some(nix::libc::ESRCH) {
                    return Err(error.to_string());
                }
            }
        }
        Ok(())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.stop();
        let _ = self.kill_fixture_codex();
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

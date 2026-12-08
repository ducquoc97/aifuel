use super::common::*;

#[test]
fn stuck_startup_allows_status_switch_rejection_and_stop() {
    let dir = TestDirectory::new("stuck");
    let home = dir.path();
    fs::create_dir_all(home.join(".codex")).unwrap();
    fs::create_dir_all(home.join("bin")).unwrap();
    fs::write(home.join(".codex/auth.json"), auth("a", "default-a")).unwrap();
    ok(home, &["account", "add", "codex", "--id", "a"]);
    fs::write(home.join(".codex/auth.json"), auth("b", "default-b")).unwrap();
    ok(home, &["account", "add", "codex", "--id", "b"]);
    fs::write(home.join(".codex/auth.json"), auth("a", "default-a")).unwrap();
    let fake = home.join("bin/codex");
    fs::write(
        &fake,
        r##"#!/usr/bin/python3
import os, sys, json, time
args = sys.argv[1:]
if args == ['--version']:
 print('codex-cli 0.174.0'); sys.exit(0)
if args[-2:] == ['login', '--device-auth']:
 with open(os.path.join(os.environ['CODEX_HOME'], 'auth.json'), 'w') as f:
  json.dump({'tokens':{'account_id':'a','access_token':'fake','refresh_token':'fake'}}, f)
 sys.exit(0)
if args[:1] == ['app-server']:
 open(os.path.join(os.environ['HOME'], 'startup-pid'), 'w').write(str(os.getpid()))
 while True: time.sleep(1)
"##,
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
    ok(home, &["account", "codex-daemon", "login", "a"]);
    let mut server = Server::new(
        cmd(home, &["account", "codex-daemon", "serve"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
        home,
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while !home.join("startup-pid").exists() {
        assert!(Instant::now() < deadline, "startup did not begin");
        thread::sleep(Duration::from_millis(20));
    }
    let pid: u32 = loop {
        if let Ok(pid) = fs::read_to_string(home.join("startup-pid"))
            .unwrap_or_default()
            .parse()
        {
            break pid;
        }
        assert!(Instant::now() < deadline, "startup pid was not written");
        thread::sleep(Duration::from_millis(20));
    };
    struct Cleanup(std::os::fd::OwnedFd);
    impl Cleanup {
        fn new(pid: u32, parent: u32) -> Self {
            use std::os::fd::FromRawFd;
            let fd = unsafe { nix::libc::syscall(nix::libc::SYS_pidfd_open, pid, 0) };
            assert!(
                fd >= 0,
                "pidfd_open failed: {}",
                std::io::Error::last_os_error()
            );
            let fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd as i32) };
            let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
            let ppid: u32 = stat
                .rsplit_once(')')
                .unwrap()
                .1
                .split_whitespace()
                .nth(1)
                .unwrap()
                .parse()
                .unwrap();
            assert_eq!(
                ppid, parent,
                "startup process is not the test supervisor's child"
            );
            Self(fd)
        }
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            use std::os::fd::AsRawFd;
            unsafe {
                nix::libc::syscall(
                    nix::libc::SYS_pidfd_send_signal,
                    self.0.as_raw_fd(),
                    nix::libc::SIGKILL,
                    std::ptr::null::<nix::libc::siginfo_t>(),
                    0,
                )
            };
        }
    }
    let _cleanup = Cleanup::new(pid, server.0.id());
    assert!(ok(home, &["account", "codex-daemon", "status"]).contains("starting"));
    let start = Instant::now();
    let switch = cmd(home, &["account", "switch", "codex", "a"])
        .output()
        .unwrap();
    assert!(!switch.status.success());
    assert!(start.elapsed() < Duration::from_secs(5));
    let start = Instant::now();
    assert!(ok(home, &["account", "codex-daemon", "stop"]).contains("Stopping"));
    while server.0.try_wait().unwrap().is_none() {
        assert!(start.elapsed() < Duration::from_secs(5), "stop hung");
        thread::sleep(Duration::from_millis(20));
    }
    assert!(ok(home, &["account", "codex-daemon", "status"]).contains("stopped"));
    assert!(
        !Path::new(&format!("/proc/{pid}")).exists(),
        "startup child was not reaped"
    );
    fs::remove_file(home.join("startup-pid")).unwrap();
    let mut crashed = Server::new(
        cmd(home, &["account", "codex-daemon", "serve"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
        home,
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while !home.join("startup-pid").exists() {
        assert!(Instant::now() < deadline, "second startup did not begin");
        thread::sleep(Duration::from_millis(20));
    }
    let orphan: u32 = loop {
        if let Ok(pid) = fs::read_to_string(home.join("startup-pid"))
            .unwrap_or_default()
            .parse()
        {
            break pid;
        }
        assert!(Instant::now() < deadline, "startup pid was not written");
        thread::sleep(Duration::from_millis(20));
    };
    let _orphan_cleanup = Cleanup::new(orphan, crashed.0.id());
    crashed.0.kill().unwrap();
    crashed.0.wait().unwrap();
    assert!(ok(home, &["account", "codex-daemon", "status"]).contains("\"recoveryRequired\":true"));
    let registry_path = home.join(".config/aifuel/accounts.json");
    let registry_before = fs::read(&registry_path).unwrap();
    let auth_before = fs::read(home.join(".codex/auth.json")).unwrap();
    let control = home.join(".config/aifuel/accounts/codex-daemon/control.sock");
    for missing_control in [false, true] {
        if missing_control {
            fs::remove_file(&control).unwrap();
        }
        for args in [
            vec!["account", "switch", "codex", "b"],
            vec!["account", "remove", "codex", "b"],
        ] {
            let output = cmd(home, &args).output().unwrap();
            assert!(!output.status.success(), "{args:?} unexpectedly succeeded");
            assert!(String::from_utf8_lossy(&output.stderr).contains("recovery"));
            assert_eq!(fs::read(&registry_path).unwrap(), registry_before);
            assert_eq!(
                fs::read(home.join(".codex/auth.json")).unwrap(),
                auth_before
            );
        }
    }
    let recovery = cmd(home, &["account", "codex-daemon", "serve"])
        .output()
        .unwrap();
    assert!(!recovery.status.success());
    assert!(String::from_utf8_lossy(&recovery.stderr).contains("startup recovery required"));
    assert_eq!(
        fs::read_to_string(home.join("startup-pid")).unwrap(),
        orphan.to_string()
    );
}

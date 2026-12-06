use super::common::*;

#[test]
fn managed_server_switches_dedicated_logins_without_copying_default_grants() {
    let dir = TestDirectory::new("codex-daemon");
    let home = dir.path();
    fs::create_dir_all(home.join(".codex")).unwrap();
    fs::create_dir_all(home.join("bin")).unwrap();
    assert!(ok(home, &["account", "codex-daemon", "status"]).contains("stopped"));
    fs::write(home.join(".codex/auth.json"), auth("a", "default-a")).unwrap();
    ok(home, &["account", "add", "codex", "--id", "a"]);
    fs::write(home.join(".codex/auth.json"), auth("b", "default-b")).unwrap();
    ok(home, &["account", "add", "codex", "--id", "b"]);
    let fake = home.join("bin/codex");
    fs::write(&fake, include_str!("fake_server.py")).unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(home.join("next-account"), "b").unwrap();
    ok(home, &["account", "codex-daemon", "login", "b"]);
    let mut server = Server::new(
        cmd(home, &["account", "codex-daemon", "serve"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
        home,
    );
    let socket = home.join(".config/aifuel/accounts/codex-daemon/control.sock");
    let until = Instant::now() + Duration::from_secs(15);
    while !socket.exists() {
        assert!(Instant::now() < until, "server did not start");
        thread::sleep(Duration::from_millis(25));
    }
    loop {
        let started = ok(home, &["account", "codex-daemon", "status"]);
        if started.contains("server-ready") {
            break;
        }
        assert!(Instant::now() < until, "server not ready: {started}");
        thread::sleep(Duration::from_millis(25));
    }
    let failed = cmd(home, &["account", "switch", "codex", "a"])
        .output()
        .unwrap();
    assert!(!failed.status.success());
    assert_eq!(
        fs::read_to_string(home.join(".codex/auth.json")).unwrap(),
        auth("b", "default-b")
    );
    fs::write(home.join("next-account"), "a").unwrap();
    ok(home, &["account", "codex-daemon", "login", "a"]);
    ok(home, &["account", "codex-daemon", "run"]);
    fs::write(home.join("title-state"), "active").unwrap();
    let title = cmd(home, &["account", "switch", "codex", "a"])
        .output()
        .unwrap();
    assert!(!title.status.success());
    assert!(String::from_utf8_lossy(&title.stderr).contains("generating a thread title"));
    fs::write(home.join("title-state"), "idle").unwrap();
    let lock = fs::OpenOptions::new()
        .write(true)
        .open(home.join(".config/aifuel/accounts/codex-daemon/switch.lock"))
        .unwrap();
    fs4::FileExt::lock(&lock).unwrap();
    let mut control = UnixStream::connect(&socket).unwrap();
    writeln!(control, "CHECK a").unwrap();
    let mut response = String::new();
    BufReader::new(control).read_line(&mut response).unwrap();
    assert_eq!(response.trim(), "OK");
    drop(lock);
    thread::sleep(Duration::from_millis(1400));
    ok(home, &["account", "switch", "codex", "a"]);
    fs::remove_file(home.join("title-state")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let status = ok(home, &["account", "codex-daemon", "status"]);
        if status.contains("server-ready") && status.contains("\"a\"") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "first switch did not complete: {status}"
        );
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        fs::read_to_string(home.join(".codex/sessions/blank.jsonl")).unwrap(),
        "saved thread"
    );
    let project_path = home.join("project");
    fs::create_dir_all(&project_path).unwrap();
    let project_args = home.join(".").join("project");
    let expected_cwd = fs::canonicalize(&project_path).unwrap();
    fs::write(
        home.join(".codex/sessions/resume-last.jsonl"),
        "saved conversation from the previous Codex account",
    )
    .unwrap();
    let project = project_args.to_str().unwrap();
    fs::write(home.join("expected-cwd"), expected_cwd.to_str().unwrap()).unwrap();
    ok(
        home,
        &[
            "account",
            "codex-daemon",
            "run",
            "--cd",
            project,
            "--model",
            "gpt-5.4",
            "--no-alt-screen",
            "resume",
            "--last",
        ],
    );
    let tui_args = fs::read_to_string(home.join("tui.log")).unwrap();
    assert!(tui_args.contains("resume 00000000-0000-4000-8000-000000000002"));
    assert!(!tui_args.contains("--last"));
    let list_params: serde_json::Value = serde_json::from_str(
        fs::read_to_string(home.join("thread-list.jsonl"))
            .unwrap()
            .lines()
            .last()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(list_params["currentAccountOnly"], false);
    assert_eq!(list_params["modelProviders"], serde_json::json!([]));
    assert_eq!(list_params["cwd"], expected_cwd.to_str().unwrap());
    assert_eq!(
        list_params["sourceKinds"],
        serde_json::json!(["cli", "vscode"])
    );
    let mut resume_from_cwd = cmd(
        home,
        &[
            "account",
            "codex-daemon",
            "run",
            "--no-alt-screen",
            "resume",
            "--last",
        ],
    );
    resume_from_cwd.current_dir(&project_path);
    let resumed = resume_from_cwd.output().unwrap();
    assert!(
        resumed.status.success(),
        "resume from the current directory failed: {}",
        String::from_utf8_lossy(&resumed.stderr)
    );
    let tui_args = fs::read_to_string(home.join("tui.log")).unwrap();
    assert!(tui_args.contains("--cd "));
    assert!(tui_args.contains(expected_cwd.to_str().unwrap()));
    assert!(tui_args.contains("resume 00000000-0000-4000-8000-000000000002"));
    let list_params: serde_json::Value = serde_json::from_str(
        fs::read_to_string(home.join("thread-list.jsonl"))
            .unwrap()
            .lines()
            .last()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(list_params["cwd"], expected_cwd.to_str().unwrap());
    let after_prompt_path = home.join("after-prompt-project");
    fs::create_dir_all(&after_prompt_path).unwrap();
    let expected_after_prompt_cwd = fs::canonicalize(&after_prompt_path).unwrap();
    fs::write(
        home.join("expected-cwd"),
        expected_after_prompt_cwd.to_str().unwrap(),
    )
    .unwrap();
    ok(
        home,
        &[
            "account",
            "codex-daemon",
            "run",
            "resume",
            "--last",
            "continue the previous conversation",
            "--cd",
            after_prompt_path.to_str().unwrap(),
        ],
    );
    let tui_args = fs::read_to_string(home.join("tui.log")).unwrap();
    assert!(tui_args.contains("resume 00000000-0000-4000-8000-000000000002"));
    assert!(tui_args.contains("continue the previous conversation"));
    assert!(tui_args.contains(expected_after_prompt_cwd.to_str().unwrap()));
    let list_params: serde_json::Value = serde_json::from_str(
        fs::read_to_string(home.join("thread-list.jsonl"))
            .unwrap()
            .lines()
            .last()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        list_params["cwd"],
        expected_after_prompt_cwd.to_str().unwrap()
    );
    fs::write(home.join("expected-cwd"), expected_cwd.to_str().unwrap()).unwrap();
    ok(
        home,
        &[
            "account",
            "codex-daemon",
            "run",
            "--cd",
            project,
            "resume",
            "--image",
            "first.png",
            "--last",
            "-",
        ],
    );
    let tui_args = fs::read_to_string(home.join("tui.log")).unwrap();
    assert!(
        tui_args.contains("resume 00000000-0000-4000-8000-000000000002 - --image first.png"),
        "Codex received unexpected resume arguments: {tui_args}"
    );
    let other_project = home.join("other-project");
    fs::create_dir_all(&other_project).unwrap();
    let other_project = other_project.to_str().unwrap();
    ok(
        home,
        &[
            "account",
            "codex-daemon",
            "run",
            "--cd",
            other_project,
            "resume",
            "--last",
        ],
    );
    let tui_args = fs::read_to_string(home.join("tui.log")).unwrap();
    assert!(tui_args.contains("resume --last"));
    assert!(!tui_args.contains("00000000-0000-4000-8000-000000000001"));
    let list_params: serde_json::Value = serde_json::from_str(
        fs::read_to_string(home.join("thread-list.jsonl"))
            .unwrap()
            .lines()
            .last()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(list_params["cwd"], other_project);
    let tui_args_before_invalid_id = fs::read_to_string(home.join("tui.log")).unwrap();
    fs::write(home.join("expected-cwd"), expected_cwd.to_str().unwrap()).unwrap();
    fs::write(home.join("bad-thread-id"), "").unwrap();
    let invalid_thread = cmd(
        home,
        &[
            "account",
            "codex-daemon",
            "run",
            "--cd",
            project,
            "resume",
            "--last",
        ],
    )
    .output()
    .unwrap();
    assert!(!invalid_thread.status.success());
    assert!(String::from_utf8_lossy(&invalid_thread.stderr).contains("invalid thread ID"));
    assert_eq!(
        fs::read_to_string(home.join("tui.log")).unwrap(),
        tui_args_before_invalid_id
    );
    assert_eq!(
        fs::read_to_string(home.join("server.log")).unwrap(),
        "b\na\n"
    );
    let sqlite_homes = fs::read_to_string(home.join("sqlite.log")).unwrap();
    assert!(
        sqlite_homes
            .lines()
            .all(|path| path == home.join(".codex").to_str().unwrap())
    );
    assert!(
        fs::read_to_string(home.join("tui.log"))
            .unwrap()
            .contains("--remote unix://")
    );
    assert!(
        fs::read_to_string(home.join("tui.log"))
            .unwrap()
            .contains("--cd")
    );
    let homes = fs::read_dir(home.join(".config/aifuel/accounts/codex-daemon/logins")).unwrap();
    let isolated = homes
        .flatten()
        .map(|entry| fs::read_to_string(entry.path().join("auth.json")).unwrap())
        .find(|auth| auth.contains("fresh-a"))
        .unwrap();
    assert!(isolated.contains("fresh-a"));
    assert!(!isolated.contains("default-a"));
    fs::write(home.join("delay-drain"), "").unwrap();
    let pending = cmd(home, &["account", "switch", "codex", "b"])
        .output()
        .unwrap();
    assert!(pending.status.success());
    assert!(
        String::from_utf8_lossy(&pending.stdout)
            .to_lowercase()
            .contains("pending")
    );
    let status = ok(home, &["account", "codex-daemon", "status"]);
    assert!(status.contains("pending"));
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let status = ok(home, &["account", "codex-daemon", "status"]);
        if status.contains("server-ready") && status.contains("\"b\"") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "pending switch did not complete: {status}"
        );
        thread::sleep(Duration::from_millis(50));
    }
    fs::remove_file(home.join("delay-drain")).unwrap();
    ok(home, &["account", "switch", "codex", "a"]);
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let status = ok(home, &["account", "codex-daemon", "status"]);
        if status.contains("server-ready") && status.contains("\"a\"") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "switch to a did not complete before failure fixture: {status}"
        );
        thread::sleep(Duration::from_millis(50));
    }
    fs::write(home.join("fail-all-restarts"), "").unwrap();
    let failed = cmd(home, &["account", "switch", "codex", "b"])
        .output()
        .unwrap();
    let failed_stdout = String::from_utf8_lossy(&failed.stdout);
    let failed_stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(
        if failed.status.success() {
            failed_stdout.contains("switch is pending")
        } else {
            failed_stderr.contains("managed Codex switch failed")
        },
        "switch should report startup failure or an explicit pending state; stdout: {failed_stdout}; stderr: {failed_stderr}"
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let status = ok(home, &["account", "codex-daemon", "status"]);
        if status.contains("recovery-pending") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "failed startup did not reach recovery-pending: {status}"
        );
        thread::sleep(Duration::from_millis(50));
    }
    thread::sleep(Duration::from_millis(1400));
    assert!(
        server.0.try_wait().unwrap().is_none(),
        "daemon exited with no backend"
    );
    assert!(ok(home, &["account", "codex-daemon", "status"]).contains("recovery-pending"));
    for id in ["a", "b"] {
        let removed = cmd(home, &["account", "remove", "codex", id])
            .output()
            .unwrap();
        assert!(
            !removed.status.success(),
            "remove during recovery unexpectedly succeeded"
        );
    }
    let run = cmd(home, &["account", "codex-daemon", "run"])
        .output()
        .unwrap();
    assert!(
        !run.status.success(),
        "run must fail while the backend is absent"
    );
    fs::remove_file(home.join("fail-all-restarts")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let status = ok(home, &["account", "codex-daemon", "status"]);
        if status.contains("server-ready") && status.contains("\"a\"") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "daemon did not recover: {status}"
        );
        thread::sleep(Duration::from_millis(50));
    }
    fs::write(home.join("fail-b-slow"), "").unwrap();
    let pending = cmd(home, &["account", "switch", "codex", "b"])
        .output()
        .unwrap();
    assert!(pending.status.success());
    assert!(
        String::from_utf8_lossy(&pending.stdout)
            .to_lowercase()
            .contains("pending")
    );
    for id in ["a", "b"] {
        let renamed = cmd(home, &["account", "rename", "codex", id, "blocked"])
            .output()
            .unwrap();
        assert!(
            !renamed.status.success(),
            "rename during pending unexpectedly succeeded"
        );
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let status = ok(home, &["account", "codex-daemon", "status"]);
        if status.contains("server-ready") && status.contains("\"a\"") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "delayed failure did not recover: {status}"
        );
        thread::sleep(Duration::from_millis(50));
    }
    assert!(
        fs::read_to_string(home.join(".codex/auth.json"))
            .unwrap()
            .contains("default-a")
    );
    fs::remove_file(home.join("fail-b-slow")).unwrap();
    ok(home, &["account", "codex-daemon", "run"]);
    let refused = cmd(home, &["account", "remove", "codex", "a"])
        .output()
        .unwrap();
    assert!(!refused.status.success());
    let login_dir = home.join(".config/aifuel/accounts/codex-daemon/logins");
    let login_b = fs::read_dir(&login_dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path().join("auth.json"))
        .find(|path| fs::read_to_string(path).unwrap().contains("fresh-b"))
        .unwrap();
    let credential = fs::read(&login_b).unwrap();
    let removed = ok(home, &["account", "remove", "codex", "b"]);
    assert!(removed.contains("remains on disk"));
    assert_eq!(fs::read(&login_b).unwrap(), credential);
    fs::write(home.join("stall-inspection"), "").unwrap();
    let stalled = cmd(home, &["account", "switch", "codex", "a"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !home.join("stall-entered").exists() {
        assert!(
            Instant::now() < deadline,
            "stalled inspection did not begin"
        );
        thread::sleep(Duration::from_millis(20));
    }
    let start = Instant::now();
    ok(home, &["account", "codex-daemon", "stop"]);
    assert!(
        start.elapsed() < Duration::from_secs(6),
        "stop blocked behind notifications"
    );
    let failed = stalled.wait_with_output().unwrap();
    assert!(!failed.status.success());
    fs::remove_file(home.join("stall-inspection")).unwrap();
    assert!(server.0.wait().unwrap().success());
    assert!(ok(home, &["account", "codex-daemon", "status"]).contains("stopped"));
    fs::write(home.join(".codex/auth.json"), auth("b", "default-b")).unwrap();
    ok(home, &["account", "add", "codex", "--id", "renamed-b"]);
    let reused = ok(home, &["account", "codex-daemon", "login", "renamed-b"]);
    assert!(reused.contains("reusing it"));
    assert_eq!(fs::read(&login_b).unwrap(), credential);
    let mut restarted = Server::new(
        cmd(home, &["account", "codex-daemon", "serve"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
        home,
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let status = ok(home, &["account", "codex-daemon", "status"]);
        if status.contains("server-ready") && status.contains("renamed-b") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "server did not reuse login: {status}"
        );
        thread::sleep(Duration::from_millis(50));
    }
    fs::write(home.join("hang-a-start"), "").unwrap();
    let pending = cmd(home, &["account", "switch", "codex", "a"])
        .output()
        .unwrap();
    assert!(pending.status.success());
    assert!(
        String::from_utf8_lossy(&pending.stdout)
            .to_lowercase()
            .contains("pending")
    );
    let pid: u32 = fs::read_to_string(home.join("hung-target-pid"))
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(
        unsafe { nix::libc::kill(restarted.0.id() as i32, nix::libc::SIGTERM) },
        0
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while restarted.0.try_wait().unwrap().is_none() {
        assert!(
            Instant::now() < deadline,
            "SIGTERM did not stop stuck startup"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert!(
        !Path::new(&format!("/proc/{pid}")).exists(),
        "startup child was not reaped"
    );
    assert!(ok(home, &["account", "codex-daemon", "status"]).contains("stopped"));
}

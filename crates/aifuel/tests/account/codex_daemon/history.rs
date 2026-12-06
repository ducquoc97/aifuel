use super::common::*;

#[test]
fn resume_without_server_keeps_the_startup_hint() {
    let directory = TestDirectory::new("codex-history-no-server");
    let result = cmd(
        directory.path(),
        &["account", "codex-daemon", "run", "resume", "--last"],
    )
    .output()
    .unwrap();

    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr)
            .contains("start `aifuel account codex-daemon serve` first"),
        "unexpected error: {}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn compressed_history_resolves_and_timed_out_lookup_allows_account_switch() {
    let directory = TestDirectory::new("codex-history");
    let home = directory.path();
    let codex_home = home.join(".codex");
    let project = home.join("project");
    fs::create_dir_all(codex_home.join("sessions")).unwrap();
    fs::create_dir_all(home.join("bin")).unwrap();
    fs::create_dir_all(&project).unwrap();
    let auth_path = codex_home.join("auth.json");
    for account in ["a", "b"] {
        fs::write(&auth_path, auth(account, &format!("default-{account}"))).unwrap();
        ok(home, &["account", "add", "codex", "--id", account]);
    }

    let fake_codex = home.join("bin/codex");
    fs::write(&fake_codex, include_str!("fake_server.py")).unwrap();
    fs::set_permissions(&fake_codex, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(home.join("next-account"), "b").unwrap();
    ok(home, &["account", "codex-daemon", "login", "b"]);
    fs::write(home.join("next-account"), "a").unwrap();
    ok(home, &["account", "codex-daemon", "login", "a"]);

    let mut server = Server(
        cmd(home, &["account", "codex-daemon", "serve"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let status = ok(home, &["account", "codex-daemon", "status"]);
        if status.contains("server-ready") && status.contains("\"b\"") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "server did not become ready: {status}"
        );
        thread::sleep(Duration::from_millis(25));
    }

    let expected_cwd = fs::canonicalize(&project).unwrap();
    fs::write(home.join("expected-cwd"), expected_cwd.to_str().unwrap()).unwrap();
    fs::write(
        codex_home.join("sessions/resume-last.jsonl.zst"),
        "synthetic compressed rollout",
    )
    .unwrap();
    let resumed = cmd(
        home,
        &[
            "account",
            "codex-daemon",
            "run",
            "--cd",
            project.to_str().unwrap(),
            "resume",
            "--last",
        ],
    )
    .output()
    .unwrap();
    assert!(
        resumed.status.success(),
        "compressed history was not selected: {}",
        String::from_utf8_lossy(&resumed.stderr)
    );
    let tui_args = fs::read_to_string(home.join("tui.log")).unwrap();
    assert!(tui_args.contains("resume 00000000-0000-4000-8000-000000000002"));
    assert!(!tui_args.contains("--last"));

    fs::write(home.join("hang-thread-list"), "").unwrap();
    let timed_out = cmd(
        home,
        &[
            "account",
            "codex-daemon",
            "run",
            "--cd",
            project.to_str().unwrap(),
            "resume",
            "--last",
        ],
    )
    .output()
    .unwrap();
    assert!(
        !timed_out.status.success(),
        "a stalled history lookup should time out"
    );
    assert!(
        String::from_utf8_lossy(&timed_out.stderr)
            .contains("could not resolve the latest Codex conversation"),
        "unexpected timeout error: {}",
        String::from_utf8_lossy(&timed_out.stderr)
    );
    fs::remove_file(home.join("hang-thread-list")).unwrap();

    ok(home, &["account", "switch", "codex", "a"]);
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let status = ok(home, &["account", "codex-daemon", "status"]);
        if status.contains("server-ready") && status.contains("\"a\"") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "account switch did not recover after lookup timeout: {status}"
        );
        thread::sleep(Duration::from_millis(25));
    }
    assert!(server.0.try_wait().unwrap().is_none());
}

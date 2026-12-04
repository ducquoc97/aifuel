#![cfg(unix)]
#[allow(dead_code)]
#[path = "../support/mod.rs"]
mod support;
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

fn cli(home: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_aifuel"))
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("AIFUEL_ACCOUNT_AUTOSAVE", "0")
        .env("AIFUEL_CLAUDE_USAGE_URL", "http://127.0.0.1:1")
        .env_remove("CLAUDE_CONFIG_DIR")
        .args(args)
        .output()
        .unwrap()
}
fn sign_in(home: &Path, id: &str) {
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::write(
        home.join(".claude/.credentials.json"),
        format!(
            r#"{{"claudeAiOauth":{{"accessToken":"fake-{id}","refreshToken":"refresh-{id}"}}}}"#
        ),
    )
    .unwrap();
    fs::write(
        home.join(".claude.json"),
        format!(r#"{{"oauthAccount":{{"accountUuid":"{id}","emailAddress":"{id}@example.com"}}}}"#),
    )
    .unwrap();
}
fn must(home: &Path, args: &[&str]) {
    let result = cli(home, args);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}
#[test]
fn concurrent_default_and_run_preserve_rotated_grant() {
    let dir = support::TestDirectory::new("account-rotation");
    let home = dir.path();
    sign_in(home, "alice");
    must(home, &["account", "add", "claude", "--id", "alice"]);
    sign_in(home, "bob");
    must(home, &["account", "add", "claude", "--id", "bob"]);
    let started = home.join("started");
    let proceed = home.join("proceed");
    let script = format!(
        "touch '{}'; while [ ! -e '{}' ]; do sleep .02; done; printf '%s' '{{\"claudeAiOauth\":{{\"accessToken\":\"fake-rotated\",\"refreshToken\":\"refresh-rotated\"}}}}' > \"$CLAUDE_CONFIG_DIR/.credentials.json\"",
        started.display(),
        proceed.display()
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_aifuel"))
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("AIFUEL_ACCOUNT_AUTOSAVE", "0")
        .env("AIFUEL_CLAUDE_USAGE_URL", "http://127.0.0.1:1")
        .env_remove("CLAUDE_CONFIG_DIR")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .args([
            "account",
            "run",
            "alice",
            "--provider",
            "claude",
            "--",
            "sh",
            "-c",
            &script,
        ])
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !started.exists() && Instant::now() < deadline {
        assert!(
            child.try_wait().unwrap().is_none(),
            "run exited before harness started"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert!(started.exists());
    must(
        home,
        &[
            "account",
            "switch",
            "claude",
            "alice",
            "--offline-confirmed",
        ],
    );
    fs::write(&proceed, "go").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("session data retained"));
    must(
        home,
        &["account", "switch", "claude", "bob", "--offline-confirmed"],
    );
    let runs = home.join(".config/aifuel/accounts/runs");
    let run = fs::read_dir(runs).unwrap().next().unwrap().unwrap().path();
    let scratch = fs::read_to_string(run.join(".credentials.json")).unwrap();
    assert!(scratch.contains("refresh-rotated"));
}

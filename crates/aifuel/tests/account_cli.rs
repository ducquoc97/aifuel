use std::fs;
use std::path::Path;
use std::process::Command;

#[allow(dead_code)]
mod support;

use support::TestDirectory;

fn sign_in(home: &Path, uuid: &str, email: &str) {
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::write(
        home.join(".claude/.credentials.json"),
        format!(
            r#"{{"claudeAiOauth": {{"accessToken": "t-{uuid}", "refreshToken": "r-{uuid}"}}}}"#
        ),
    )
    .unwrap();
    fs::write(
        home.join(".claude.json"),
        format!(r#"{{"oauthAccount": {{"accountUuid": "{uuid}", "emailAddress": "{email}"}}}}"#),
    )
    .unwrap();
}

fn run(home: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_aifuel"))
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .args(args)
        .output()
        .expect("aifuel should start")
}

fn aifuel(home: &Path, args: &[&str]) -> String {
    let output = run(home, args);
    assert!(
        output.status.success(),
        "aifuel {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn the_active_account_is_named_even_before_it_is_saved_and_switch_reports_both_sides() {
    let directory = TestDirectory::new("account-cli");
    let home = directory.path();

    let signed_out = aifuel(home, &["account", "current", "claude"]);
    assert!(
        signed_out.contains("claude: active = none (not signed in)"),
        "{signed_out}"
    );

    sign_in(home, "u1", "ann@example.com");
    let unsaved = aifuel(home, &["account", "current"]);
    assert!(
        unsaved.contains("claude: active = ann@example.com (not saved")
            && unsaved.contains("aifuel account add claude"),
        "{unsaved}"
    );

    aifuel(home, &["account", "add", "claude"]);
    sign_in(home, "u2", "bob@example.com");
    aifuel(home, &["account", "add", "claude"]);
    let saved = aifuel(home, &["account", "current"]);
    assert!(
        saved.contains("claude: active = bob (bob@example.com)"),
        "{saved}"
    );

    let switched = aifuel(home, &["account", "switch", "ann"]);
    assert!(
        switched.contains("bob (bob@example.com) -> ann (ann@example.com)"),
        "{switched}"
    );
    let after = aifuel(home, &["account", "current"]);
    assert!(
        after.contains("claude: active = ann (ann@example.com)"),
        "{after}"
    );
}

#[test]
fn switching_away_from_an_unsaved_login_saves_it_first_and_switching_back_restores_it() {
    let directory = TestDirectory::new("account-cli-unsaved");
    let home = directory.path();
    sign_in(home, "ub", "bob@example.com");
    aifuel(home, &["account", "add", "claude"]);
    sign_in(home, "ua", "ann@example.com");
    let credentials = home.join(".claude/.credentials.json");
    let original = fs::read(&credentials).unwrap();

    let switched = aifuel(home, &["account", "switch", "bob"]);
    assert!(
        switched.contains("Saved the current login as ann (ann@example.com) before switching"),
        "{switched}"
    );
    assert!(
        home.join(".config/aifuel/accounts/claude/ann/.credentials.json")
            .exists()
    );
    assert_ne!(fs::read(&credentials).unwrap(), original);

    aifuel(home, &["account", "switch", "ann"]);
    assert_eq!(fs::read(&credentials).unwrap(), original);
}

#[test]
fn a_failed_save_aborts_the_switch_and_leaves_the_login_untouched() {
    let directory = TestDirectory::new("account-cli-save-fails");
    let home = directory.path();
    sign_in(home, "ub", "bob@example.com");
    aifuel(home, &["account", "add", "claude"]);
    sign_in(home, "ua", "ann@example.com");
    let credentials = home.join(".claude/.credentials.json");
    let original = fs::read(&credentials).unwrap();
    // A file where ann's profile directory must go makes the save fail.
    fs::write(home.join(".config/aifuel/accounts/claude/ann"), "").unwrap();

    let output = run(home, &["account", "switch", "bob"]);
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("before switching") && error.contains("nothing was changed"),
        "{error}"
    );
    assert_eq!(fs::read(&credentials).unwrap(), original);
}

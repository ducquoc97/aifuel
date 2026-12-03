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

fn aifuel(home: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_aifuel"))
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .args(args)
        .output()
        .expect("aifuel should start");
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

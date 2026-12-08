use std::fs;
use std::path::Path;
use std::process::Command;

#[allow(dead_code)]
#[path = "../support/mod.rs"]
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
        .env("USERPROFILE", home)
        .env("APPDATA", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("AIFUEL_CLAUDE_USAGE_URL", "http://127.0.0.1:1")
        .env_remove("AIFUEL_ACCOUNT_AUTOSAVE")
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
    let unsaved = String::from_utf8_lossy(
        &Command::new(env!("CARGO_BIN_EXE_aifuel"))
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env("APPDATA", home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("AIFUEL_ACCOUNT_AUTOSAVE", "0")
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
            .args(["account", "current"])
            .output()
            .unwrap()
            .stdout,
    )
    .into_owned();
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

    let switched = aifuel(home, &["account", "switch", "ann", "--offline-confirmed"]);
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

    let switched = aifuel(home, &["account", "switch", "bob", "--offline-confirmed"]);
    assert!(
        switched.contains("Saved the current login as ann (ann@example.com) before switching"),
        "{switched}"
    );
    assert!(
        support::ai_fuel_config_dir(home)
            .join("accounts/claude/ann/.credentials.json")
            .exists()
    );
    assert_ne!(fs::read(&credentials).unwrap(), original);

    aifuel(home, &["account", "switch", "ann", "--offline-confirmed"]);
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
    // A directory in place of the dismissal file makes the save fail.
    let dismissed = support::ai_fuel_config_dir(home).join("accounts/dismissed.json");
    if dismissed.is_file() {
        fs::remove_file(&dismissed).unwrap();
    }
    fs::create_dir(&dismissed).unwrap();

    let output = run(home, &["account", "switch", "bob", "--offline-confirmed"]);
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("before switching") && error.contains("nothing was changed"),
        "{error}"
    );
    assert_eq!(fs::read(&credentials).unwrap(), original);
}

fn sign_in_copilot(home: &Path, user: &str) {
    fs::create_dir_all(home.join(".copilot")).unwrap();
    fs::write(
        home.join(".copilot/config.json"),
        format!(
            r#"{{"copilotTokens": {{"https://github.com:{user}": "tok"}},
"lastLoggedInUser": {{"host": "https://github.com", "login": "{user}"}},
"loggedInUsers": [{{"host": "https://github.com", "login": "{user}"}}]}}"#
        ),
    )
    .unwrap();
}

fn profiles(home: &Path, provider: &str) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(
        support::ai_fuel_config_dir(home)
            .join("accounts")
            .join(provider),
    )
    .map(|entries| {
        entries
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect()
    })
    .unwrap_or_default();
    names.sort();
    names
}

#[test]
fn autosave_reports_storage_failure_but_skips_a_busy_lock() {
    let directory = TestDirectory::new("account-autosave-lock");
    let home = directory.path();
    sign_in(home, "u1", "ann@example.com");
    let accounts = support::ai_fuel_config_dir(home).join("accounts");
    fs::create_dir_all(&accounts).unwrap();
    let held = fs::File::create(accounts.join(".lock")).unwrap();

    let busy = run(home, &["account", "current", "claude"]);
    assert!(busy.status.success());
    assert!(String::from_utf8_lossy(&busy.stderr).is_empty());

    drop(held);
    fs::remove_file(accounts.join(".lock")).unwrap();
    fs::remove_file(accounts.join(".lock-advisory")).unwrap();
    fs::remove_dir(&accounts).unwrap();
    fs::write(&accounts, "not a directory").unwrap();
    let failure = run(home, &["account", "current", "claude"]);
    assert!(failure.status.success());
    let error = String::from_utf8_lossy(&failure.stderr);
    assert!(
        error.contains("could not save the current claude login"),
        "{error}"
    );
}

#[test]
fn listing_saves_an_unsaved_claude_login_once() {
    let directory = TestDirectory::new("account-autosave-claude");
    let home = directory.path();
    sign_in(home, "u1", "ann@example.com");

    let first = run(home, &["account", "list", "--json"]);
    assert!(first.status.success());
    assert!(
        String::from_utf8_lossy(&first.stderr).contains("Saved the current claude login as ann"),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert_eq!(profiles(home, "claude"), ["ann"]);

    let second = run(home, &["account", "list", "--json"]);
    assert!(!String::from_utf8_lossy(&second.stderr).contains("Saved"));
    assert_eq!(profiles(home, "claude"), ["ann"]);
}

#[test]
fn current_saves_an_unsaved_copilot_login_once() {
    let directory = TestDirectory::new("account-autosave-copilot");
    let home = directory.path();
    sign_in_copilot(home, "quoc-emotiv");

    let first = run(home, &["account", "current", "copilot"]);
    assert!(first.status.success());
    assert!(
        String::from_utf8_lossy(&first.stderr).contains("Saved the current copilot login as"),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert_eq!(profiles(home, "copilot").len(), 1);
    assert!(
        String::from_utf8_lossy(&first.stdout).contains("copilot: active = ")
            && !String::from_utf8_lossy(&first.stdout).contains("not saved")
    );

    let second = run(home, &["account", "current", "copilot"]);
    assert!(!String::from_utf8_lossy(&second.stderr).contains("Saved"));
    assert_eq!(profiles(home, "copilot").len(), 1);
}

#[test]
fn the_opt_out_variable_keeps_the_login_unsaved() {
    let directory = TestDirectory::new("account-autosave-optout");
    let home = directory.path();
    sign_in(home, "u1", "ann@example.com");

    let output = Command::new(env!("CARGO_BIN_EXE_aifuel"))
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("APPDATA", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("AIFUEL_ACCOUNT_AUTOSAVE", "0")
        .env_remove("CLAUDE_CONFIG_DIR")
        .args(["account", "current", "claude"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&output.stdout).contains("not saved"));
    assert!(profiles(home, "claude").is_empty());
}

#[test]
fn a_failed_autosave_warns_and_the_list_still_prints() {
    let directory = TestDirectory::new("account-autosave-fails");
    let home = directory.path();
    sign_in(home, "u1", "ann@example.com");
    fs::create_dir_all(support::ai_fuel_config_dir(home).join("accounts/dismissed.json")).unwrap();

    let output = run(home, &["account", "current", "claude"]);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("could not save the current claude"));
    assert!(String::from_utf8_lossy(&output.stdout).contains("ann@example.com (not saved"));
}

#[test]
fn removing_an_active_account_does_not_autosave_it_again() {
    let directory = TestDirectory::new("account-autosave-remove-active");
    let home = directory.path();
    sign_in(home, "u1", "ann@example.com");
    aifuel(home, &["account", "list"]);

    let credentials = fs::read(home.join(".claude/.credentials.json")).unwrap();
    aifuel(home, &["account", "remove", "claude", "ann"]);
    let current = aifuel(home, &["account", "current", "claude"]);
    assert!(current.contains("not saved"), "{current}");
    aifuel(home, &["account", "list"]);
    assert!(profiles(home, "claude").is_empty());
    assert_eq!(
        fs::read(home.join(".claude/.credentials.json")).unwrap(),
        credentials
    );

    aifuel(home, &["account", "add", "claude"]);
    assert_eq!(profiles(home, "claude"), ["ann"]);

    sign_in(home, "u2", "bob@example.com");
    aifuel(home, &["account", "list"]);
    aifuel(home, &["account", "remove", "claude", "ann"]);
    aifuel(home, &["account", "list"]);
    assert_eq!(profiles(home, "claude"), ["bob"]);
    sign_in(home, "u1", "ann@example.com");
    aifuel(home, &["account", "list"]);
    assert_eq!(profiles(home, "claude"), ["bob"]);
}

#[test]
fn current_only_saves_the_selected_provider() {
    let directory = TestDirectory::new("account-filtered-autosave");
    let home = directory.path();
    sign_in(home, "u1", "ann@example.com");
    aifuel(home, &["account", "current", "codex"]);
    assert!(
        !support::ai_fuel_config_dir(home)
            .join("accounts.json")
            .exists()
    );
    aifuel(home, &["account", "current", "claude"]);
    assert!(
        support::ai_fuel_config_dir(home)
            .join("accounts.json")
            .exists()
    );
}

#[test]
fn empty_identity_is_not_saved() {
    let directory = TestDirectory::new("account-empty-identity");
    let home = directory.path();
    sign_in(home, " ", "ann@example.com");
    aifuel(home, &["account", "current", "claude"]);
    assert!(
        !support::ai_fuel_config_dir(home)
            .join("accounts.json")
            .exists()
    );
}

#[test]
fn auto_refuses_claude_without_touching_login() {
    let directory = TestDirectory::new("account-auto-claude-offline");
    let home = directory.path();
    sign_in(home, "u1", "ann@example.com");
    let credentials = home.join(".claude/.credentials.json");
    let before = fs::read(&credentials).unwrap();
    let output = run(home, &["account", "auto", "--provider", "claude", "--once"]);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("automatic Claude switching is disabled")
    );
    assert_eq!(fs::read(credentials).unwrap(), before);
}

#[test]
fn auto_retries_autosave_after_a_busy_lock() {
    let directory = TestDirectory::new("account-auto-retry");
    let home = directory.path();
    fs::create_dir_all(home.join(".codex")).unwrap();
    fs::write(
        home.join(".codex/auth.json"),
        r#"{"tokens":{"account_id":"user","access_token":"fake"}}"#,
    )
    .unwrap();
    let lock = support::ai_fuel_config_dir(home).join("accounts/.lock");
    fs::create_dir_all(lock.parent().unwrap()).unwrap();
    let held = fs::File::create(&lock).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_aifuel"))
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("APPDATA", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("AIFUEL_CODEX_USAGE_URL", "http://127.0.0.1:1")
        .env_remove("AIFUEL_ACCOUNT_AUTOSAVE")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .args(["account", "auto", "--provider", "codex", "--interval", "1s"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    drop(held);
    fs::remove_file(&lock).unwrap();
    let index = support::ai_fuel_config_dir(home).join("accounts.json");
    for _ in 0..30 {
        if index.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let saved = index.exists();
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(saved, "auto did not retry saving after lock was released");
}

#[test]
fn autosave_requires_a_nonempty_provider_credential() {
    let directory = TestDirectory::new("account-empty-token");
    let home = directory.path();
    sign_in(home, "u1", "ann@example.com");
    fs::write(
        home.join(".claude/.credentials.json"),
        r#"{"claudeAiOauth":{"accessToken":" "}}"#,
    )
    .unwrap();
    aifuel(home, &["account", "current", "claude"]);
    fs::create_dir_all(home.join(".codex")).unwrap();
    fs::write(
        home.join(".codex/auth.json"),
        r#"{"tokens":{"account_id":"account","access_token":""}}"#,
    )
    .unwrap();
    aifuel(home, &["account", "current", "codex"]);
    assert!(
        !support::ai_fuel_config_dir(home)
            .join("accounts.json")
            .exists()
    );
}

#[test]
fn autosave_does_not_save_a_different_copilot_user() {
    let directory = TestDirectory::new("account-copilot-mismatch");
    let home = directory.path();
    fs::create_dir_all(home.join(".copilot")).unwrap();
    let path = home.join(".copilot/config.json");
    for config in [
        r#"{"lastLoggedInUser":{"host":"https://github.com","login":"cindy"},"copilotTokens":{"https://github.com:alice":"token"}}"#,
        r#"{"lastLoggedInUser":{"host":"https://github.com","login":""},"copilotTokens":{"https://github.com:alice":"token"}}"#,
        r#"{"lastLoggedInUser":{"host":"https://github.com","login":"alice"},"copilotTokens":{"https://github.com:alice":""}}"#,
        r#"{"copilotTokens":{"https://github.com:alice":"token","https://github.com:bob":"token"}}"#,
    ] {
        fs::write(&path, config).unwrap();
        aifuel(home, &["account", "current", "copilot"]);
        assert!(
            !support::ai_fuel_config_dir(home)
                .join("accounts.json")
                .exists()
        );
    }
    fs::write(
        &path,
        r#"{"copilotTokens":{"https://github.com:aaa":"","https://github.com:alice":"token"}}"#,
    )
    .unwrap();
    let output = aifuel(home, &["account", "current", "copilot"]);
    assert!(
        output.contains("alice") && !output.contains("not saved"),
        "{output}"
    );
    assert!(
        support::ai_fuel_config_dir(home)
            .join("accounts.json")
            .exists()
    );
}

#[test]
fn autosave_does_not_mix_claude_identities() {
    let directory = TestDirectory::new("account-identity-mismatch");
    let home = directory.path();
    sign_in(home, "ann", "ann@example.com");
    fs::write(
        home.join(".claude/.credentials.json"),
        r#"{"claudeAiOauth":{"accountUuid":"bob","accessToken":"fake"}}"#,
    )
    .unwrap();
    aifuel(home, &["account", "current", "claude"]);
    assert!(
        !support::ai_fuel_config_dir(home)
            .join("accounts.json")
            .exists()
    );
}

#[test]
fn saved_claude_account_is_not_active_when_credential_identity_changes() {
    let directory = TestDirectory::new("saved-claude-identity-mismatch");
    let home = directory.path();
    sign_in(home, "ann", "ann@example.com");
    aifuel(home, &["account", "current", "claude"]);
    fs::write(
        home.join(".claude/.credentials.json"),
        r#"{"claudeAiOauth":{"accountUuid":"bob","accessToken":"fake"}}"#,
    )
    .unwrap();
    let current = aifuel(home, &["account", "current", "claude"]);
    assert!(!current.contains("active: ann"), "{current}");
    let output = aifuel(home, &["account", "list", "--json"]);
    let json: serde_json::Value = serde_json::from_str(&output).unwrap();
    assert!(!json.to_string().contains("\"active\":true"));
}

#[test]
fn autosave_rejects_codex_api_key_and_accepts_legacy_oauth() {
    let directory = TestDirectory::new("codex-mixed-auth");
    let home = directory.path();
    fs::create_dir_all(home.join(".codex")).unwrap();
    let path = home.join(".codex/auth.json");
    for fixture in [
        r#"{"auth_mode":"apikey","OPENAI_API_KEY":"fake-key","tokens":{"account_id":"user","access_token":"fake-oauth"}}"#,
        r#"{"auth_mode":"chatgpt","OPENAI_API_KEY":"fake-key","tokens":{"account_id":"user","access_token":"fake-oauth"}}"#,
        r#"{"OPENAI_API_KEY":"fake-key","tokens":{"account_id":"user","access_token":"fake-oauth"}}"#,
    ] {
        fs::write(&path, fixture).unwrap();
        aifuel(home, &["account", "current", "codex"]);
        assert!(profiles(home, "codex").is_empty());
    }
    fs::write(
        &path,
        r#"{"tokens":{"account_id":"user","access_token":"fake-oauth"}}"#,
    )
    .unwrap();
    aifuel(home, &["account", "current", "codex"]);
    assert_eq!(profiles(home, "codex"), ["user"]);
}

#[test]
fn legacy_index_rewrite_keeps_removed_account_dismissed() {
    let directory = TestDirectory::new("legacy-index-rewrite");
    let home = directory.path();
    sign_in(home, "u1", "ann@example.com");
    aifuel(home, &["account", "current", "claude"]);
    aifuel(home, &["account", "remove", "claude", "ann"]);
    let index = support::ai_fuel_config_dir(home).join("accounts.json");
    let mut value: serde_json::Value = serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
    value.as_object_mut().unwrap().remove("dismissed");
    fs::write(&index, serde_json::to_vec(&value).unwrap()).unwrap();
    aifuel(home, &["account", "current", "claude"]);
    assert!(profiles(home, "claude").is_empty());
}

#[test]
fn migrating_dismissals_survives_an_unrelated_explicit_add() {
    let directory = TestDirectory::new("account-dismissal-migration");
    let home = directory.path();
    sign_in(home, "u1", "ann@example.com");
    let config = support::ai_fuel_config_dir(home);
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("accounts.json"),
        r#"{"schema_version":1,"accounts":[],"dismissed":[{"provider":"claude","identity":"u2"}]}"#,
    )
    .unwrap();
    aifuel(home, &["account", "add", "claude"]);
    sign_in(home, "u2", "bob@example.com");
    aifuel(home, &["account", "current", "claude"]);
    assert_eq!(profiles(home, "claude"), vec!["ann"]);
}

#[test]
fn add_waits_for_a_legacy_lock_and_continues_after_release() {
    let directory = TestDirectory::new("legacy-lock-wait");
    let home = directory.path();
    sign_in(home, "u1", "ann@example.com");
    let lock = support::ai_fuel_config_dir(home).join("accounts/.lock");
    fs::create_dir_all(lock.parent().unwrap()).unwrap();
    fs::write(&lock, b"").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_aifuel"))
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("APPDATA", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .args(["account", "add", "claude"])
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(
        child.try_wait().unwrap().is_none(),
        "add did not wait for legacy lock"
    );
    fs::remove_file(&lock).unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(profiles(home, "claude"), vec!["ann"]);
}

#[test]
fn switch_refuses_interrupted_claude_write_and_preserves_credentials() {
    let directory = TestDirectory::new("account-cli-switch-recover");
    let home = directory.path();
    sign_in(home, "ub", "bob@example.com");
    aifuel(home, &["account", "add", "claude"]);
    let identity = home.join(".claude.json");
    let credentials = home.join(".claude/.credentials.json");
    let new_identity = fs::read(&identity).unwrap();
    let new_credentials = fs::read(&credentials).unwrap();
    sign_in(home, "ua", "ann@example.com");
    aifuel(home, &["account", "add", "claude"]);
    let old_identity = fs::read(&identity).unwrap();
    let old_credentials = fs::read(&credentials).unwrap();
    let marker = credentials.with_extension("json.aifuel-pending");
    let journal = serde_json::json!({"old_identity": old_identity, "old_credentials": old_credentials, "new_identity": new_identity, "new_credentials": new_credentials});
    fs::write(&marker, serde_json::to_vec(&journal).unwrap()).unwrap();
    fs::write(&identity, &new_identity).unwrap();
    let output = run(
        home,
        &["account", "switch", "claude", "bob", "--offline-confirmed"],
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot recover"));
    assert_eq!(fs::read(&credentials).unwrap(), old_credentials);
    assert!(marker.exists());
}

#[test]
fn switch_refuses_profile_with_different_identity_and_preserves_default() {
    let directory = TestDirectory::new("account-cli-switch-identity");
    let home = directory.path();
    sign_in(home, "ub", "bob@example.com");
    aifuel(home, &["account", "add", "claude"]);
    let profile_identity =
        support::ai_fuel_config_dir(home).join("accounts/claude/bob/.claude.json");
    fs::write(
        profile_identity,
        r#"{"oauthAccount":{"accountUuid":"uc","emailAddress":"carol@example.com"}}"#,
    )
    .unwrap();
    sign_in(home, "ua", "ann@example.com");
    let credentials = home.join(".claude/.credentials.json");
    let previous = fs::read(&credentials).unwrap();
    let output = run(
        home,
        &["account", "switch", "claude", "bob", "--offline-confirmed"],
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("profile does not match"));
    assert_eq!(fs::read(credentials).unwrap(), previous);
}

#[path = "repair.rs"]
mod repair;

/// A live process whose command name is `claude`, so the switch guard sees it.
struct FakeClaude(std::process::Child, std::path::PathBuf);

impl FakeClaude {
    fn start(dir: &std::path::Path) -> Self {
        let bin = dir.join("claude");
        std::fs::copy("/bin/sleep", &bin).unwrap();
        let child = std::process::Command::new(&bin).arg("60").spawn().unwrap();
        // comm appears once exec has finished
        for _ in 0..200 {
            let comm = std::fs::read_to_string(format!("/proc/{}/comm", child.id()));
            if comm.is_ok_and(|c| c.trim() == "claude") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Self(child, bin)
    }
}

impl Drop for FakeClaude {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = std::fs::remove_file(&self.1);
    }
}

#[test]
fn claude_switch_refuses_while_claude_runs_unless_confirmed() {
    let directory = TestDirectory::new("account-cli-offline-switch");
    let home = directory.path();
    sign_in(home, "ub", "bob@example.com");
    aifuel(home, &["account", "add", "claude"]);
    sign_in(home, "ua", "ann@example.com");
    let credentials = home.join(".claude/.credentials.json");
    let before = fs::read(&credentials).unwrap();
    let running = FakeClaude::start(directory.path());
    let output = run(home, &["account", "switch", "claude", "bob"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Claude is running"));
    assert_eq!(fs::read(&credentials).unwrap(), before);
    drop(running);
    // A real Claude on this machine would still block a flagless switch.
    aifuel(
        home,
        &["account", "switch", "claude", "bob", "--offline-confirmed"],
    );
    assert_ne!(fs::read(&credentials).unwrap(), before);
}

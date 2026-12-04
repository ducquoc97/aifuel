use super::*;

#[test]
fn pending_claude_does_not_hide_other_providers() {
    let directory = TestDirectory::new("account-cli-pending-isolation");
    let home = directory.path();
    sign_in(home, "ua", "ann@example.com");
    aifuel(home, &["account", "add", "claude"]);
    fs::write(
        home.join(".claude/.credentials.json.aifuel-pending"),
        b"pending",
    )
    .unwrap();
    fs::create_dir_all(home.join(".copilot")).unwrap();
    fs::write(home.join(".copilot/config.json"), r#"{"copilotTokens":{"https://github.com:alice":"fake-token"},"lastLoggedInUser":{"host":"https://github.com","login":"alice"}}"#).unwrap();
    for args in [["account", "current"], ["account", "list"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_aifuel"))
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env("APPDATA", home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("AIFUEL_ACCOUNT_AUTOSAVE", "0")
            .env("AIFUEL_CLAUDE_USAGE_URL", "http://127.0.0.1:1")
            .env("AIFUEL_COPILOT_USER_URL", "http://127.0.0.1:1")
            .env("AIFUEL_COPILOT_TOKEN_URL", "http://127.0.0.1:1")
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
            .env_remove("COPILOT_HOME")
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            String::from_utf8_lossy(&output.stdout)
                .to_lowercase()
                .contains("copilot")
        );
        assert!(String::from_utf8_lossy(&output.stderr).contains("repair-claude"));
        let stdout = String::from_utf8_lossy(&output.stdout).to_lowercase();
        assert!(stdout.contains("active = unknown (see warning)"), "{stdout}");
        if args[1] == "list" {
            assert!(stdout.contains("ann@example.com"), "{stdout}");
        }
    }
    let targeted = run(home, &["account", "current", "claude"]);
    assert!(!targeted.status.success());
    assert!(String::from_utf8_lossy(&targeted.stderr).contains("repair-claude"));
}

#[test]
fn repair_claude_requires_offline_confirmation_and_restores_chosen_files() {
    let directory = TestDirectory::new("account-cli-repair-default");
    let home = directory.path();
    let identity = home.join(".claude.json");
    let credentials = home.join(".claude/.credentials.json");
    sign_in(home, "ua", "ann@example.com");
    let old_identity = fs::read(&identity).unwrap();
    let old_credentials = fs::read(&credentials).unwrap();
    sign_in(home, "ub", "bob@example.com");
    let new_identity = fs::read(&identity).unwrap();
    let new_credentials = fs::read(&credentials).unwrap();
    let marker = credentials.with_extension("json.aifuel-pending");
    let journal = serde_json::json!({"old_identity": old_identity, "old_credentials": old_credentials, "new_identity": new_identity, "new_credentials": new_credentials});
    let bytes = serde_json::to_vec(&journal).unwrap();
    fs::write(&marker, &bytes).unwrap();
    fs::write(&credentials, &old_credentials).unwrap();
    let denied = run(
        home,
        &["account", "repair-claude", "--default", "--use", "new"],
    );
    assert!(!denied.status.success());
    assert!(marker.exists());
    let output = run(
        home,
        &[
            "account",
            "repair-claude",
            "--default",
            "--use",
            "new",
            "--offline-confirmed",
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read(&identity).unwrap(), new_identity);
    assert_eq!(fs::read(&credentials).unwrap(), new_credentials);
    assert!(!marker.exists());
    assert!(!String::from_utf8_lossy(&output.stdout).contains("t-ub"));
    fs::write(&marker, &bytes).unwrap();
    fs::write(&identity, b"outside modification").unwrap();
    let refused = run(
        home,
        &[
            "account",
            "repair-claude",
            "--default",
            "--use",
            "old",
            "--offline-confirmed",
        ],
    );
    assert!(!refused.status.success());
    assert_eq!(fs::read(&identity).unwrap(), b"outside modification");
    assert_eq!(fs::read(&credentials).unwrap(), new_credentials);
    assert!(marker.exists());
}

#[test]
fn repair_claude_restores_absent_old_default_and_targets_saved_profile() {
    let directory = TestDirectory::new("account-cli-repair-profile");
    let home = directory.path();
    sign_in(home, "ub", "bob@example.com");
    aifuel(home, &["account", "add", "claude"]);
    let identity = home.join(".claude.json");
    let credentials = home.join(".claude/.credentials.json");
    let new_identity = fs::read(&identity).unwrap();
    let new_credentials = fs::read(&credentials).unwrap();
    let journal = serde_json::json!({"old_identity": null, "old_credentials": null, "new_identity": new_identity, "new_credentials": new_credentials});
    let marker = credentials.with_extension("json.aifuel-pending");
    fs::write(&marker, serde_json::to_vec(&journal).unwrap()).unwrap();
    let output = run(
        home,
        &[
            "account",
            "repair-claude",
            "--default",
            "--use",
            "old",
            "--offline-confirmed",
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!identity.exists());
    assert!(!credentials.exists());
    let profile = support::ai_fuel_config_dir(home).join("accounts/claude/bob");
    let profile_identity = profile.join(".claude.json");
    let profile_credentials = profile.join(".credentials.json");
    let old_identity = fs::read(&profile_identity).unwrap();
    let old_credentials = fs::read(&profile_credentials).unwrap();
    let journal = serde_json::json!({"old_identity": old_identity, "old_credentials": old_credentials, "new_identity": new_identity, "new_credentials": new_credentials});
    let marker = profile_credentials.with_extension("json.aifuel-pending");
    fs::write(&marker, serde_json::to_vec(&journal).unwrap()).unwrap();
    let output = run(
        home,
        &[
            "account",
            "repair-claude",
            "--profile",
            "bob",
            "--use",
            "old",
            "--offline-confirmed",
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read(profile_identity).unwrap(), old_identity);
    assert_eq!(fs::read(profile_credentials).unwrap(), old_credentials);
    assert!(!marker.exists());
}

#[test]
fn repair_rejects_journal_missing_old_fields_without_deleting_files() {
    let directory = TestDirectory::new("account-cli-repair-missing-fields");
    let home = directory.path();
    sign_in(home, "ub", "bob@example.com");
    let identity = home.join(".claude.json");
    let credentials = home.join(".claude/.credentials.json");
    let original_identity = fs::read(&identity).unwrap();
    let original_credentials = fs::read(&credentials).unwrap();
    let marker = credentials.with_extension("json.aifuel-pending");
    for missing in ["old_identity", "old_credentials"] {
        let mut journal = serde_json::json!({"old_identity": null, "old_credentials": null, "new_identity": original_identity, "new_credentials": original_credentials});
        journal.as_object_mut().unwrap().remove(missing);
        fs::write(&marker, serde_json::to_vec(&journal).unwrap()).unwrap();
        let output = run(
            home,
            &[
                "account",
                "repair-claude",
                "--default",
                "--use",
                "old",
                "--offline-confirmed",
            ],
        );
        assert!(!output.status.success());
        assert_eq!(fs::read(&identity).unwrap(), original_identity);
        assert_eq!(fs::read(&credentials).unwrap(), original_credentials);
        assert!(marker.exists());
    }
}

#[test]
fn repair_targets_unregistered_default_named_profile_and_scratch_run() {
    let directory = TestDirectory::new("account-cli-repair-orphans");
    let home = directory.path();
    sign_in(home, "ub", "bob@example.com");
    let default_identity = fs::read(home.join(".claude.json")).unwrap();
    let default_credentials = fs::read(home.join(".claude/.credentials.json")).unwrap();
    let config = support::ai_fuel_config_dir(home);
    for (target, id, dir) in [
        (
            "--profile",
            "default",
            config.join("accounts/claude/default"),
        ),
        (
            "--run",
            "claude-123",
            config.join("accounts/runs/claude-123"),
        ),
    ] {
        fs::create_dir_all(&dir).unwrap();
        let identity = dir.join(".claude.json");
        let credentials = dir.join(".credentials.json");
        fs::write(&identity, &default_identity).unwrap();
        fs::write(&credentials, &default_credentials).unwrap();
        let marker = credentials.with_extension("json.aifuel-pending");
        let journal = serde_json::json!({"old_identity": null, "old_credentials": null, "new_identity": default_identity, "new_credentials": default_credentials});
        fs::write(&marker, serde_json::to_vec(&journal).unwrap()).unwrap();
        let output = run(
            home,
            &[
                "account",
                "repair-claude",
                target,
                id,
                "--use",
                "new",
                "--offline-confirmed",
            ],
        );
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!marker.exists());
    }
    assert_eq!(
        fs::read(home.join(".claude.json")).unwrap(),
        default_identity
    );
    assert_eq!(
        fs::read(home.join(".claude/.credentials.json")).unwrap(),
        default_credentials
    );
    let invalid = run(
        home,
        &[
            "account",
            "repair-claude",
            "--profile",
            "../escape",
            "--use",
            "new",
            "--offline-confirmed",
        ],
    );
    assert!(!invalid.status.success());
}

#[test]
fn current_without_autosave_explains_how_to_repair_pending_default() {
    let directory = TestDirectory::new("account-cli-repair-help");
    let home = directory.path();
    sign_in(home, "ub", "bob@example.com");
    fs::write(
        home.join(".claude/.credentials.json.aifuel-pending"),
        b"pending",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_aifuel"))
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("APPDATA", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("AIFUEL_ACCOUNT_AUTOSAVE", "0")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .args(["account", "current", "claude"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("repair-claude --help"));
}

#[cfg(unix)]
#[test]
fn repair_rejects_symlinked_parents_and_login_entries() {
    use std::os::unix::fs::symlink;
    let directory = TestDirectory::new("repair-symlink");
    let home = directory.path();
    sign_in(home, "ua", "ann@example.com");
    let identity = home.join(".claude.json");
    let credentials = home.join(".claude/.credentials.json");
    let identity_bytes = fs::read(&identity).unwrap();
    let credential_bytes = fs::read(&credentials).unwrap();
    let marker = credentials.with_extension("json.aifuel-pending");
    let journal = serde_json::json!({"old_identity":identity_bytes,"old_credentials":credential_bytes,"new_identity":identity_bytes,"new_credentials":credential_bytes});
    let journal_bytes = serde_json::to_vec(&journal).unwrap();
    let target = home.join("external-file");
    fs::write(&target, &journal_bytes).unwrap();
    symlink(home.join("missing-journal"), &marker).unwrap();
    let current = run(home, &["account", "current", "claude"]);
    assert!(!current.status.success());
    assert_eq!(fs::read(&credentials).unwrap(), credential_bytes);
    assert!(
        fs::symlink_metadata(&marker)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    fs::remove_file(&marker).unwrap();
    symlink(&target, &marker).unwrap();
    let args = [
        "account",
        "repair-claude",
        "--default",
        "--use",
        "old",
        "--offline-confirmed",
    ];
    assert!(!run(home, &args).status.success());
    assert_eq!(fs::read(&target).unwrap(), journal_bytes);
    fs::remove_file(&marker).unwrap();
    fs::write(&marker, &journal_bytes).unwrap();
    fs::remove_file(&identity).unwrap();
    symlink(home.join("missing"), &identity).unwrap();
    assert!(!run(home, &args).status.success());
    assert!(
        fs::symlink_metadata(&identity)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    fs::remove_file(&identity).unwrap();
    fs::write(&identity, &identity_bytes).unwrap();
    let parent = home.join(".config/aifuel/accounts/claude");
    let outside = home.join("outside");
    fs::create_dir_all(outside.join("bob")).unwrap();
    symlink(&outside, &parent).unwrap();
    let profile = [
        "account",
        "repair-claude",
        "--profile",
        "bob",
        "--use",
        "old",
        "--offline-confirmed",
    ];
    assert!(!run(home, &profile).status.success());
}

#[test]
fn repair_rejects_invalid_recorded_login_without_modifying_files() {
    let directory = TestDirectory::new("repair-invalid-record");
    let home = directory.path();
    sign_in(home, "ua", "ann@example.com");
    let identity = home.join(".claude.json");
    let credentials = home.join(".claude/.credentials.json");
    let identity_bytes = fs::read(&identity).unwrap();
    let credential_bytes = fs::read(&credentials).unwrap();
    let marker = credentials.with_extension("json.aifuel-pending");
    let args = [
        "account",
        "repair-claude",
        "--default",
        "--use",
        "old",
        "--offline-confirmed",
    ];
    for (old_identity, old_credentials) in [
        (Some(b"[]".to_vec()), None),
        (
            Some(identity_bytes.clone()),
            Some(br#"{"claudeAiOauth":null}"#.to_vec()),
        ),
    ] {
        let journal = serde_json::json!({"old_identity":old_identity,"old_credentials":old_credentials,"new_identity":identity_bytes,"new_credentials":credential_bytes});
        fs::write(&marker, serde_json::to_vec(&journal).unwrap()).unwrap();
        assert!(!run(home, &args).status.success());
        assert_eq!(fs::read(&identity).unwrap(), identity_bytes);
        assert_eq!(fs::read(&credentials).unwrap(), credential_bytes);
        assert!(marker.exists());
    }
}

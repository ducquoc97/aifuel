use super::*;

#[test]
fn interrupted_claude_switch_cannot_overwrite_target_on_retry() {
    let store = scratch();
    write_claude_login(&store, "bob", "bob@example.com", "fake-bob");
    let (bob, _) = snapshot_default(&store, Provider::Claude, Some("bob")).unwrap();
    write_claude_login(&store, "ann", "ann@example.com", "fake-ann");
    let profile = store
        .profile_dir(Provider::Claude, &bob.id)
        .join(".credentials.json");
    let original_profile = fs::read(&profile).unwrap();
    let layout = Provider::Claude.spec().default_layout(store.home());
    fs::write(
        &layout.identity,
        json!({"oauthAccount":{"accountUuid":"bob"}}).to_string(),
    )
    .unwrap();
    fs::write(
        layout.credentials.with_extension("json.aifuel-pending"),
        b"interrupted",
    )
    .unwrap();
    assert!(store.active_state(Provider::Claude).is_err());
    let error = switch(&store, Provider::Claude, &bob.id).err().unwrap();
    assert!(error.contains("cannot recover"));
    assert_eq!(fs::read(profile).unwrap(), original_profile);
    let result = super::super::ops::ensure_active_saved(&store, Some(Provider::Claude));
    assert!(result.saved.is_empty());
}

#[cfg(unix)]
#[test]
fn switch_preserves_claude_credentials_if_metadata_write_fails() {
    use std::os::unix::fs::PermissionsExt;
    let store = scratch();
    write_claude_login(&store, "bob", "bob@example.com", "fake-bob");
    let (bob, _) = snapshot_default(&store, Provider::Claude, None).unwrap();
    write_claude_login(&store, "ann", "ann@example.com", "fake-ann");
    let credentials = store.home().join(".claude/.credentials.json");
    let metadata = store.home().join(".claude.json");
    let before_credentials = fs::read(&credentials).unwrap();
    let before_metadata = fs::read(&metadata).unwrap();
    let original_permissions = fs::metadata(store.home()).unwrap().permissions();
    fs::set_permissions(store.home(), fs::Permissions::from_mode(0o500)).unwrap();
    let result = switch(&store, Provider::Claude, &bob.id);
    fs::set_permissions(store.home(), original_permissions).unwrap();
    assert!(result.is_err());
    assert_eq!(fs::read(credentials).unwrap(), before_credentials);
    assert_eq!(fs::read(metadata).unwrap(), before_metadata);
}

#[test]
fn autosave_preserves_unregistered_profile_on_disk() {
    let store = scratch();
    write_claude_login(&store, "ann", "ann@example.com", "new-fake-token");
    let orphan = store.profile_dir(Provider::Claude, "ann");
    fs::create_dir_all(&orphan).unwrap();
    let path = orphan.join(".credentials.json");
    fs::write(&path, "orphan-fake-token").unwrap();
    let result = super::super::ops::ensure_active_saved(&store, Some(Provider::Claude));
    assert_eq!(result.saved.len(), 1);
    assert_eq!(result.saved[0].id, "ann-example");
    assert!(result.warnings.is_empty());
    assert_eq!(fs::read_to_string(path).unwrap(), "orphan-fake-token");
    assert_eq!(store.load().unwrap().accounts[0].id, "ann-example");
}

#[test]
fn switch_from_copilot_signed_out_settings_preserves_them() {
    let store = scratch();
    write_copilot_config(&store, "alice");
    let (alice, _) = snapshot_default(&store, Provider::Copilot, None).unwrap();
    let path = store.home().join(".copilot/config.json");
    fs::write(
        &path,
        r#"{"trustedFolders":["/example"],"copilotTokens":{},"authTokens":{}}"#,
    )
    .unwrap();
    switch(&store, Provider::Copilot, &alice.id).unwrap();
    let config = read(path);
    assert_eq!(config["trustedFolders"], json!(["/example"]));
    assert_eq!(config["lastLoggedInUser"]["login"], "alice");
}

fn two_providers_sharing_an_id() -> Store {
    let store = scratch();
    write_claude_login(&store, "u1", "a@example.com", "a1");
    snapshot_default(&store, Provider::Claude, Some("work")).unwrap();
    write_claude_login(&store, "u2", "b@example.com", "b1");
    snapshot_default(&store, Provider::Claude, Some("mxm")).unwrap();
    let auth = store.home().join("auth.json");
    fs::write(&auth, codex_auth("s1", "c@example.com", "acct", "c1")).unwrap();
    import_file(&store, Provider::Codex, &auth, Some("work")).unwrap();
    store
}

#[test]
fn provider_names_are_forgiving_and_errors_say_what_is_valid() {
    for alias in ["Claude", "ANTHROPIC", "claude-code"] {
        assert_eq!(Provider::parse(alias).unwrap(), Provider::Claude);
    }
    assert_eq!(Provider::parse("OpenAI").unwrap(), Provider::Codex);
    let error = Provider::parse("claud").unwrap_err();
    assert!(error.contains("did you mean \"claude\""), "{error}");
    assert!(error.contains("claude|codex|copilot"), "{error}");
}

#[test]
fn an_id_unique_across_providers_needs_no_provider_but_a_shared_one_lists_choices() {
    let store = two_providers_sharing_an_id();
    assert_eq!(
        store.resolve(None, "mxm").unwrap().provider,
        Provider::Claude
    );
    assert_eq!(store.resolve(None, "MXM").unwrap().id, "mxm");

    let error = store.resolve(None, "work").unwrap_err();
    assert!(error.contains("claude and codex"), "{error}");
    assert_eq!(
        store
            .resolve(Some(Provider::Codex), "work")
            .unwrap()
            .provider,
        Provider::Codex
    );
}

#[test]
fn unknown_ids_get_suggestions_and_wrong_provider_points_at_the_right_one() {
    let store = two_providers_sharing_an_id();
    let error = store.resolve(None, "mxn").unwrap_err();
    assert!(error.contains("did you mean \"mxm\""), "{error}");
    assert!(error.contains("registered:"), "{error}");
    let error = store.resolve(Some(Provider::Codex), "mxm").unwrap_err();
    assert!(error.contains("is a claude account"), "{error}");
}

#[test]
fn rename_moves_the_profile_keeps_the_login_and_refuses_clashes() {
    let store = two_providers_sharing_an_id();
    let renamed = store.rename(None, "mxm", "Team-B").unwrap();
    assert_eq!(renamed.id, "team-b");
    assert!(!store.profile_dir(Provider::Claude, "mxm").exists());
    assert!(
        store
            .profile_dir(Provider::Claude, "team-b")
            .join(".credentials.json")
            .exists()
    );
    // Same login keeps being recognized, so a refresh does not add a duplicate.
    write_claude_login(&store, "u2", "b@example.com", "b2");
    let (again, outcome) = snapshot_default(&store, Provider::Claude, None).unwrap();
    assert_eq!(
        (again.id.as_str(), outcome),
        ("team-b", AddOutcome::Refreshed)
    );

    let clash = store
        .rename(Some(Provider::Claude), "team-b", "work")
        .unwrap_err();
    assert!(clash.contains("already in use"), "{clash}");
    // The same id under another provider is not a clash.
    assert!(
        store
            .rename(Some(Provider::Codex), "work", "team-b")
            .is_ok()
    );
}

#[test]
fn bare_account_prints_help_with_list_first_instead_of_listing() {
    let commands: Vec<&str> = super::super::cli::HELP
        .lines()
        .filter(|line| line.starts_with("  "))
        .collect();
    assert!(commands[0].trim_start().starts_with("list "));
    assert!(commands[1].trim_start().starts_with("current "));
    assert!(super::super::cli::HELP.lines().count() <= 30, "help must stay short");
    assert!(super::super::cli::HELP.contains("Examples:"));
    // No store or network access: help works with no HOME or config at all.
    assert_eq!(super::super::cli::run(&[]), Ok(0));
}

#[test]
fn interrupted_claude_write_requires_manual_repair_and_preserves_files() {
    let store = scratch();
    let layout = Provider::Claude.spec().default_layout(store.home());
    fs::create_dir_all(layout.credentials.parent().unwrap()).unwrap();
    let marker = layout.credentials.with_extension("json.aifuel-pending");
    let old_identity = br#"{\"oauthAccount\":{\"accountUuid\":\"old\"}}"#.to_vec();
    let new_identity = br#"{\"oauthAccount\":{\"accountUuid\":\"new\"}}"#.to_vec();
    let old_credentials = b"old credentials".to_vec();
    let new_credentials = b"new credentials".to_vec();
    let journal = json!({"old_identity": old_identity, "old_credentials": old_credentials, "new_identity": new_identity, "new_credentials": new_credentials});
    fs::write(&layout.identity, &old_identity).unwrap();
    fs::write(&layout.credentials, &old_credentials).unwrap();
    fs::write(&marker, serde_json::to_vec(&journal).unwrap()).unwrap();
    fs::write(&layout.identity, &new_identity).unwrap();
    let _lock = store.lock().unwrap();
    let error = super::super::spec::recover_claude_write(&layout).unwrap_err();
    assert!(error.contains("cannot recover"));
    assert_eq!(fs::read(&layout.identity).unwrap(), new_identity);
    assert_eq!(fs::read(&layout.credentials).unwrap(), old_credentials);
    assert!(marker.exists());
    fs::write(&layout.credentials, &new_credentials).unwrap();
    assert!(super::super::spec::recover_claude_write(&layout).is_err());
    assert_eq!(fs::read(&layout.credentials).unwrap(), new_credentials);
    assert!(marker.exists());
}

#[test]
fn unrelated_accounts_and_removal_ignore_a_damaged_claude_journal() {
    let store = scratch();
    write_claude_login(&store, "alice", "alice@example.com", "fake-alice");
    let (alice, _) = snapshot_default(&store, Provider::Claude, Some("alice")).unwrap();
    let spec = Provider::Claude.spec();
    let layout = spec.profile_layout(&store.profile_dir(Provider::Claude, &alice.id));
    let marker = layout.credentials.with_extension("json.aifuel-pending");
    fs::write(&marker, b"damaged journal").unwrap();
    fs::create_dir_all(store.home().join(".codex")).unwrap();
    fs::write(
        store.home().join(".codex/auth.json"),
        codex_auth("bob", "bob@example.com", "workspace", "fake-bob"),
    )
    .unwrap();
    let (bob, _) = snapshot_default(&store, Provider::Codex, Some("bob")).unwrap();
    assert_eq!(bob.id, "bob");
    let _lock = store.lock().unwrap();
    assert!(super::super::spec::recover_claude_write(&layout).is_err());
    store.remove(Provider::Claude, &alice.id).unwrap();
    assert!(!marker.exists());
}

#[test]
fn run_refuses_pending_switch_without_changing_credentials() {
    let store = scratch();
    write_claude_login(&store, "bob", "bob@example.com", "fake-bob");
    let (bob, _) = snapshot_default(&store, Provider::Claude, Some("bob")).unwrap();
    let layout = Provider::Claude.spec().default_layout(store.home());
    let bob_identity = fs::read(&layout.identity).unwrap();
    let bob_credentials = fs::read(&layout.credentials).unwrap();
    write_claude_login(&store, "ann", "ann@example.com", "fake-ann");
    let ann_identity = fs::read(&layout.identity).unwrap();
    let ann_credentials = fs::read(&layout.credentials).unwrap();
    let journal = json!({"old_identity": ann_identity, "old_credentials": ann_credentials, "new_identity": bob_identity, "new_credentials": bob_credentials});
    fs::write(
        layout.credentials.with_extension("json.aifuel-pending"),
        serde_json::to_vec(&journal).unwrap(),
    )
    .unwrap();
    fs::write(&layout.identity, &bob_identity).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let error = rt
        .block_on(choose(&store, Provider::Claude, Some(&bob.id)))
        .unwrap_err();
    assert!(error.contains("cannot recover"));
    assert_eq!(fs::read(&layout.credentials).unwrap(), ann_credentials);
}

#[test]
fn run_rechecks_default_before_installing_profile() {
    let store = scratch();
    write_claude_login(&store, "bob", "bob@example.com", "fake-bob");
    let (bob, _) = snapshot_default(&store, Provider::Claude, Some("bob")).unwrap();
    write_claude_login(&store, "ann", "ann@example.com", "fake-ann");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let selected = rt
        .block_on(choose(&store, Provider::Claude, Some(&bob.id)))
        .unwrap();
    switch(&store, Provider::Claude, &bob.id).unwrap();
    let error = Session::start(&store, selected, 90.0, Duration::from_secs(60))
        .err()
        .unwrap();
    assert!(error.contains("default claude login"));
    assert!(!store.run_dir(Provider::Claude).exists());
    let error = rt
        .block_on(choose(&store, Provider::Claude, Some(&bob.id)))
        .err()
        .unwrap();
    assert!(error.contains("stop Claude and all other credential writers"));
    assert!(error.contains("--offline-confirmed"));
    assert!(error.contains("until the switch finishes"));
}

#[test]
fn run_refuses_reused_account_id_after_selection() {
    let store = scratch();
    write_claude_login(&store, "bob", "bob@example.com", "fake-bob");
    let (bob, _) = snapshot_default(&store, Provider::Claude, Some("bob")).unwrap();
    write_claude_login(&store, "ann", "ann@example.com", "fake-ann");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let selected = rt
        .block_on(choose(&store, Provider::Claude, Some(&bob.id)))
        .unwrap();
    {
        let _lock = store.lock().unwrap();
        store.remove(Provider::Claude, &bob.id).unwrap();
    }
    snapshot_default(&store, Provider::Claude, Some("bob")).unwrap();
    let error = Session::start(&store, selected, 90.0, Duration::from_secs(60))
        .err()
        .unwrap();
    assert!(error.contains("account changed"));
}

#[test]
fn run_stops_child_when_watch_fails() {
    let store = scratch();
    let file = store.home().join("other-auth.json");
    fs::write(
        &file,
        codex_auth("bob", "bob@example.com", "workspace", "fake-bob"),
    )
    .unwrap();
    let (account, _) = import_file(&store, Provider::Codex, &file, Some("bob")).unwrap();
    let mut session = Session::start(&store, account, 90.0, Duration::from_millis(50)).unwrap();
    let index = store
        .home()
        .parent()
        .unwrap()
        .join("config/aifuel/accounts.json");
    fs::write(index, b"invalid json").unwrap();
    let pidfile = store.home().join("child.pid");
    let rotated = store.home().join("rotated-watch.json");
    fs::write(
        &rotated,
        codex_auth("bob", "bob@example.com", "workspace", "fake-rotated"),
    )
    .unwrap();
    let command = vec![
        "sh".to_owned(),
        "-c".to_owned(),
        format!(
            "echo $$ > '{}'; cp '{}' \"$CODEX_HOME/auth.json\"; exec sleep 30",
            pidfile.display(),
            rotated.display()
        ),
    ];
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    assert!(rt.block_on(session.supervise(&command)).is_err());
    let pid: u32 = fs::read_to_string(pidfile).unwrap().trim().parse().unwrap();
    assert!(!super::super::fsutil::is_running(pid));
}

#[test]
fn run_allows_api_key_only_codex_but_rejects_ambiguous_or_malformed_defaults() {
    let store = scratch();
    let file = store.home().join("other-auth.json");
    fs::write(
        &file,
        codex_auth("bob", "bob@example.com", "workspace", "fake-bob"),
    )
    .unwrap();
    let (bob, _) = import_file(&store, Provider::Codex, &file, Some("bob")).unwrap();
    let path = store.home().join(".codex/auth.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for config in [
        json!({"auth_mode":"apikey", "OPENAI_API_KEY":"fake-key"}),
        json!({"OPENAI_API_KEY":"fake-key"}),
    ] {
        let contents = config.to_string();
        fs::write(&path, &contents).unwrap();
        let selected = rt
            .block_on(choose(&store, Provider::Codex, Some(&bob.id)))
            .unwrap();
        let session = Session::start(&store, selected, 90.0, Duration::from_secs(60)).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), contents);
        session.finish().unwrap();
    }
    for contents in [
        "{not json",
        r#"{"auth_mode":"apikey","OPENAI_API_KEY":"fake-key","tokens":{"access_token":"fake-oauth"}}"#,
        r#"{"auth_mode":"chatgpt","OPENAI_API_KEY":"fake-key"}"#,
    ] {
        fs::write(&path, contents).unwrap();
        assert!(
            rt.block_on(choose(&store, Provider::Codex, Some(&bob.id)))
                .is_err()
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), contents);
    }
}

#[test]
fn quota_selected_switch_refuses_a_replaced_identity() {
    let store = scratch();
    write_claude_login(&store, "bob", "bob@example.com", "fake-bob");
    let (bob, _) = snapshot_default(&store, Provider::Claude, Some("slot")).unwrap();
    write_claude_login(&store, "ann", "ann@example.com", "fake-ann");
    {
        let _lock = store.lock().unwrap();
        store.remove(Provider::Claude, &bob.id).unwrap();
    }
    write_claude_login(&store, "carol", "carol@example.com", "fake-carol");
    snapshot_default(&store, Provider::Claude, Some("slot")).unwrap();
    write_claude_login(&store, "ann", "ann@example.com", "fake-ann");
    let path = store.home().join(".claude/.credentials.json");
    let original = fs::read(&path).unwrap();
    let error = super::super::switch::switch_checked(
        &store,
        Provider::Claude,
        &bob.id,
        Some(&bob.identity),
        true,
    )
    .err()
    .unwrap();
    assert!(error.contains("account changed"));
    assert_eq!(fs::read(path).unwrap(), original);
}

#[test]
fn run_retains_rotated_credentials_if_accounts_lock_is_busy() {
    let store = scratch();
    let source = store.home().join("bob-auth.json");
    fs::write(
        &source,
        codex_auth("bob", "bob@example.com", "workspace", "fake-old"),
    )
    .unwrap();
    let (account, _) = import_file(&store, Provider::Codex, &source, Some("bob")).unwrap();
    let mut session = Session::start(&store, account, 90.0, Duration::from_millis(20)).unwrap();
    let rotated = store.home().join("rotated.json");
    fs::write(
        &rotated,
        codex_auth("bob", "bob@example.com", "workspace", "fake-rotated"),
    )
    .unwrap();
    let held = store.lock().unwrap();
    let command = vec![
        "sh".to_owned(),
        "-c".to_owned(),
        format!(
            "cp '{}' \"$CODEX_HOME/auth.json\"; sleep .1",
            rotated.display()
        ),
    ];
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    assert!(rt.block_on(session.supervise(&command)).is_err());
    let error = session.finish().unwrap_err();
    assert!(error.contains("session data retained"));
    let scratch = store.run_dir(Provider::Codex);
    let saved: Value = read(scratch.join("auth.json"));
    assert_eq!(saved["tokens"]["access_token"], "fake-rotated");
    drop(held);
    session.finish().unwrap();
    assert!(!scratch.exists());
    let profile = read(store.profile_dir(Provider::Codex, "bob").join("auth.json"));
    assert_eq!(profile["tokens"]["access_token"], "fake-rotated");
}

#[test]
fn run_does_not_overwrite_newer_profile_and_retains_conflicting_scratch() {
    let store = scratch();
    let source = store.home().join("bob-auth.json");
    fs::write(
        &source,
        codex_auth("bob", "bob@example.com", "workspace", "fake-old"),
    )
    .unwrap();
    let (account, _) = import_file(&store, Provider::Codex, &source, Some("bob")).unwrap();
    let session = Session::start(&store, account, 90.0, Duration::from_secs(60)).unwrap();
    let profile = store.profile_dir(Provider::Codex, "bob").join("auth.json");
    let scratch = store.run_dir(Provider::Codex).join("auth.json");
    fs::write(
        &profile,
        codex_auth("bob", "bob@example.com", "workspace", "fake-new-profile"),
    )
    .unwrap();
    session.sync_back().unwrap();
    assert_eq!(
        read(profile.clone())["tokens"]["access_token"],
        "fake-new-profile"
    );
    fs::write(
        &scratch,
        codex_auth("bob", "bob@example.com", "workspace", "fake-new-scratch"),
    )
    .unwrap();
    let error = session.finish().unwrap_err();
    assert!(error.contains("session data retained"));
    assert_eq!(read(profile)["tokens"]["access_token"], "fake-new-profile");
    assert_eq!(read(scratch)["tokens"]["access_token"], "fake-new-scratch");
}

#[test]
fn run_accepts_formatting_only_profile_change_before_token_refresh() {
    let store = scratch();
    let source = store.home().join("format-auth.json");
    let mut original: Value = serde_json::from_str(&codex_auth(
        "bob",
        "bob@example.com",
        "workspace",
        "fake-old",
    ))
    .unwrap();
    original["unknownField"] = json!({"mustRemainVisibleToConflictDetection": true});
    fs::write(&source, serde_json::to_vec(&original).unwrap()).unwrap();
    let (account, _) = import_file(&store, Provider::Codex, &source, Some("bob")).unwrap();
    let session = Session::start(&store, account, 90.0, Duration::from_secs(60)).unwrap();
    let profile = store.profile_dir(Provider::Codex, "bob").join("auth.json");
    let scratch = store.run_dir(Provider::Codex).join("auth.json");
    fs::write(&profile, serde_json::to_vec_pretty(&original).unwrap()).unwrap();
    let mut refreshed = original.clone();
    refreshed["tokens"]["access_token"] = json!("fake-rotated");
    fs::write(&scratch, serde_json::to_vec(&refreshed).unwrap()).unwrap();
    session.finish().unwrap();
    assert_eq!(read(profile), refreshed);
}

#[test]
fn claude_switch_boundary_requires_offline_confirmation() {
    let store = scratch();
    write_claude_login(&store, "bob", "bob@example.com", "fake-bob");
    let (bob, _) = snapshot_default(&store, Provider::Claude, Some("bob")).unwrap();
    write_claude_login(&store, "ann", "ann@example.com", "fake-ann");
    let credentials = store.home().join(".claude/.credentials.json");
    let before = fs::read(&credentials).unwrap();
    let bin = store.home().join("claude");
    fs::copy("/bin/sleep", &bin).unwrap();
    let mut running = std::process::Command::new(&bin).arg("60").spawn().unwrap();
    for _ in 0..200 {
        let comm = fs::read_to_string(format!("/proc/{}/comm", running.id()));
        if comm.is_ok_and(|c| c.trim() == "claude") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let error = super::super::switch::switch(&store, Provider::Claude, &bob.id)
        .err()
        .unwrap();
    running.kill().unwrap();
    running.wait().unwrap();
    assert!(error.contains("Claude is running"), "{error}");
    assert_eq!(fs::read(&credentials).unwrap(), before);
    super::super::switch::switch_offline_confirmed(&store, Provider::Claude, &bob.id).unwrap();
    assert_ne!(fs::read(credentials).unwrap(), before);
}

use super::auto::{Decision, decide};
use super::ops::{import_file, snapshot_default};
use super::quota::{AccountView, Candidate, pick_best};
use super::run::{Session, choose, leading_options, stop};
use super::spec::Provider;
use super::store::{AddOutcome, Store};
use super::switch::switch;
use aifuel_core::QuotaWindow;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

/// A scratch home + config pair under target/, never the real ones.
fn scratch() -> Store {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/account-tests")
        .join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("home")).unwrap();
    Store::new(root.join("home"), root.join("config/aifuel"))
}

fn write_claude_login(store: &Store, uuid: &str, email: &str, token: &str) {
    let home = store.home();
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::write(
        home.join(".claude/.credentials.json"),
        json!({"claudeAiOauth": {"accessToken": token, "refreshToken": format!("r-{token}")}})
            .to_string(),
    )
    .unwrap();
    let path = home.join(".claude.json");
    let mut config: Value = fs::read_to_string(&path)
        .map(|text| serde_json::from_str(&text).unwrap())
        .unwrap_or_else(|_| json!({"numStartups": 7, "projects": {"/x": {"a": 1}}}));
    config["oauthAccount"] = json!({"accountUuid": uuid, "emailAddress": email});
    fs::write(path, config.to_string()).unwrap();
}

fn codex_auth(sub: &str, email: &str, account: &str, token: &str) -> String {
    let claims = URL_SAFE_NO_PAD.encode(json!({"sub": sub, "email": email}).to_string());
    json!({
        "auth_mode": "chatgpt",
        "tokens": {"id_token": format!("h.{claims}.s"), "access_token": token, "refresh_token": "r", "account_id": account}
    })
    .to_string()
}

fn read(path: PathBuf) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn snapshot_dedupes_by_identity_and_refreshes_tokens() {
    let store = scratch();
    write_claude_login(&store, "u1", "dq@example.com", "t1");
    let (account, outcome) = snapshot_default(&store, Provider::Claude, None).unwrap();
    assert_eq!((account.id.as_str(), outcome), ("dq", AddOutcome::Added));

    write_claude_login(&store, "u1", "dq@example.com", "t2");
    let (again, outcome) = snapshot_default(&store, Provider::Claude, None).unwrap();
    assert_eq!(
        (again.id, outcome),
        ("dq".to_owned(), AddOutcome::Refreshed)
    );
    assert_eq!(store.load().unwrap().accounts.len(), 1);
    let profile = read(
        store
            .profile_dir(Provider::Claude, "dq")
            .join(".credentials.json"),
    );
    assert_eq!(profile["claudeAiOauth"]["accessToken"], "t2");

    write_claude_login(&store, "u2", "dq@other.com", "t3");
    let (second, _) = snapshot_default(&store, Provider::Claude, None).unwrap();
    assert_eq!(second.id, "dq-other");

    write_claude_login(&store, "u3", "dq@other.com", "t4");
    let (third, _) = snapshot_default(&store, Provider::Claude, None).unwrap();
    assert_eq!(third.id, "dq-2");
}

#[test]
fn switch_installs_target_patches_only_oauth_account_and_syncs_previous_back() {
    let store = scratch();
    write_claude_login(&store, "u1", "a@example.com", "a1");
    snapshot_default(&store, Provider::Claude, Some("a")).unwrap();
    write_claude_login(&store, "u2", "b@example.com", "b1");
    snapshot_default(&store, Provider::Claude, Some("b")).unwrap();
    // The harness refreshed b's token while it was the default login.
    write_claude_login(&store, "u2", "b@example.com", "b2");

    let report = switch(&store, Provider::Claude, "a").unwrap();
    assert_eq!(report.previous.unwrap().id, "b");

    let home = store.home();
    assert_eq!(
        read(home.join(".claude/.credentials.json"))["claudeAiOauth"]["accessToken"],
        "a1"
    );
    let config = read(home.join(".claude.json"));
    assert_eq!(config["oauthAccount"]["emailAddress"], "a@example.com");
    assert_eq!(config["numStartups"], 7);
    assert_eq!(config["projects"]["/x"]["a"], 1);
    let synced = read(
        store
            .profile_dir(Provider::Claude, "b")
            .join(".credentials.json"),
    );
    assert_eq!(synced["claudeAiOauth"]["accessToken"], "b2");
    assert_eq!(store.active(Provider::Claude).unwrap().unwrap().id, "a");
    assert!(store.backup_dir().join(".claude.json.bak").exists());
}

#[test]
fn codex_import_reads_email_from_id_token_and_switch_writes_auth_json() {
    let store = scratch();
    let file = store.home().join("auth_x.json");
    fs::write(&file, codex_auth("sub1", "x@example.com", "acct", "tok-x")).unwrap();
    let (account, _) = import_file(&store, Provider::Codex, &file, Some("x")).unwrap();
    assert_eq!(account.label, "x@example.com");

    switch(&store, Provider::Codex, "x").unwrap();
    let auth = read(store.home().join(".codex/auth.json"));
    assert_eq!(auth["tokens"]["access_token"], "tok-x");
    assert!(switch(&store, Provider::Codex, "x").unwrap().already_active);
}

#[test]
fn run_sets_profile_env_links_shared_items_and_refuses_the_active_account() {
    let store = scratch();
    // Codex rebuilds its state database in an empty home (slow enough to
    // fail a relaunch), so the run shares it; other auth snapshots stay out.
    fs::create_dir_all(store.home().join(".codex")).unwrap();
    fs::write(store.home().join(".codex/state_5.sqlite"), "").unwrap();
    fs::write(store.home().join(".codex/auth_other.json"), "{}").unwrap();
    for (name, sub) in [("p", "s1"), ("q", "s2")] {
        let file = store.home().join(format!("auth_{name}.json"));
        fs::write(
            &file,
            codex_auth(sub, &format!("{name}@example.com"), "acct", "tok"),
        )
        .unwrap();
        import_file(&store, Provider::Codex, &file, Some(name)).unwrap();
    }
    switch(&store, Provider::Codex, "p").unwrap();

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let refused = rt
        .block_on(choose(&store, Provider::Codex, Some("p")))
        .unwrap_err();
    assert!(refused.contains("default codex login"));

    let account = rt
        .block_on(choose(&store, Provider::Codex, Some("q")))
        .unwrap();
    let mut session = Session::start(&store, account, 90.0, Duration::from_secs(3600)).unwrap();
    let scratch_dir = store.run_dir(Provider::Codex);
    let check = format!("test \"$CODEX_HOME\" = '{}'", scratch_dir.display());
    let command = ["sh".to_owned(), "-c".to_owned(), check];
    assert_eq!(rt.block_on(session.supervise(&command)).unwrap(), 0);
    let link = fs::read_link(scratch_dir.join("sessions")).unwrap();
    assert_eq!(link, store.home().join(".codex/sessions"));
    let link = fs::read_link(scratch_dir.join("state_5.sqlite")).unwrap();
    assert_eq!(link, store.home().join(".codex/state_5.sqlite"));
    assert!(!scratch_dir.join("auth_other.json").exists());
    let auth = fs::symlink_metadata(scratch_dir.join("auth.json")).unwrap();
    assert!(
        auth.is_file(),
        "the run's own login must not point at the default"
    );
    session.finish();
    assert!(!scratch_dir.exists());
    assert!(store.home().join(".codex/sessions").is_dir());
}

fn window(remaining: f64, resets_at: f64) -> QuotaWindow {
    QuotaWindow::new(
        "w",
        "5h",
        Some(100.0 - remaining),
        Some(remaining),
        Some(resets_at),
    )
}

fn view(id: &str, active: bool, ok: bool, windows: Vec<QuotaWindow>) -> AccountView {
    AccountView {
        provider: Provider::Claude,
        id: id.to_owned(),
        label: id.to_owned(),
        active,
        plan: None,
        ok,
        detail: None,
        windows,
    }
}

#[test]
fn best_account_has_most_headroom_on_its_tightest_window_then_soonest_reset() {
    let pick = |candidates: &[Candidate]| pick_best(candidates).map(|c| c.id.clone());
    let candidate = |id: &str, headroom, resets_at| Candidate {
        id: id.to_owned(),
        headroom,
        resets_at,
    };
    assert_eq!(
        pick(&[
            candidate("a", 20.0, Some(1.0)),
            candidate("b", 60.0, Some(9.0))
        ]),
        Some("b".into())
    );
    assert_eq!(
        pick(&[
            candidate("a", 50.0, Some(9.0)),
            candidate("b", 50.0, Some(3.0))
        ]),
        Some("b".into())
    );
    assert_eq!(
        pick(&[candidate("a", 50.0, None), candidate("b", 50.0, Some(3.0))]),
        Some("b".into())
    );
    assert_eq!(pick(&[]), None);
}

#[test]
fn auto_switches_only_past_threshold_to_a_usable_better_account() {
    let tight = vec![window(40.0, 5.0), window(5.0, 9.0)];
    let views = vec![
        view("active", true, true, tight.clone()),
        view("broken", false, false, vec![window(100.0, 1.0)]),
        view(
            "ok",
            false,
            true,
            vec![window(70.0, 2.0), window(80.0, 3.0)],
        ),
    ];
    assert_eq!(
        decide(&views, Provider::Claude, 90.0),
        Decision::Switch("ok".into())
    );
    assert_eq!(decide(&views, Provider::Claude, 99.0), Decision::Stay);

    let only_worse = vec![
        view("active", true, true, tight),
        view("low", false, true, vec![window(2.0, 1.0)]),
    ];
    assert_eq!(
        decide(&only_worse, Provider::Claude, 90.0),
        Decision::NoBetterAccount
    );
}

#[test]
fn codex_identity_includes_sub_so_one_workspace_with_two_users_stays_two_accounts() {
    let store = scratch();
    for (name, sub) in [("a", "sub1"), ("b", "sub2")] {
        let file = store.home().join(format!("auth_{name}.json"));
        fs::write(
            &file,
            codex_auth(sub, &format!("{name}@example.com"), "shared-acct", "t"),
        )
        .unwrap();
        import_file(&store, Provider::Codex, &file, Some(name)).unwrap();
    }
    assert_eq!(store.load().unwrap().accounts.len(), 2);
}

#[test]
fn account_ids_cannot_escape_the_profile_directory() {
    let store = scratch();
    write_claude_login(&store, "u1", "a@example.com", "a1");
    for bad in ["../x", "a/b", ".hidden", ""] {
        assert!(
            snapshot_default(&store, Provider::Claude, Some(bad)).is_err(),
            "{bad:?}"
        );
    }
}

#[test]
fn codex_relaunch_resumes_the_conversation_its_own_process_writes() {
    // Two Codex sessions share one conversation store and the newest rollout
    // belongs to the other one, so "newest file" would resume the wrong chat.
    let day = scratch().home().join("sessions/2026/01/02");
    fs::create_dir_all(&day).unwrap();
    let rollout = |name: &str, session: &str| {
        let path = day.join(format!("rollout-2026-01-02T00-00-00-{name}.jsonl"));
        let meta = json!({"type": "session_meta", "payload": {"id": name, "session_id": session}});
        fs::write(&path, format!("{meta}\n")).unwrap();
        path
    };
    let mine = rollout("thread-mine", "root-mine");
    std::thread::sleep(Duration::from_millis(20));
    let theirs = rollout("thread-theirs", "root-theirs");
    let hold = |script: &str, file: &PathBuf| {
        std::process::Command::new("sh")
            .args(["-c", script])
            .arg(file)
            .arg(&theirs)
            .spawn()
            .unwrap()
    };
    // Ours appends to its rollout from a grandchild, as the codex launcher
    // does, and also reads the newer one, as Codex does with past sessions.
    let mut ours = hold("sleep 30 3>>\"$0\" 4<\"$1\"; :", &mine);
    let mut other = hold("exec sleep 30 3>>\"$0\"", &theirs);

    let open_session = Provider::Codex.spec().open_session;
    let mut found = None;
    for _ in 0..100 {
        found = open_session(ours.id());
        if found.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    for child in [&mut ours, &mut other] {
        let _ = child.kill();
        let _ = child.wait();
    }
    // The root id, so a subagent thread's rollout still resumes the main chat.
    assert_eq!(found.as_deref(), Some("root-mine"));
}

#[test]
fn supervised_run_syncs_rotated_tokens_back_to_the_owning_profile() {
    let store = scratch();
    let write = |name: &str, token: &str| {
        let file = store.home().join(format!("auth_{name}.json"));
        fs::write(
            &file,
            codex_auth(name, &format!("{name}@example.com"), name, token),
        )
        .unwrap();
        file
    };
    import_file(&store, Provider::Codex, &write("p", "p1"), Some("p")).unwrap();
    import_file(&store, Provider::Codex, &write("q", "q1"), Some("q")).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let account = rt
        .block_on(choose(&store, Provider::Codex, Some("q")))
        .unwrap();
    let session = Session::start(&store, account, 90.0, Duration::from_secs(3600)).unwrap();

    // The harness rotated q's tokens inside its scratch directory.
    fs::write(
        store.run_dir(Provider::Codex).join("auth.json"),
        codex_auth("q", "q@example.com", "q", "q2"),
    )
    .unwrap();
    session.sync_back().unwrap();

    let profile = read(store.profile_dir(Provider::Codex, "q").join("auth.json"));
    assert_eq!(profile["tokens"]["access_token"], "q2");
    session.finish();
}

#[test]
fn run_arguments_need_one_selector_and_a_command() {
    let parse =
        |args: &[&str]| super::run::parse(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
    assert!(parse(&["x", "--", "claude"]).is_ok());
    assert!(parse(&["--auto", "--", "codex"]).is_ok());
    assert!(parse(&["x", "claude"]).is_err());
    assert!(parse(&["--", "claude"]).is_err());
    assert!(parse(&["x", "--auto", "--", "claude"]).is_err());
    assert!(parse(&["x", "--"]).is_err());
}

#[test]
fn account_listing_never_contains_token_values() {
    let store = scratch();
    write_claude_login(&store, "u1", "a@example.com", "SECRET-ACCESS");
    snapshot_default(&store, Provider::Claude, Some("a")).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let views = rt
        .block_on(super::quota::collect_views(&store, None, false))
        .unwrap();
    let text = serde_json::to_string(&views).unwrap();
    assert!(!text.contains("SECRET-ACCESS") && !text.contains("r-SECRET"));
}

#[test]
fn stopping_a_harness_also_stops_the_binary_its_launcher_started() {
    // `codex` is often a launcher script; if its child survives, it keeps the
    // conversation locked and the relaunch reports "open in another app".
    let marker = scratch().home().join("grandchild.pid");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let grandchild: u32 = rt.block_on(async {
        let mut child = tokio::process::Command::new("sh")
            .args(["-c", "sleep 300 & echo $! > \"$0\"; wait"])
            .arg(&marker)
            .spawn()
            .unwrap();
        let pid = loop {
            if let Some(pid) = fs::read_to_string(&marker)
                .ok()
                .and_then(|text| text.trim().parse().ok())
            {
                break pid;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        stop(&mut child).await;
        pid
    });
    let stat = fs::read_to_string(format!("/proc/{grandchild}/stat")).unwrap_or_default();
    assert!(
        stat.is_empty() || stat.contains(") Z "),
        "grandchild {grandchild} still running"
    );
}

#[test]
fn codex_relaunch_keeps_the_users_options_and_drops_the_prompt() {
    let args: Vec<String> = [
        "-c",
        "k=v",
        "--yolo",
        "-m",
        "gpt",
        "fix the bug",
        "--search",
    ]
    .map(str::to_owned)
    .into();
    let value_options = Provider::Codex.spec().value_options.unwrap();
    assert_eq!(
        leading_options(&args, value_options),
        ["-c", "k=v", "--yolo", "-m", "gpt"]
    );
}

fn write_copilot_config(store: &Store, active: &str) {
    let users = ["alice", "bob"];
    let tokens: serde_json::Map<String, Value> = users
        .iter()
        .map(|user| {
            (
                format!("https://github.com:{user}"),
                json!(format!("tok-{user}")),
            )
        })
        .collect();
    let auth: serde_json::Map<String, Value> = users
        .iter()
        .map(|user| {
            (
                format!("https://github.com:{user}:github"),
                json!({"token": format!("auth-{user}")}),
            )
        })
        .collect();
    let config = json!({
        "trustedFolders": ["/work"],
        "copilotTokens": tokens,
        "authTokens": auth,
        "lastLoggedInUser": {"host": "https://github.com", "login": active},
        "loggedInUsers": users.iter().map(|u| json!({"host": "https://github.com", "login": u})).collect::<Vec<_>>(),
    });
    let dir = store.home().join(".copilot");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("config.json"),
        format!("// managed automatically\n{config}"),
    )
    .unwrap();
}

#[test]
fn copilot_switch_changes_only_the_active_user_and_a_profile_holds_one_user() {
    let store = scratch();
    write_copilot_config(&store, "alice");
    snapshot_default(&store, Provider::Copilot, None).unwrap();
    write_copilot_config(&store, "bob");
    snapshot_default(&store, Provider::Copilot, None).unwrap();

    let profile = fs::read_to_string(
        store
            .profile_dir(Provider::Copilot, "alice")
            .join("config.json"),
    )
    .unwrap();
    assert!(profile.contains("tok-alice") && profile.contains("auth-alice"));
    assert!(
        !profile.contains("bob"),
        "a profile must not carry other users' tokens"
    );

    let report = switch(&store, Provider::Copilot, "alice").unwrap();
    assert_eq!(
        report.previous.map(|account| account.id).as_deref(),
        Some("bob")
    );
    let raw = fs::read_to_string(store.home().join(".copilot/config.json")).unwrap();
    assert!(raw.starts_with("// managed automatically\n"));
    let config: Value =
        serde_json::from_str(&raw.lines().skip(1).collect::<Vec<_>>().join("\n")).unwrap();
    assert_eq!(config["lastLoggedInUser"]["login"], "alice");
    assert_eq!(config["trustedFolders"], json!(["/work"]));
    assert_eq!(config["copilotTokens"]["https://github.com:bob"], "tok-bob");
    assert_eq!(config["loggedInUsers"].as_array().unwrap().len(), 2);
}

#[test]
fn copilot_profile_excludes_tokens_for_other_hosts_with_a_port() {
    let store = scratch();
    let dir = store.home().join(".copilot");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("config.json"),
        json!({
            "lastLoggedInUser": {"host": "https://enterprise.example", "login": "8443"},
            "copilotTokens": {
                "https://enterprise.example:8443": "active-fake-token",
                "https://enterprise.example:8443:bob": "other-fake-token"
            },
            "authTokens": {
                "https://enterprise.example:8443:github": {"token": "active-auth"},
                "https://enterprise.example:8443:bob:github": {"token": "other-auth"}
            }
        })
        .to_string(),
    )
    .unwrap();
    snapshot_default(&store, Provider::Copilot, None).unwrap();
    let profile = fs::read_to_string(
        store
            .profile_dir(Provider::Copilot, "8443")
            .join("config.json"),
    )
    .unwrap();
    assert!(profile.contains("active-fake-token"));
    assert!(profile.contains("active-auth"));
    assert!(!profile.contains("other-fake-token"));
    assert!(!profile.contains("other-auth"));
}

#[test]
fn switch_refuses_to_overwrite_unreadable_or_conflicting_credentials() {
    let store = scratch();
    write_claude_login(&store, "ann", "ann@example.com", "fake-ann");
    snapshot_default(&store, Provider::Claude, None).unwrap();
    let path = store.home().join(".claude/.credentials.json");
    let mismatched = br#"{"claudeAiOauth":{"accountUuid":"bob","accessToken":"fake-bob"}}"#;
    fs::write(&path, mismatched).unwrap();
    assert!(switch(&store, Provider::Claude, "ann").is_err());
    assert_eq!(fs::read(&path).unwrap(), mismatched);

    let codex = store.home().join(".codex/auth.json");
    fs::create_dir_all(codex.parent().unwrap()).unwrap();
    fs::write(
        &codex,
        codex_auth("id", "user@example.com", "workspace", "fake"),
    )
    .unwrap();
    let (target, _) = snapshot_default(&store, Provider::Codex, None).unwrap();
    let mixed = br#"{"auth_mode":"apikey","OPENAI_API_KEY":"fake-key","tokens":{"account_id":"workspace","access_token":"fake"}}"#;
    fs::write(&codex, mixed).unwrap();
    assert!(switch(&store, Provider::Codex, &target.id).is_err());
    assert_eq!(fs::read(&codex).unwrap(), mixed);
    fs::remove_file(&codex).unwrap();
    assert!(switch(&store, Provider::Codex, &target.id).is_ok());
}

#[test]
fn switch_to_claude_profile_without_metadata_drops_stale_metadata_only() {
    let store = scratch();
    let home = store.home();
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::write(
        home.join(".claude/.credentials.json"),
        json!({"claudeAiOauth":{"accountUuid":"bob","accessToken":"fake-bob"}}).to_string(),
    )
    .unwrap();
    let (bob, _) = snapshot_default(&store, Provider::Claude, Some("bob")).unwrap();
    write_claude_login(&store, "ann", "ann@example.com", "fake-ann");
    switch(&store, Provider::Claude, &bob.id).unwrap();
    let metadata = read(home.join(".claude.json"));
    assert!(metadata.get("oauthAccount").is_none());
    assert_eq!(metadata["numStartups"], 7);
    assert_eq!(store.active(Provider::Claude).unwrap().unwrap().id, bob.id);
}

#[test]
fn switch_preserves_claude_credentials_if_metadata_is_invalid() {
    let store = scratch();
    let home = store.home();
    fs::create_dir_all(home.join(".claude")).unwrap();
    let credentials = home.join(".claude/.credentials.json");
    fs::write(
        &credentials,
        json!({"claudeAiOauth":{"accountUuid":"bob","accessToken":"fake-bob"}}).to_string(),
    )
    .unwrap();
    let (bob, _) = snapshot_default(&store, Provider::Claude, Some("bob")).unwrap();
    let ann = json!({"claudeAiOauth":{"accountUuid":"ann","accessToken":"fake-ann"}}).to_string();
    fs::write(&credentials, &ann).unwrap();
    let metadata = home.join(".claude.json");
    fs::write(&metadata, "{ malformed").unwrap();
    assert!(switch(&store, Provider::Claude, &bob.id).is_err());
    assert_eq!(fs::read_to_string(&credentials).unwrap(), ann);
    assert_eq!(fs::read_to_string(metadata).unwrap(), "{ malformed");
}

#[test]
fn switch_preserves_claude_credentials_if_metadata_write_fails() {
    let store = scratch();
    write_claude_login(&store, "bob", "bob@example.com", "fake-bob");
    let (bob, _) = snapshot_default(&store, Provider::Claude, None).unwrap();
    write_claude_login(&store, "ann", "ann@example.com", "fake-ann");
    let credentials = store.home().join(".claude/.credentials.json");
    let metadata = store.home().join(".claude.json");
    let before_credentials = fs::read(&credentials).unwrap();
    let before_metadata = fs::read(&metadata).unwrap();
    let temp = store
        .home()
        .join(format!("..claude.json.aifuel-{}.tmp", std::process::id()));
    fs::create_dir(&temp).unwrap();
    assert!(switch(&store, Provider::Claude, &bob.id).is_err());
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
    let result = super::ops::ensure_active_saved(&store, Some(Provider::Claude));
    assert!(result.saved.is_empty());
    assert!(!result.warnings.is_empty());
    assert_eq!(fs::read_to_string(path).unwrap(), "orphan-fake-token");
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
    let usage: Vec<&str> = super::cli::HELP.lines().take(2).collect();
    assert_eq!(usage[0], "Usage: aifuel account list [--json]");
    assert!(usage[1].contains("account current"));
    assert!(super::cli::HELP.contains("Examples:"));
    // No store or network access: help works with no HOME or config at all.
    assert_eq!(super::cli::run(&[]), Ok(0));
}

use super::auto::{Decision, decide};
use super::ops::{import_file, snapshot_default};
use super::quota::{AccountView, Candidate, pick_best};
use super::run::{Session, choose};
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
    assert_eq!(second.id, "dq-2");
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
    fs::create_dir_all(store.home().join(".codex/sessions")).unwrap();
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
fn codex_session_discovery_picks_the_newest_rollout_uuid() {
    let dir = scratch().home().join("codex");
    let day = dir.join("sessions/2026/01/02");
    fs::create_dir_all(&day).unwrap();
    let old = "11111111-1111-1111-1111-111111111111";
    let new = "22222222-2222-2222-2222-222222222222";
    fs::write(
        day.join(format!("rollout-2026-01-02T00-00-00-{old}.jsonl")),
        "",
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(20));
    fs::write(
        day.join(format!("rollout-2026-01-02T00-00-01-{new}.jsonl")),
        "",
    )
    .unwrap();
    let find = Provider::Codex.spec().find_session;
    assert_eq!(find(&dir, std::time::UNIX_EPOCH).as_deref(), Some(new));
    assert_eq!(
        find(&dir, std::time::SystemTime::now() + Duration::from_secs(60)),
        None
    );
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

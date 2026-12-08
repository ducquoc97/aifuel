use aifuel_core::{CollectionOutcome, ProviderKey, ProviderStatus, StatusCollector};
use aifuel_providers::{CollectionConfig, ProviderMonitoring};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static NEXT_TEST_HOME_ID: AtomicU64 = AtomicU64::new(0);

struct TestHome {
    path: PathBuf,
}

impl TestHome {
    fn new() -> Self {
        let suffix = NEXT_TEST_HOME_ID.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("aifuel-usage-test-{}-{suffix}", std::process::id()));
        fs::create_dir_all(&path).expect("test home should be creatable");
        Self { path }
    }
}

impl Drop for TestHome {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn start_fixed_server(body: &'static str) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("fixture server should bind");
    let address = listener
        .local_addr()
        .expect("fixture address should be available");
    let server = thread::spawn(move || {
        let stream = listener
            .incoming()
            .next()
            .expect("fixture request should arrive")
            .expect("fixture connection should open");
        response_with_body(stream, body);
    });
    (format!("http://{address}/"), server)
}

fn response_with_body(mut stream: TcpStream, body: &str) {
    let mut request = Vec::new();
    let mut buffer = [0; 1024];
    loop {
        let count = stream
            .read(&mut buffer)
            .expect("request should be readable");
        if count == 0 {
            break;
        }
        request.extend_from_slice(&buffer[..count]);
        if request.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
    }
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    )
    .expect("response should be writable");
}

// Antigravity's terms (section 6) forbid third-party software from using its
// OAuth tokens. A discovered Antigravity must stay visible as an error without
// aifuel reading or refreshing the token or calling Google's quota API.
#[tokio::test]
async fn antigravity_is_reported_without_using_its_oauth_token() {
    let home = TestHome::new();
    let token = home
        .path
        .join(".gemini/antigravity-cli/antigravity-oauth-token");
    fs::create_dir_all(token.parent().expect("token has a parent"))
        .expect("Antigravity directory should exist");
    let credentials = r#"{"access_token":"test-token","refresh_token":"refresh","expiry_date":1}"#;
    fs::write(&token, credentials).expect("Antigravity credentials should exist");

    let monitoring = ProviderMonitoring::new(&home.path, CollectionConfig::default())
        .expect("provider monitoring should initialize");
    let report = monitoring.collect_status().await;

    assert_eq!(report.providers.len(), 1);
    let antigravity = &report.providers[0];
    assert_eq!(antigravity.key, ProviderKey::Antigravity);
    assert_eq!(antigravity.status, ProviderStatus::Error);
    assert!(antigravity.windows.is_empty());
    assert!(
        antigravity
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("Antigravity's terms"))
    );
    assert_eq!(report.collection.outcome, Some(CollectionOutcome::Failed));
    assert_eq!(
        fs::read_to_string(&token).expect("credentials should remain readable"),
        credentials
    );
}

#[tokio::test]
async fn claude_collection_normalizes_usage_windows() {
    let home = TestHome::new();
    fs::create_dir_all(home.path.join(".claude")).expect("Claude directory should exist");
    fs::write(
        home.path.join(".claude/.credentials.json"),
        r#"{"accessToken":"test-token"}"#,
    )
    .expect("Claude credentials should exist");
    let (endpoint, server) = start_fixed_server(
        r#"{"five_hour":{"used_percentage":25,"resets_at":1893456000},"seven_day":{"remaining_percentage":90,"resets_at":1893456000}}"#,
    );
    let config = CollectionConfig {
        claude_usage_url: endpoint,
        ..CollectionConfig::default()
    };
    let monitoring =
        ProviderMonitoring::new(&home.path, config).expect("provider monitoring should initialize");
    let report = monitoring.collect_status().await;
    server.join().expect("fixture server should finish");

    assert_eq!(report.providers[0].key, ProviderKey::Claude);
    assert_eq!(report.providers[0].windows[0].remaining_percent, Some(75.0));
}

const USAGE_BODY: &str = r#"{"five_hour":{"utilization":25,"resets_at":1893456000}}"#;

/// Answers each request with the next scripted `(status line, extra header,
/// body)`, repeating the last one, and counts the requests it receives.
fn start_scripted_server(
    script: Vec<(&'static str, &'static str, &'static str)>,
) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("fixture server should bind");
    let address = listener.local_addr().expect("fixture address");
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&hits);
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let index = counter.fetch_add(1, Ordering::SeqCst).min(script.len() - 1);
            let (status, header, body) = script[index];
            let mut stream = stream;
            let mut buffer = [0; 2048];
            let _ = stream.read(&mut buffer);
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{header}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (format!("http://{address}/"), hits)
}

fn claude_home(config: Option<String>) -> TestHome {
    let home = TestHome::new();
    fs::create_dir_all(home.path.join(".claude")).expect("Claude directory should exist");
    fs::write(
        home.path.join(".claude/.credentials.json"),
        r#"{"accessToken":"test-token"}"#,
    )
    .expect("Claude credentials should exist");
    if let Some(config) = config {
        fs::write(home.path.join(".claude.json"), config).expect("Claude config should exist");
    }
    home
}

fn claude_monitoring(
    home: &TestHome,
    endpoint: String,
    min_interval: Duration,
) -> ProviderMonitoring {
    let config = CollectionConfig {
        claude_usage_url: endpoint,
        claude_usage_min_interval: min_interval,
        ..CollectionConfig::default()
    };
    ProviderMonitoring::new(&home.path, config).expect("provider monitoring should initialize")
}

fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_secs_f64()
}

// Status collection, the accounts view and supervisors all probe the same
// credential at once; they must share one upstream call or Anthropic 429s.
#[tokio::test]
async fn claude_concurrent_collections_share_one_upstream_call() {
    let home = claude_home(None);
    let (endpoint, hits) = start_scripted_server(vec![("200 OK", "", USAGE_BODY)]);
    let monitoring = claude_monitoring(&home, endpoint, Duration::from_secs(60));
    let credentials = home.path.join(".claude/.credentials.json");

    let results =
        futures_util::future::join_all((0..5).map(|_| monitoring.collect_claude_at(&credentials)))
            .await;

    assert!(
        results
            .iter()
            .all(|usage| usage.status == ProviderStatus::Ok)
    );
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

// A 429 after a good call must keep showing the last quota, not an error.
#[tokio::test]
async fn claude_rate_limit_keeps_the_last_good_snapshot() {
    let home = claude_home(None);
    let (endpoint, hits) = start_scripted_server(vec![
        ("200 OK", "", USAGE_BODY),
        ("429 Too Many Requests", "Retry-After: 120\r\n", "{}"),
    ]);
    let monitoring = claude_monitoring(&home, endpoint, Duration::ZERO);
    let credentials = home.path.join(".claude/.credentials.json");

    let fresh = monitoring.collect_claude_at(&credentials).await;
    let limited = monitoring.collect_claude_at(&credentials).await;
    let backed_off = monitoring.collect_claude_at(&credentials).await;

    assert_eq!(limited.status, ProviderStatus::Ok);
    assert_eq!(limited.windows, fresh.windows);
    assert!(
        limited
            .detail
            .as_deref()
            .is_some_and(|d| d.contains("rate limited"))
    );
    assert_eq!(backed_off.windows, fresh.windows);
    // Retry-After is honored: the third call never reached upstream.
    assert_eq!(hits.load(Ordering::SeqCst), 2);
}

fn cached_config(cached_account: &str, resets: [f64; 2]) -> String {
    format!(
        r#"{{"oauthAccount":{{"accountUuid":"acct-1"}},"cachedUsageUtilization":{{"accountUuid":"{cached_account}","fetchedAtMs":{},"utilization":{{"five_hour":{{"utilization":40,"resets_at":{}}},"seven_day":{{"utilization":90,"resets_at":{}}}}}}}}}"#,
        (unix_now() - 300.0) * 1000.0,
        resets[0],
        resets[1],
    )
}

// Out of quota, Anthropic answers the usage call with a bare 429. Claude Code
// caches the same payload in `.claude.json`; show it instead of an error.
#[tokio::test]
async fn claude_rate_limit_falls_back_to_claude_codes_cached_usage() {
    let now = unix_now();
    let home = claude_home(Some(cached_config("acct-1", [now + 3600.0, now - 60.0])));
    let (endpoint, hits) =
        start_scripted_server(vec![("429 Too Many Requests", "Retry-After: 0\r\n", "{}")]);
    let monitoring = claude_monitoring(&home, endpoint, Duration::from_secs(60));
    let credentials = home.path.join(".claude/.credentials.json");

    let usage = monitoring.collect_claude_at(&credentials).await;
    monitoring.collect_claude_at(&credentials).await;

    assert_eq!(usage.status, ProviderStatus::Ok);
    assert_eq!(usage.source.as_deref(), Some("cache"));
    assert!(
        usage
            .detail
            .as_deref()
            .is_some_and(|d| d.starts_with("Cached 5m ago"))
    );
    // The weekly window reset since the snapshot, so only the session remains.
    assert_eq!(usage.windows.len(), 1);
    assert_eq!(usage.windows[0].remaining_percent, Some(60.0));
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

// An expired token cannot be renewed safely from here, so the freshest honest
// number is what Claude Code last cached. It shows with its age, and aifuel
// makes no call to Anthropic.
#[tokio::test]
async fn claude_expired_session_shows_cached_usage_with_its_age() {
    let now = unix_now();
    let home = claude_home(Some(cached_config("acct-1", [now + 3600.0, now + 3600.0])));
    fs::write(
        home.path.join(".claude/.credentials.json"),
        r#"{"claudeAiOauth":{"accessToken":"test-token","expiresAt":1600000000000}}"#,
    )
    .expect("expired credentials should exist");
    let (endpoint, hits) = start_scripted_server(vec![]);
    let monitoring = claude_monitoring(&home, endpoint, Duration::from_secs(60));

    let usage = monitoring
        .collect_claude_at(&home.path.join(".claude/.credentials.json"))
        .await;

    assert_eq!(usage.status, ProviderStatus::Ok);
    assert!(
        usage
            .detail
            .as_deref()
            .is_some_and(|d| d.starts_with("Cached 5m ago") && d.contains("session expired"))
    );
    assert_eq!(usage.windows.len(), 2);
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn claude_expired_session_without_cache_asks_for_login() {
    let home = claude_home(None);
    fs::write(
        home.path.join(".claude/.credentials.json"),
        r#"{"claudeAiOauth":{"accessToken":"test-token","expiresAt":1600000000000}}"#,
    )
    .expect("expired credentials should exist");
    let (endpoint, _) = start_scripted_server(vec![]);
    let monitoring = claude_monitoring(&home, endpoint, Duration::from_secs(60));

    let usage = monitoring
        .collect_claude_at(&home.path.join(".claude/.credentials.json"))
        .await;

    assert_eq!(usage.status, ProviderStatus::Error);
    assert!(usage.detail.as_deref().is_some_and(|d| d.contains("run `claude`")));
}

#[tokio::test]
async fn claude_rate_limit_ignores_another_accounts_cached_usage() {
    let now = unix_now();
    let home = claude_home(Some(cached_config("acct-2", [now + 3600.0, now + 3600.0])));
    let (endpoint, _) =
        start_scripted_server(vec![("429 Too Many Requests", "Retry-After: 0\r\n", "{}")]);
    let monitoring = claude_monitoring(&home, endpoint, Duration::from_secs(60));

    let usage = monitoring
        .collect_claude_at(&home.path.join(".claude/.credentials.json"))
        .await;

    assert_eq!(usage.status, ProviderStatus::Error);
    assert!(
        usage
            .detail
            .as_deref()
            .is_some_and(|d| d.contains("HTTP 429"))
    );
}

// A loose Claude credential snapshot (for example `.credentials_mxm.json`)
// carries no accountUuid; importing it must name the account from the OAuth
// profile, or two snapshots could not be told apart.
#[tokio::test]
async fn claude_oauth_account_names_a_loose_credential_snapshot() {
    let home = TestHome::new();
    let snapshot = home.path.join("credentials_other.json");
    fs::write(
        &snapshot,
        r#"{"claudeAiOauth":{"accessToken":"test-token"}}"#,
    )
    .expect("snapshot should be writable");
    let (endpoint, server) = start_fixed_server(
        r#"{"account":{"uuid":"acct-1","email":"a@example.com","display_name":"A"},"organization":{"uuid":"org-1","name":"Org"}}"#,
    );
    let config = CollectionConfig {
        claude_profile_url: endpoint,
        ..CollectionConfig::default()
    };
    let monitoring =
        ProviderMonitoring::new(&home.path, config).expect("provider monitoring should initialize");
    let account = monitoring
        .claude_oauth_account(&snapshot)
        .await
        .expect("profile should name the account");
    server.join().expect("fixture server should finish");

    assert_eq!(account["accountUuid"], "acct-1");
    assert_eq!(account["emailAddress"], "a@example.com");
    assert_eq!(account["organizationUuid"], "org-1");
}

#[tokio::test]
async fn codex_collection_normalizes_rate_limit_windows_and_account() {
    let home = TestHome::new();
    fs::create_dir_all(home.path.join(".codex")).expect("Codex directory should exist");
    fs::write(
        home.path.join(".codex/auth.json"),
        r#"{"access_token":"test-token","account_id":"account-1"}"#,
    )
    .expect("Codex credentials should exist");
    let (endpoint, server) = start_fixed_server(
        r#"{"plan_type":"pro","rate_limit":{"primary_window":{"used_percent":25,"limit_window_seconds":18000,"reset_at":1893456000}}}"#,
    );
    let config = CollectionConfig {
        codex_usage_url: endpoint,
        ..CollectionConfig::default()
    };
    let monitoring =
        ProviderMonitoring::new(&home.path, config).expect("provider monitoring should initialize");
    let report = monitoring.collect_status().await;
    server.join().expect("fixture server should finish");

    assert_eq!(report.providers[0].key, ProviderKey::Codex);
    assert_eq!(report.providers[0].account_id.as_deref(), Some("account-1"));
    assert_eq!(report.providers[0].windows[0].remaining_percent, Some(75.0));
}

#[tokio::test]
async fn devin_collection_reads_toml_credentials_and_quota_windows() {
    let home = TestHome::new();
    let (endpoint, server) = start_fixed_server(
        r#"{"userStatus":{"pro":true,"name":"Test User","teamId":"devin-team$account-1","teamsTier":"TEAMS_TIER_DEVIN_PRO","planStatus":{"planInfo":{"planName":"Pro","devinInfo":{"orgId":"org-1","apiUrl":"https://api.devin.ai","accountDisplayName":"Test Org"}},"planStart":"2026-09-25T08:05:10Z","planEnd":"2026-10-25T08:05:10Z","availablePromptCredits":-1,"dailyQuotaRemainingPercent":60,"weeklyQuotaRemainingPercent":40,"overageBalanceMicros":"10000000","dailyQuotaResetAtUnix":"1790409600","weeklyQuotaResetAtUnix":"1790496000"}}}"#,
    );
    fs::create_dir_all(home.path.join(".local/share/devin")).expect("Devin directory should exist");
    let credentials =
        format!("windsurf_api_key = \"test-devin-key\"\napi_server_url = \"{endpoint}\"\n");
    fs::write(
        home.path.join(".local/share/devin/credentials.toml"),
        &credentials,
    )
    .expect("Devin credentials should exist");
    let config = CollectionConfig {
        devin_api_server_url: "http://127.0.0.1:1/".to_owned(),
        ..CollectionConfig::default()
    };
    let monitoring =
        ProviderMonitoring::new(&home.path, config).expect("provider monitoring should initialize");
    let report = monitoring.collect_status().await;
    server.join().expect("fixture server should finish");

    assert_eq!(report.providers.len(), 1);
    assert_eq!(report.providers[0].key, ProviderKey::Devin);
    assert_eq!(report.providers[0].status, ProviderStatus::Ok);
    let windows = &report.providers[0].windows;
    let daily = windows
        .iter()
        .find(|window| window.label == "Daily quota")
        .expect("daily quota window should exist");
    assert_eq!(daily.period, "daily");
    assert_eq!(daily.remaining_percent, Some(60.0));
    assert_eq!(daily.resets_at, Some(1790409600.0));
    let weekly = windows
        .iter()
        .find(|window| window.label == "Weekly quota")
        .expect("weekly quota window should exist");
    assert_eq!(weekly.period, "weekly");
    assert_eq!(weekly.remaining_percent, Some(40.0));
    assert_eq!(weekly.resets_at, Some(1790496000.0));
    let overage = windows
        .iter()
        .find(|window| window.label == "Overage credits")
        .expect("overage credits window should exist");
    assert_eq!(overage.limit, Some(10.0));
    assert_eq!(overage.remaining_percent, None);
    assert_eq!(report.providers[0].plan.as_deref(), Some("Pro"));
    assert_eq!(report.providers[0].account_id.as_deref(), Some("org-1"));
    assert_eq!(
        fs::read_to_string(home.path.join(".local/share/devin/credentials.toml"))
            .expect("credentials should remain readable"),
        credentials
    );
}

#[tokio::test]
async fn devin_collection_falls_back_to_configured_api_server_url() {
    let home = TestHome::new();
    let (endpoint, server) = start_fixed_server(
        r#"{"userStatus":{"planStatus":{"planInfo":{"planName":"Pro"},"dailyQuotaRemainingPercent":88,"dailyQuotaResetAtUnix":"1790409600"}}}"#,
    );
    fs::create_dir_all(home.path.join(".local/share/devin")).expect("Devin directory should exist");
    // No api_server_url in credentials: the configured default must be used.
    fs::write(
        home.path.join(".local/share/devin/credentials.toml"),
        "windsurf_api_key = \"test-devin-key\"\n",
    )
    .expect("Devin credentials should exist");
    let config = CollectionConfig {
        devin_api_server_url: endpoint,
        ..CollectionConfig::default()
    };
    let monitoring =
        ProviderMonitoring::new(&home.path, config).expect("provider monitoring should initialize");
    let report = monitoring.collect_status().await;
    server.join().expect("fixture server should finish");

    assert_eq!(report.providers.len(), 1);
    assert_eq!(report.providers[0].key, ProviderKey::Devin);
    assert_eq!(report.providers[0].status, ProviderStatus::Ok);
    assert_eq!(report.providers[0].windows[0].remaining_percent, Some(88.0));
}

#[tokio::test]
async fn copilot_collection_accepts_comment_lines_and_quota_snapshots() {
    let home = TestHome::new();
    fs::create_dir_all(home.path.join(".copilot")).expect("Copilot directory should exist");
    fs::write(
        home.path.join(".copilot/config.json"),
        "// provider config\n{\"copilotTokens\":{\"oauth:user-1\":\"test-token\"}}",
    )
    .expect("Copilot credentials should exist");
    let (endpoint, server) = start_fixed_server(
        r#"{"copilot_plan":"pro","quota_snapshots":{"premium_interactions":{"entitlement":100,"remaining":40}}}"#,
    );
    let config = CollectionConfig {
        copilot_user_url: endpoint.clone(),
        copilot_token_url: endpoint,
        ..CollectionConfig::default()
    };
    let monitoring =
        ProviderMonitoring::new(&home.path, config).expect("provider monitoring should initialize");
    let report = monitoring.collect_status().await;
    server.join().expect("fixture server should finish");

    assert_eq!(report.providers[0].key, ProviderKey::Copilot);
    assert_eq!(report.providers[0].windows[0].remaining_percent, Some(40.0));
    assert_eq!(report.providers[0].account_id.as_deref(), Some("user-1"));
}

#[tokio::test]
async fn copilot_collection_reads_the_signed_in_user_not_the_first_token() {
    let home = TestHome::new();
    fs::create_dir_all(home.path.join(".copilot")).expect("Copilot directory should exist");
    fs::write(
        home.path.join(".copilot/config.json"),
        r#"{"copilotTokens":{"https://github.com:alice":"a","https://github.com:bob":"b"},"lastLoggedInUser":{"host":"https://github.com","login":"bob"}}"#,
    )
    .expect("Copilot credentials should exist");
    let (endpoint, server) = start_fixed_server(
        r#"{"quota_snapshots":{"premium_interactions":{"entitlement":100,"remaining":40}}}"#,
    );
    let config = CollectionConfig {
        copilot_user_url: endpoint.clone(),
        copilot_token_url: endpoint,
        ..CollectionConfig::default()
    };
    let monitoring =
        ProviderMonitoring::new(&home.path, config).expect("provider monitoring should initialize");
    let report = monitoring.collect_status().await;
    server.join().expect("fixture server should finish");

    assert_eq!(report.providers[0].account_id.as_deref(), Some("bob"));
}

#[tokio::test]
async fn copilot_collection_sends_the_only_usable_token() {
    let home = TestHome::new();
    fs::create_dir_all(home.path.join(".copilot")).unwrap();
    fs::write(home.path.join(".copilot/config.json"), r#"{"copilotTokens":{"https://github.com:aaa":" ","https://github.com:alice":"fake-alice-token"}}"#).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        let mut buffer = [0; 1024];
        while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
            let n = stream.read(&mut buffer).unwrap();
            if n == 0 {
                break;
            }
            request.extend_from_slice(&buffer[..n]);
        }
        let body =
            r#"{"quota_snapshots":{"premium_interactions":{"entitlement":100,"remaining":40}}}"#;
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
        String::from_utf8(request).unwrap()
    });
    let config = CollectionConfig {
        copilot_user_url: endpoint.clone(),
        copilot_token_url: endpoint,
        ..CollectionConfig::default()
    };
    let monitoring = ProviderMonitoring::new(&home.path, config).unwrap();
    let report = monitoring.collect_status().await;
    let request = server.join().unwrap().to_ascii_lowercase();
    assert!(request.contains("authorization: token fake-alice-token\r\n"));
    assert_eq!(report.providers[0].account_id.as_deref(), Some("alice"));
    assert_eq!(report.providers[0].status, ProviderStatus::Ok);
}

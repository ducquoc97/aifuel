//! Per-account quota: reuses the provider collectors against each account's
//! own credential file, plus the pure best-account choice.

use super::last_usage;
use super::spec::{Layout, Provider};
use super::store::{Account, Store};
use aifuel_core::{ProviderKey, ProviderStatus, ProviderUsage, QuotaWindow};
use aifuel_providers::{CollectionConfig, ProviderMonitoring};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CACHE_TTL: Duration = Duration::from_secs(60);
pub(super) const QUOTA_BUSY: &str = "an account operation is in progress; retry shortly";

type CacheKey = (Provider, String, String, [u8; 32]);
type UsageCache = HashMap<CacheKey, (Instant, ProviderUsage)>;

static CACHE: Mutex<Option<UsageCache>> = Mutex::new(None);
static CACHE_GENERATION: AtomicU64 = AtomicU64::new(0);

/// What `account list` and `/api/accounts` show. Never carries credentials.
#[derive(Debug, Clone, Serialize)]
pub struct AccountView {
    pub provider: Provider,
    pub id: String,
    #[serde(skip)]
    pub(super) identity: String,
    pub label: String,
    pub active: bool,
    pub plan: Option<String>,
    pub ok: bool,
    /// The numbers are the last live reading, not current ones.
    pub stale: bool,
    pub detail: Option<String>,
    pub windows: Vec<QuotaWindow>,
}

impl AccountView {
    /// `(headroom, resets_at)` of the tightest usable window, when ok.
    pub fn headroom(&self) -> Option<(f64, Option<f64>)> {
        if !self.ok || self.stale {
            return None;
        }
        tightest(&self.windows)
    }
}

/// Collect every registered account's quota concurrently, active first.
/// `cached` allows results up to a minute old (the dashboard polls).
pub async fn collect_views(
    store: &Store,
    only: Option<Provider>,
    cached: bool,
) -> Result<Vec<AccountView>, String> {
    let monitoring = Arc::new(monitoring(store)?);
    let (inputs, generation) = capture_inputs(store, only)?;

    let mut tasks = tokio::task::JoinSet::new();
    for (account, is_active, layout, claude) in inputs {
        let monitoring = Arc::clone(&monitoring);
        let config_dir = store.config_dir.clone();
        tasks.spawn(async move {
            let key = cache_key(&account, &claude);
            let usage = match cached_usage(&key, cached) {
                Some(usage) => usage,
                None => {
                    let usage = match claude {
                        Some((Ok(credentials), identity)) => {
                            monitoring
                                .collect_claude_snapshot(&credentials, identity.as_ref())
                                .await
                        }
                        Some((Err(error), _)) => ProviderUsage::error(ProviderKey::Claude, error),
                        None => {
                            collect_usage(&monitoring, account.provider, &layout.credentials).await
                        }
                    };
                    store_usage(key, &usage, generation);
                    usage
                }
            };
            let mut usage = usage;
            localize_hint(&mut usage, &account.id, is_active);
            let now = chrono::Utc::now().timestamp();
            let (usage, stale) = if usage.status == ProviderStatus::Ok {
                // Cached readings are not live; only live ones are remembered.
                if usage.detail.is_none() {
                    last_usage::save(&config_dir, &account.identity, &usage, now);
                }
                let stale = is_stale(usage.detail.as_deref());
                (usage, stale)
            } else {
                match last_usage::stand_in(&config_dir, &account.identity, &usage, now) {
                    Some(saved) => (saved, true),
                    None => (usage, false),
                }
            };
            view(&account, is_active, usage, stale)
        });
    }
    let mut views = Vec::new();
    while let Some(joined) = tasks.join_next().await {
        views.push(joined.map_err(|error| format!("quota task failed: {error}"))?);
    }
    views.sort_by(|a, b| (a.provider, !a.active, &a.label).cmp(&(b.provider, !b.active, &b.label)));
    Ok(views)
}

type ClaudeSnapshot = Option<(Result<serde_json::Value, String>, Option<serde_json::Value>)>;
type QuotaInput = (Account, bool, Layout, ClaudeSnapshot);

fn cache_key(account: &Account, claude: &ClaudeSnapshot) -> CacheKey {
    let mut hash = Sha256::new();
    if let Some((credentials, identity)) = claude {
        if let Ok(credentials) = credentials {
            hash.update(credentials.to_string());
        }
        if let Some(identity) = identity {
            if let Some(cache) = identity.get("cachedUsageUtilization") {
                hash.update(cache.to_string());
            }
        }
    }
    (
        account.provider,
        account.id.clone(),
        account.identity.clone(),
        hash.finalize().into(),
    )
}

fn matching_identity(path: &Path, expected: &str) -> Option<serde_json::Value> {
    super::fsutil::read_json(path).ok().filter(|value| {
        value
            .get("oauthAccount")
            .and_then(|account| account.get("accountUuid"))
            .and_then(serde_json::Value::as_str)
            == Some(expected)
    })
}

fn capture_inputs(store: &Store, only: Option<Provider>) -> Result<(Vec<QuotaInput>, u64), String> {
    let Some(_lock) = store.lock_within(Duration::ZERO)? else {
        return Err(QUOTA_BUSY.to_owned());
    };
    let claude_recovery_error = if only.is_none_or(|provider| provider == Provider::Claude) {
        let default_layout = Provider::Claude.spec().default_layout(store.home());
        super::spec::recover_claude_write(&default_layout).err()
    } else {
        None
    };
    let accounts: Vec<Account> = store
        .load()?
        .accounts
        .into_iter()
        .filter(|account| only.is_none_or(|provider| account.provider == provider))
        .collect();
    let mut active = HashMap::new();
    for provider in super::spec::PROVIDERS {
        let current = if provider == Provider::Claude && claude_recovery_error.is_some() {
            None
        } else {
            store.active(provider)?.map(|account| account.id)
        };
        active.insert(provider, current);
    }

    let generation = CACHE_GENERATION.load(Ordering::SeqCst);
    let mut inputs = Vec::new();
    for account in accounts {
        let is_active = active[&account.provider].as_deref() == Some(account.id.as_str());
        // The active account's live tokens are the default login's, which the
        // harness keeps refreshed; every other account's are its profile's.
        let spec = account.provider.spec();
        let layout = if is_active {
            spec.default_layout(store.home())
        } else {
            spec.profile_layout(&store.profile_dir(account.provider, &account.id))
        };
        let claude = (account.provider == Provider::Claude).then(|| {
            let credentials = super::spec::recover_claude_write(&layout)
                .and_then(|()| spec.read_login(&layout))
                .and_then(|login| {
                    if login.identity != account.identity {
                        return Err(
                            "Claude credential identity changed while collecting quota".to_owned()
                        );
                    }
                    serde_json::from_slice(&login.credentials)
                        .map_err(|error| format!("invalid Claude credential: {error}"))
                });
            let identity = matching_identity(&layout.identity, &account.identity);
            (credentials, identity)
        });
        inputs.push((account, is_active, layout, claude));
    }
    Ok((inputs, generation))
}

/// One account's live usage from the credential file at `credentials`.
pub async fn collect_usage(
    monitoring: &ProviderMonitoring,
    provider: Provider,
    credentials: &Path,
) -> ProviderUsage {
    match provider {
        Provider::Claude => monitoring.collect_claude_at(credentials).await,
        Provider::Codex => monitoring.collect_codex_at(credentials).await,
        Provider::Copilot => monitoring.collect_copilot_at(credentials).await,
    }
}

pub fn monitoring(store: &Store) -> Result<ProviderMonitoring, String> {
    ProviderMonitoring::new(store.home(), CollectionConfig::from_environment())
}

fn view(account: &Account, active: bool, usage: ProviderUsage, stale: bool) -> AccountView {
    AccountView {
        provider: account.provider,
        id: account.id.clone(),
        identity: account.identity.clone(),
        label: account.label.clone(),
        active,
        plan: usage.plan,
        ok: usage.status == ProviderStatus::Ok,
        stale,
        detail: usage.detail,
        windows: usage.windows,
    }
}

fn cached_usage(key: &CacheKey, allowed: bool) -> Option<ProviderUsage> {
    if !allowed {
        return None;
    }
    let cache = CACHE.lock().ok()?;
    let (at, usage) = cache.as_ref()?.get(key)?;
    (at.elapsed() < CACHE_TTL).then(|| usage.clone())
}

/// Drop cached quota after the registry or default login changed.
pub fn invalidate() {
    if let Ok(mut cache) = CACHE.lock() {
        CACHE_GENERATION.fetch_add(1, Ordering::SeqCst);
        *cache = None;
    }
}

fn store_usage(key: CacheKey, usage: &ProviderUsage, generation: u64) {
    if let Ok(mut cache) = CACHE.lock() {
        if CACHE_GENERATION.load(Ordering::SeqCst) != generation {
            return;
        }
        let cache = cache.get_or_insert_with(HashMap::new);
        cache.retain(|existing, (at, _)| {
            at.elapsed() < CACHE_TTL && !(existing.0 == key.0 && existing.1 == key.1)
        });
        cache.insert(key, (Instant::now(), usage.clone()));
    }
}

/// The provider cannot know which account it read. A saved account that is
/// not the default is renewed with `account run`; the default with plain `claude`.
fn localize_hint(usage: &mut ProviderUsage, id: &str, active: bool) {
    const PLAIN: &str = "run `claude` once to renew";
    if active {
        return;
    }
    if let Some(detail) = usage.detail.as_mut()
        && detail.contains(PLAIN)
    {
        *detail = detail.replace(PLAIN, &format!("run `aifuel account run {id} -- claude` once to renew"));
    }
}

/// Only an expired token makes a reading stale. A rate-limited reading is
/// still the newest number Anthropic gave, so it keeps counting for `--best`.
fn is_stale(detail: Option<&str>) -> bool {
    detail.is_some_and(|detail| detail.contains("token expired"))
}

/// Remaining percent of the tightest window and when that window resets.
pub fn tightest(windows: &[QuotaWindow]) -> Option<(f64, Option<f64>)> {
    windows
        .iter()
        .filter_map(|window| {
            let remaining = window
                .remaining_percent
                .or_else(|| window.used_percent.map(|used| 100.0 - used))?;
            Some((remaining, window.resets_at))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub id: String,
    pub(super) identity: String,
    pub headroom: f64,
    pub resets_at: Option<f64>,
}

/// The account with the most remaining quota on its tightest window; a tie
/// goes to the one that resets soonest. None when there are no candidates.
pub fn pick_best(candidates: &[Candidate]) -> Option<&Candidate> {
    candidates.iter().max_by(|a, b| {
        a.headroom.total_cmp(&b.headroom).then_with(|| {
            // Sooner reset ranks higher, so compare reversed; no reset ranks last.
            b.resets_at
                .unwrap_or(f64::INFINITY)
                .total_cmp(&a.resets_at.unwrap_or(f64::INFINITY))
        })
    })
}

/// Usable candidates among `views`, optionally excluding the active account.
pub fn candidates(
    views: &[AccountView],
    provider: Provider,
    include_active: bool,
) -> Vec<Candidate> {
    views
        .iter()
        .filter(|view| view.provider == provider && (include_active || !view.active))
        .filter_map(|view| {
            let (headroom, resets_at) = view.headroom()?;
            Some(Candidate {
                id: view.id.clone(),
                identity: view.identity.clone(),
                headroom,
                resets_at,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    static TEST_CACHE_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn claude_snapshot_keeps_the_account_token_after_switch() {
        let root =
            std::env::temp_dir().join(format!("aifuel-quota-snapshot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        let store = Store::new(home.clone(), root.join("config"));
        let login = |id: &str, token: &str| {
            std::fs::write(
                home.join(".claude/.credentials.json"),
                json!({"claudeAiOauth": {"accessToken": token}}).to_string(),
            )
            .unwrap();
            std::fs::write(home.join(".claude.json"), json!({"oauthAccount": {"accountUuid": id, "emailAddress": format!("{id}@example.com")}}).to_string()).unwrap();
        };
        login("first", "token-first");
        super::super::ops::snapshot_default(&store, Provider::Claude, Some("first")).unwrap();
        login("second", "token-second");
        super::super::ops::snapshot_default(&store, Provider::Claude, Some("second")).unwrap();
        let (inputs, _) = capture_inputs(&store, Some(Provider::Claude)).unwrap();
        let (_, active, _, snapshot) = inputs
            .into_iter()
            .find(|(account, _, _, _)| account.id == "second")
            .unwrap();
        assert!(active);
        super::super::switch::switch_checked(&store, Provider::Claude, "first", None)
            .unwrap();
        assert!(matching_identity(&home.join(".claude.json"), "second").is_none());

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/usage", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 8192];
            let count = stream.read(&mut buf).unwrap();
            let request = String::from_utf8_lossy(&buf[..count]).to_lowercase();
            assert!(
                request.contains("authorization: bearer token-second"),
                "{request}"
            );
            let body = r#"{"five_hour":{"utilization":10}}"#;
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
        });
        let mut config = CollectionConfig::default();
        config.claude_usage_url = url;
        config.claude_usage_min_interval = Duration::ZERO;
        let monitoring = ProviderMonitoring::new(&home, config).unwrap();
        let (credentials, identity) = snapshot.unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let usage = runtime
            .block_on(monitoring.collect_claude_snapshot(&credentials.unwrap(), identity.as_ref()));
        assert_eq!(usage.status, ProviderStatus::Ok);
        server.join().unwrap();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn invalidation_discards_inflight_quota() {
        let _guard = TEST_CACHE_LOCK.lock().unwrap();
        let key = (
            Provider::Claude,
            format!("inflight-test-{}", std::process::id()),
            "test".into(),
            [0; 32],
        );
        let generation = CACHE_GENERATION.load(Ordering::SeqCst);
        invalidate();
        store_usage(
            key.clone(),
            &ProviderUsage::error(ProviderKey::Claude, "old"),
            generation,
        );
        assert!(cached_usage(&key, true).is_none());
    }

    #[test]
    fn cache_distinguishes_reused_ids_and_changed_credentials() {
        let account = Account {
            provider: Provider::Claude,
            id: "same".into(),
            label: "label".into(),
            identity: "first".into(),
        };
        let first = Some((Ok(json!({"accessToken": "first-token"})), None));
        let second = Some((Ok(json!({"accessToken": "second-token"})), None));
        let first_key = cache_key(&account, &first);
        let second_key = cache_key(&account, &second);
        assert_ne!(first_key, second_key);
        let changed_account = Account {
            identity: "another".into(),
            ..account
        };
        assert_ne!(first_key, cache_key(&changed_account, &first));
    }

    #[test]
    fn quota_view_does_not_serialize_internal_identity() {
        let account = Account {
            provider: Provider::Claude,
            id: "visible".into(),
            label: "visible".into(),
            identity: "private-identity".into(),
        };
        let usage = ProviderUsage::error(ProviderKey::Claude, "offline");
        let encoded = serde_json::to_string(&view(&account, false, usage, false)).unwrap();
        assert!(!encoded.contains("private-identity"));
        assert!(!encoded.contains("identity"));
    }

    #[test]
    fn cache_ignores_unrelated_settings_and_evicts_superseded_entries() {
        let _guard = TEST_CACHE_LOCK.lock().unwrap();
        let account = Account {
            provider: Provider::Claude,
            id: format!("cache-test-{}", std::process::id()),
            label: "label".into(),
            identity: "first".into(),
        };
        let snapshot = |settings: i32, token: &str| {
            Some((
                Ok(json!({"accessToken": token})),
                Some(
                    json!({"settings": settings, "cachedUsageUtilization": {"accountUuid": "first"}}),
                ),
            ))
        };
        let first = cache_key(&account, &snapshot(1, "first"));
        assert_eq!(first, cache_key(&account, &snapshot(2, "first")));
        let second = cache_key(&account, &snapshot(2, "second"));
        let generation = CACHE_GENERATION.load(Ordering::SeqCst);
        store_usage(
            first.clone(),
            &ProviderUsage::error(ProviderKey::Claude, "first"),
            generation,
        );
        store_usage(
            second.clone(),
            &ProviderUsage::error(ProviderKey::Claude, "second"),
            generation,
        );
        assert!(cached_usage(&first, true).is_none());
        assert!(cached_usage(&second, true).is_some());
    }

    #[test]
    fn broken_claude_recovery_does_not_hide_other_providers() {
        let root =
            std::env::temp_dir().join(format!("aifuel-quota-recovery-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        let store = Store::new(home.clone(), root.join("config"));
        let lock = store.lock().unwrap();
        let mut index = store.load().unwrap();
        index.accounts.push(Account {
            provider: Provider::Claude,
            id: "claude".into(),
            label: "claude".into(),
            identity: "claude".into(),
        });
        index.accounts.push(Account {
            provider: Provider::Codex,
            id: "codex".into(),
            label: "codex".into(),
            identity: "codex".into(),
        });
        store.save(&index).unwrap();
        drop(lock);
        let profile = store.profile_dir(Provider::Claude, "claude");
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::write(
            profile.join(".credentials.json"),
            json!({"claudeAiOauth": {"accessToken": "fake"}}).to_string(),
        )
        .unwrap();
        std::fs::write(profile.join(".claude.json"), json!({"oauthAccount": {"accountUuid": "claude", "emailAddress": "claude@example.com"}}).to_string()).unwrap();
        std::fs::write(
            home.join(".claude/.credentials.json.aifuel-pending"),
            b"not a journal",
        )
        .unwrap();
        let (inputs, _) = capture_inputs(&store, None).unwrap();
        assert!(inputs
            .iter()
            .any(|(account, _, _, _)| account.provider == Provider::Codex));
        assert!(inputs.iter().any(
            |(account, _, _, claude)| account.provider == Provider::Claude
                && matches!(claude, Some((Ok(_), _)))
        ));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn rate_limit_does_not_use_another_accounts_local_quota() {
        let root =
            std::env::temp_dir().join(format!("aifuel-quota-fallback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let identity = root.join(".claude.json");
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        std::fs::write(&identity, json!({"oauthAccount": {"accountUuid": "other"}, "cachedUsageUtilization": {"accountUuid": "other", "fetchedAtMs": now_ms, "utilization": {"five_hour": {"utilization": 10}}}}).to_string()).unwrap();
        let snapshot = matching_identity(&identity, "expected");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut config = CollectionConfig::default();
        config.claude_usage_url = format!("http://{}/usage", listener.local_addr().unwrap());
        config.claude_usage_min_interval = Duration::ZERO;
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 8192];
            let _ = stream.read(&mut buf).unwrap();
            stream.write_all(b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        });
        let monitoring = ProviderMonitoring::new(&root, config).unwrap();
        let credentials = json!({"claudeAiOauth": {"accessToken": "fallback-test-token"}});
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let usage =
            runtime.block_on(monitoring.collect_claude_snapshot(&credentials, snapshot.as_ref()));
        assert_ne!(usage.status, ProviderStatus::Ok);
        server.join().unwrap();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn quota_read_does_not_wait_on_account_lock() {
        let root = std::env::temp_dir().join(format!("aifuel-quota-busy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("home")).unwrap();
        let store = Store::new(root.join("home"), root.join("config"));
        let lock = store.lock().unwrap();
        let error = match capture_inputs(&store, None) {
            Ok(_) => panic!("busy account store was read"),
            Err(error) => error,
        };
        assert!(error.contains("in progress"));
        drop(lock);
        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(test)]
mod stale_tests {
    use super::{is_stale, localize_hint};
    use aifuel_core::{ProviderKey, ProviderUsage};

    #[test]
    fn a_saved_account_gets_its_own_renew_command() {
        let error = || ProviderUsage::error(ProviderKey::Claude, "Claude token expired - run `claude` once to renew, no re-login needed");
        let mut other = error();
        localize_hint(&mut other, "mxm", false);
        assert!(other.detail.unwrap().contains("`aifuel account run mxm -- claude`"));
        let mut default = error();
        localize_hint(&mut default, "mavos", true);
        assert!(default.detail.unwrap().contains("run `claude` once"));
    }

    #[test]
    fn only_an_expired_session_is_stale() {
        assert!(is_stale(Some(
            "Cached 5m ago \u{b7} token expired, run `claude` once to renew"
        )));
        assert!(!is_stale(Some(
            "Cached 5m ago \u{b7} rate limited, retrying in 2m"
        )));
        assert!(!is_stale(None));
    }
}

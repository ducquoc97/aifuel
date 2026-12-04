//! Per-account quota: reuses the provider collectors against each account's
//! own credential file, plus the pure best-account choice.

use super::spec::Provider;
use super::store::{Account, Store};
use aifuel_core::{ProviderStatus, ProviderUsage, QuotaWindow, ResetCredits};
use aifuel_providers::{CollectionConfig, ProviderMonitoring};
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CACHE_TTL: Duration = Duration::from_secs(60);

type UsageCache = HashMap<(Provider, String), (Instant, ProviderUsage)>;

static CACHE: Mutex<Option<UsageCache>> = Mutex::new(None);

/// What `account list` and `/api/accounts` show. Never carries credentials.
#[derive(Debug, Clone, Serialize)]
pub struct AccountView {
    pub provider: Provider,
    pub id: String,
    pub label: String,
    pub active: bool,
    pub plan: Option<String>,
    pub ok: bool,
    pub detail: Option<String>,
    pub windows: Vec<QuotaWindow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reset_credits: Option<ResetCredits>,
    /// The provider is rate limiting this account's quota reads, so the
    /// windows are a served snapshot. Auto-rotation does not act on it.
    #[serde(skip)]
    pub backing_off: bool,
}

impl AccountView {
    /// `(headroom, resets_at)` of the tightest usable window, when ok.
    pub fn headroom(&self) -> Option<(f64, Option<f64>)> {
        if !self.ok {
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
    let max_age = if cached { CACHE_TTL } else { Duration::ZERO };
    collect(store, only, max_age, None).await
}

/// Like `collect_views`, but accepts quota no older than `max_age` and
/// lets Claude's usage endpoint be asked that often. Its 429 backoff still
/// applies and is reported as `backing_off`.
pub async fn collect_views_within(
    store: &Store,
    only: Option<Provider>,
    max_age: Duration,
) -> Result<Vec<AccountView>, String> {
    collect(store, only, max_age, Some(max_age)).await
}

async fn collect(
    store: &Store,
    only: Option<Provider>,
    max_age: Duration,
    claude_min_interval: Option<Duration>,
) -> Result<Vec<AccountView>, String> {
    let accounts: Vec<Account> = store
        .load()?
        .accounts
        .into_iter()
        .filter(|account| only.is_none_or(|provider| account.provider == provider))
        .collect();
    let monitoring = Arc::new(monitoring_with(store, claude_min_interval)?);
    let mut active = HashMap::new();
    for provider in super::spec::PROVIDERS {
        active.insert(provider, store.active(provider)?.map(|account| account.id));
    }

    let mut tasks = tokio::task::JoinSet::new();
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
        let monitoring = Arc::clone(&monitoring);
        tasks.spawn(async move {
            let key = (account.provider, account.id.clone());
            let fake = super::fake_quota::lookup(account.provider, &account.id);
            let usage = match (&fake, cached_usage(&key, max_age)) {
                (Some((usage, _)), _) => usage.clone(),
                (None, Some(usage)) => usage,
                (None, None) => {
                    let usage =
                        collect_usage(&monitoring, account.provider, &layout.credentials).await;
                    store_usage(key, &usage);
                    usage
                }
            };
            let mut view = view(&account, is_active, usage);
            view.backing_off = match fake {
                Some((_, backoff)) => backoff,
                None => {
                    account.provider == Provider::Claude
                        && monitoring.claude_backing_off_at(&layout.credentials)
                }
            };
            view
        });
    }
    let mut views = Vec::new();
    while let Some(joined) = tasks.join_next().await {
        views.push(joined.map_err(|error| format!("quota task failed: {error}"))?);
    }
    views.sort_by(|a, b| (a.provider, !a.active, &a.label).cmp(&(b.provider, !b.active, &b.label)));
    Ok(views)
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
    monitoring_with(store, None)
}

fn monitoring_with(
    store: &Store,
    claude_min_interval: Option<Duration>,
) -> Result<ProviderMonitoring, String> {
    let mut config = CollectionConfig::from_environment();
    if let Some(interval) = claude_min_interval {
        config.claude_usage_min_interval = interval;
    }
    ProviderMonitoring::new(store.home(), config)
}

pub(super) fn view(account: &Account, active: bool, usage: ProviderUsage) -> AccountView {
    AccountView {
        provider: account.provider,
        id: account.id.clone(),
        label: account.label.clone(),
        active,
        plan: usage.plan,
        ok: usage.status == ProviderStatus::Ok,
        detail: usage.detail,
        windows: usage.windows,
        reset_credits: usage.reset_credits,
        backing_off: false,
    }
}

fn cached_usage(key: &(Provider, String), max_age: Duration) -> Option<ProviderUsage> {
    if max_age.is_zero() {
        return None;
    }
    let cache = CACHE.lock().ok()?;
    let (at, usage) = cache.as_ref()?.get(key)?;
    (at.elapsed() < max_age).then(|| usage.clone())
}

/// Drop cached quota after the registry or default login changed.
pub fn invalidate() {
    if let Ok(mut cache) = CACHE.lock() {
        *cache = None;
    }
}

pub(super) fn store_usage(key: (Provider, String), usage: &ProviderUsage) {
    if let Ok(mut cache) = CACHE.lock() {
        cache
            .get_or_insert_with(HashMap::new)
            .insert(key, (Instant::now(), usage.clone()));
    }
}

/// Remaining percent of the tightest window and when that window resets.
/// Windows with no percent (unlimited or unknown) are ignored, never read
/// as 0. When several windows tie, the one that resets last binds.
pub fn tightest(windows: &[QuotaWindow]) -> Option<(f64, Option<f64>)> {
    windows
        .iter()
        .filter_map(|window| {
            let remaining = window
                .remaining_percent
                .or_else(|| window.used_percent.map(|used| 100.0 - used))?;
            Some((remaining, window.resets_at))
        })
        .min_by(|a, b| {
            a.0.total_cmp(&b.0).then_with(|| {
                b.1.unwrap_or(f64::NEG_INFINITY)
                    .total_cmp(&a.1.unwrap_or(f64::NEG_INFINITY))
            })
        })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub id: String,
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
                headroom,
                resets_at,
            })
        })
        .collect()
}

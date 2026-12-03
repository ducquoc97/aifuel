//! One account's quota, fetched live. The only side effect is the usage
//! read the dashboard already does; a per-account cooldown keeps repeated
//! clicks from hammering the provider.

use super::quota::{AccountView, collect_usage, collect_views, monitoring, store_usage, view};
use super::spec::Provider;
use super::store::{Account, Store};
use aifuel_core::QuotaWindow;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const COOLDOWN: Duration = Duration::from_secs(30);

type Claims = HashMap<(Provider, String), Instant>;

static CLAIMS: Mutex<Option<Claims>> = Mutex::new(None);

/// Claim the right to fetch live now, or report how long until allowed.
fn claim(claims: &mut Claims, key: (Provider, String), now: Instant) -> Result<(), Duration> {
    if let Some(last) = claims.get(&key) {
        let left = COOLDOWN.saturating_sub(now.saturating_duration_since(*last));
        if !left.is_zero() {
            return Err(left);
        }
    }
    claims.insert(key, now);
    Ok(())
}

/// The account's view plus whether it was refetched and the seconds left
/// before the next live fetch is allowed.
pub async fn refresh(
    store: &Store,
    provider: Provider,
    id: &str,
) -> Result<(AccountView, bool, u64), String> {
    let account = store
        .load()?
        .accounts
        .into_iter()
        .find(|account| account.provider == provider && account.id == id)
        .ok_or_else(|| format!("no such account: {id}"))?;
    let key = (provider, id.to_owned());
    let claimed = {
        let mut guard = CLAIMS
            .lock()
            .map_err(|_| "refresh state poisoned".to_owned())?;
        claim(
            guard.get_or_insert_with(HashMap::new),
            key.clone(),
            Instant::now(),
        )
    };
    if let Err(left) = claimed {
        let views = collect_views(store, Some(provider), true).await?;
        let cached = views
            .into_iter()
            .find(|v| v.id == id)
            .ok_or_else(|| format!("no such account: {id}"))?;
        return Ok((cached, false, left.as_secs().max(1)));
    }
    let (view, _) = fetch_live(store, &account).await?;
    Ok((view, true, COOLDOWN.as_secs()))
}

/// Live quota for `account`, plus the CODEX_HOME-style directory its
/// credentials sit in (the default login's for the active account).
async fn fetch_live(store: &Store, account: &Account) -> Result<(AccountView, PathBuf), String> {
    let is_active = store
        .active(account.provider)?
        .is_some_and(|active| active.id == account.id);
    let spec = account.provider.spec();
    let layout = if is_active {
        spec.default_layout(store.home())
    } else {
        spec.profile_layout(&store.profile_dir(account.provider, &account.id))
    };
    let usage = collect_usage(&monitoring(store)?, account.provider, &layout.credentials).await;
    store_usage((account.provider, account.id.clone()), &usage);
    let home = layout
        .credentials
        .parent()
        .map(PathBuf::from)
        .unwrap_or_default();
    Ok((view(account, is_active, usage), home))
}

/// Refresh every account at once. Each one keeps its own cooldown, so a
/// repeat click inside the window serves the cache. Returns the views and the
/// longest wait before the next live fetch is allowed.
pub async fn refresh_all(store: &Store) -> Result<(Vec<AccountView>, u64), String> {
    let mut tasks = tokio::task::JoinSet::new();
    for account in store.load()?.accounts {
        let store = Store::new(store.home().to_path_buf(), store.config_dir.clone());
        tasks.spawn(async move { refresh(&store, account.provider, &account.id).await });
    }
    let mut views = Vec::new();
    let mut wait = 0;
    while let Some(joined) = tasks.join_next().await {
        let (account, _, retry_after) =
            joined.map_err(|error| format!("refresh task failed: {error}"))??;
        wait = wait.max(retry_after);
        views.push(account);
    }
    views.sort_by(|a, b| (a.provider, !a.active, &a.label).cmp(&(b.provider, !b.active, &b.label)));
    Ok((views, wait))
}

/// OpenAI only honours a reset while a covered allowance is below 80% remaining.
const RESET_ELIGIBLE_BELOW_REMAINING: f64 = 80.0;

pub fn needs_reset(windows: &[QuotaWindow]) -> bool {
    windows.iter().any(|window| {
        window
            .remaining_percent
            .or(window.used_percent.map(|used| 100.0 - used))
            .is_some_and(|remaining| remaining < RESET_ELIGIBLE_BELOW_REMAINING)
    })
}

/// Spend one banked Codex usage-limit reset on `id`, through that account's
/// own CODEX_HOME. Re-reads live quota first and refuses when nothing is
/// below the threshold or no reset is banked, so a stale page cannot burn one.
pub async fn redeem_reset(
    store: &Store,
    id: &str,
    credit_id: Option<&str>,
    idempotency_key: &str,
) -> Result<(AccountView, String), String> {
    if idempotency_key.trim().is_empty() {
        return Err("idempotency_key is required".to_owned());
    }
    let account = store
        .load()?
        .accounts
        .into_iter()
        .find(|account| account.provider == Provider::Codex && account.id == id)
        .ok_or_else(|| format!("no such Codex account: {id}"))?;
    let (current, home) = fetch_live(store, &account).await?;
    if current
        .reset_credits
        .as_ref()
        .is_none_or(|c| c.available_count == 0)
    {
        return Err("No usage limit reset is available on this account".to_owned());
    }
    if !needs_reset(&current.windows) {
        return Err("Your usage does not need a reset right now".to_owned());
    }
    let outcome = aifuel_providers::redeem_reset_credit(&home, credit_id, idempotency_key).await?;
    let (updated, _) = fetch_live(store, &account).await?;
    Ok((updated, outcome))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_click_inside_cooldown_is_refused_per_account() {
        let t0 = Instant::now();
        let mut claims = Claims::new();
        let a = (Provider::Claude, "a".to_owned());
        assert!(claim(&mut claims, a.clone(), t0).is_ok());
        assert_eq!(
            claim(&mut claims, a.clone(), t0 + Duration::from_secs(10)),
            Err(Duration::from_secs(20))
        );
        assert!(claim(&mut claims, (Provider::Claude, "b".to_owned()), t0).is_ok());
        assert!(claim(&mut claims, a, t0 + COOLDOWN).is_ok());
    }

    #[test]
    fn reset_needs_a_window_below_eighty_percent_remaining() {
        let window = |used: f64| QuotaWindow::new("5h", "5h", Some(used), None, None);
        assert!(!needs_reset(&[window(0.0), window(20.0)]));
        assert!(needs_reset(&[window(0.0), window(20.5)]));
        assert!(!needs_reset(&[]));
    }
}

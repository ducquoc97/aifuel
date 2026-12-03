//! One account's quota, fetched live. The only side effect is the usage
//! read the dashboard already does; a per-account cooldown keeps repeated
//! clicks from hammering the provider.

use super::quota::{collect_usage, collect_views, monitoring, store_usage, view, AccountView};
use super::spec::Provider;
use super::store::Store;
use std::collections::HashMap;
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
    let is_active = store
        .active(provider)?
        .is_some_and(|active| active.id == id);
    let spec = provider.spec();
    let layout = if is_active {
        spec.default_layout(store.home())
    } else {
        spec.profile_layout(&store.profile_dir(provider, id))
    };
    let usage = collect_usage(&monitoring(store)?, provider, &layout.credentials).await;
    store_usage(key, &usage);
    Ok((view(&account, is_active, usage), true, COOLDOWN.as_secs()))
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
}

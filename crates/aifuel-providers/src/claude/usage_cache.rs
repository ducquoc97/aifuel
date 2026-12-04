//! Process-wide cache for Claude's OAuth usage endpoint, shared by every
//! caller (status collection, the accounts view, supervisors). Each credential
//! gets one upstream call per minimum interval, concurrent callers wait for
//! that call, and a 429 backs off for `Retry-After` while the last good
//! snapshot keeps being served, marked as stale.

use aifuel_core::{ProviderKey, ProviderStatus, ProviderUsage};
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

const DEFAULT_RETRY_AFTER: Duration = Duration::from_secs(300);
const MAX_RETRY_AFTER: Duration = Duration::from_secs(3600);
/// A callers' shorter `min_interval` never shortens a 429 backoff below this.
const MIN_BACKOFF: Duration = Duration::from_secs(60);

pub(super) enum Fetched {
    Usage(ProviderUsage),
    /// A 429 with its `Retry-After`, plus a snapshot Claude Code cached
    /// locally and how old it is.
    RateLimited(Option<Duration>, Option<(Duration, ProviderUsage)>),
}

#[derive(Default)]
struct Slot {
    checked: Option<(Instant, ProviderUsage)>,
    good: Option<(Instant, ProviderUsage)>,
    retry_at: Option<Instant>,
}

type Key = (String, String);

static SLOTS: LazyLock<Mutex<HashMap<Key, Arc<tokio::sync::Mutex<Slot>>>>> =
    LazyLock::new(Default::default);

pub(super) async fn collect<F, Fut>(
    url: &str,
    token: &str,
    min_interval: Duration,
    fetch: F,
) -> ProviderUsage
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Fetched>,
{
    let slot = {
        let mut slots = SLOTS.lock().expect("usage cache mutex");
        Arc::clone(slots.entry((url.to_owned(), token.to_owned())).or_default())
    };
    // Held across the upstream call so concurrent callers share its result.
    let mut slot = slot.lock().await;
    let now = Instant::now();
    if slot.retry_at.is_some_and(|until| now < until) {
        return slot.rate_limited(now);
    }
    if let Some((at, usage)) = &slot.checked
        && now.duration_since(*at) < min_interval
    {
        return usage.clone();
    }
    match fetch().await {
        Fetched::Usage(usage) => {
            let now = Instant::now();
            slot.retry_at = None;
            if usage.status == ProviderStatus::Ok {
                slot.good = Some((now, usage.clone()));
            }
            slot.checked = Some((now, usage.clone()));
            usage
        }
        Fetched::RateLimited(retry_after, local) => {
            let now = Instant::now();
            if let Some((age, usage)) = local
                && let Some(at) = now.checked_sub(age)
                && slot.good.as_ref().is_none_or(|(good_at, _)| at > *good_at)
            {
                slot.good = Some((at, usage));
            }
            let wait = retry_after
                .unwrap_or(DEFAULT_RETRY_AFTER)
                .clamp(min_interval.max(MIN_BACKOFF), MAX_RETRY_AFTER);
            slot.retry_at = Some(now + wait);
            slot.checked = None;
            slot.rate_limited(now)
        }
    }
}

/// How long the credential's 429 backoff still has to run, if it is in one.
pub(super) fn backoff_remaining(url: &str, token: &str) -> Option<Duration> {
    let slot = SLOTS
        .lock()
        .expect("usage cache mutex")
        .get(&(url.to_owned(), token.to_owned()))
        .cloned()?;
    let slot = slot.try_lock().ok()?;
    let left = slot.retry_at?.saturating_duration_since(Instant::now());
    (!left.is_zero()).then_some(left)
}

impl Slot {
    fn rate_limited(&self, now: Instant) -> ProviderUsage {
        let retry_in = self
            .retry_at
            .map_or(Duration::ZERO, |until| until.saturating_duration_since(now));
        match &self.good {
            Some((at, usage)) => {
                let mut stale = usage.clone();
                stale.detail = Some(format!(
                    "Cached {} ago · rate limited, retrying in {}",
                    short(now.duration_since(*at)),
                    short(retry_in)
                ));
                stale
            }
            None => ProviderUsage::error(
                ProviderKey::Claude,
                format!(
                    "HTTP 429 - rate limited by Anthropic, retrying in {}",
                    short(retry_in)
                ),
            ),
        }
    }
}

fn short(duration: Duration) -> String {
    let seconds = duration.as_secs();
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m", seconds / 60),
        _ => format!("{}h", seconds / 3600),
    }
}

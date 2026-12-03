//! One rotation step, shared by `aifuel account auto` and the dashboard.

use super::super::quota::{AccountView, collect_views_within, invalidate};
use super::super::spec::Provider;
use super::super::store::Store;
use super::super::switch::{SwitchReport, switch_locked};
use super::config::AutoRotate;
use super::event::Event;
use super::policy::{Decision, decide};
use std::time::Duration;

pub enum Outcome {
    /// The active account has enough left, or there is nothing to act on.
    Stayed,
    /// Active is low and no pool account is better, but some quota remains.
    NoBetterAccount,
    Switched(SwitchReport),
    /// The provider is rate limiting quota reads; the data is not live.
    BackingOff,
    /// Another runner already moved the default login.
    Raced,
    Exhausted,
}

/// Decide from `views`, then act under the store lock after confirming the
/// active account is still the one decided on, so two runners can never
/// both switch.
pub fn step(
    store: &Store,
    provider: Provider,
    config: &AutoRotate,
    views: &[AccountView],
) -> Result<Outcome, String> {
    let involved =
        |view: &&AccountView| view.provider == provider && (view.active || config.allows(&view.id));
    if views.iter().filter(involved).any(|view| view.backing_off) {
        return Ok(Outcome::BackingOff);
    }
    match decide(views, provider, config) {
        Decision::Stay => {
            if store
                .auto_events()
                .get(&provider)
                .is_some_and(|e| e.exhausted)
            {
                let _lock = store.lock()?;
                store.set_auto_event(provider, None)?;
            }
            Ok(Outcome::Stayed)
        }
        Decision::NoCandidate => Ok(Outcome::NoBetterAccount),
        Decision::Exhausted => {
            if !store
                .auto_events()
                .get(&provider)
                .is_some_and(|e| e.exhausted)
            {
                let _lock = store.lock()?;
                store.set_auto_event(provider, Some(Event::exhausted()))?;
            }
            Ok(Outcome::Exhausted)
        }
        Decision::Switch(id) => {
            let decided_on = views
                .iter()
                .find(|view| view.provider == provider && view.active)
                .map(|view| view.id.as_str());
            let _lock = store.lock()?;
            if store.active(provider)?.map(|account| account.id).as_deref() != decided_on {
                return Ok(Outcome::Raced);
            }
            store.ensure_rotation_allowed()?;
            let report = switch_locked(store, provider, &id)?;
            let from = report
                .previous
                .as_ref()
                .map(|account| account.label.clone());
            store.set_auto_event(
                provider,
                Some(Event::switched(from, report.target.label.clone())),
            )?;
            invalidate();
            Ok(Outcome::Switched(report))
        }
    }
}

/// Read quota no older than `max_age`, then `step`. `None` when the
/// provider has no accounts.
pub async fn check(
    store: &Store,
    provider: Provider,
    config: &AutoRotate,
    max_age: Duration,
) -> Result<Option<Outcome>, String> {
    let views = collect_views_within(store, Some(provider), max_age).await?;
    if views.is_empty() {
        return Ok(None);
    }
    step(store, provider, config, &views).map(Some)
}

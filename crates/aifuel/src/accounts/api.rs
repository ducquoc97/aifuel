//! The dashboard's view of accounts: JSON in, JSON out, never credentials.

use super::ops;
use super::quota::{candidates, collect_views, invalidate, pick_best};
use super::spec::Provider;
use super::store::Store;
use super::switch::switch as switch_default;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
pub struct SwitchBody {
    pub provider: Provider,
    pub id: Option<String>,
    #[serde(default)]
    pub best: bool,
}

#[derive(Deserialize)]
pub struct RemoveBody {
    pub provider: Provider,
    pub id: String,
}

#[derive(Deserialize)]
pub struct AddBody {
    pub provider: Provider,
}

/// Every registered account with its quota. `force` skips the 60s cache.
pub async fn list(force: bool) -> Result<Value, String> {
    let store = Store::from_environment()?;
    let accounts = collect_views(&store, None, !force).await?;
    Ok(json!({ "accounts": accounts }))
}

pub async fn switch(body: SwitchBody) -> Result<Value, String> {
    let store = Store::from_environment()?;
    let id = match (body.id, body.best) {
        (Some(id), false) => id,
        (None, true) => {
            let views = collect_views(&store, Some(body.provider), false).await?;
            pick_best(&candidates(&views, body.provider, false))
                .map(|best| best.id.clone())
                .ok_or("no other account has usable quota")?
        }
        _ => return Err("pass either an account id or best:true".to_owned()),
    };
    let report = switch_default(&store, body.provider, &id)?;
    invalidate();
    let spec = body.provider.spec();
    Ok(json!({
        "ok": true,
        "switched": !report.already_active,
        "label": report.target.label,
        "saved_previous": report.saved.as_ref().map(|account| account.id.clone()),
        "managed_followed": report.managed_followed,
        "managed_pending": report.managed_pending,
        "live_reload": spec.live_reload,
        "resume": format!("{} {}", body.provider.as_str(), (spec.resume_args)(None).join(" ")),
    }))
}

pub fn remove(body: RemoveBody) -> Result<Value, String> {
    let store = Store::from_environment()?;
    #[cfg(target_os = "linux")]
    let _gate = if body.provider == Provider::Codex {
        Some(super::codex_daemon::switch_lock(&store)?)
    } else {
        None
    };
    #[cfg(target_os = "linux")]
    if body.provider == Provider::Codex {
        super::codex_daemon::preflight_remove(&store, &body.id)?;
    }
    let _lock = store.lock()?;
    let account = store.remove(body.provider, &body.id)?;
    #[cfg(target_os = "linux")]
    if account.provider == Provider::Codex {
        super::codex_daemon::remove_login(&store, &account)?;
    }
    invalidate();
    Ok(json!({ "ok": true, "label": account.label }))
}

/// Register the provider's current default login.
pub fn add(body: AddBody) -> Result<Value, String> {
    let store = Store::from_environment()?;
    let (account, outcome) = ops::snapshot_default(&store, body.provider, None)?;
    invalidate();
    Ok(json!({ "ok": true, "label": account.label, "outcome": format!("{outcome:?}") }))
}

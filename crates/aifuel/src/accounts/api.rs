//! The dashboard's view of accounts: JSON in, JSON out, never credentials.

use super::auto::AutoRotate;
use super::quota::{candidates, collect_views, invalidate, pick_best};
use super::refresh::{redeem_reset, refresh as refresh_account, refresh_all};
use super::spec::Provider;
use super::store::Store;
use super::switch::switch as switch_default;
use super::{login, ops};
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
    let mut payload = auto_payload(&store)?;
    payload["accounts"] = json!(accounts);
    Ok(payload)
}

fn auto_payload(store: &Store) -> Result<Value, String> {
    Ok(json!({
        "auto": auto_state(store)?,
        "auto_interval_seconds": store.load()?.settings.auto_interval_seconds,
    }))
}

/// Each provider's rotation settings plus the last thing the rotator did.
fn auto_state(store: &Store) -> Result<Value, String> {
    let mut events = store.auto_events();
    let mut state = serde_json::Map::new();
    for provider in super::spec::PROVIDERS {
        let mut entry = json!(store.auto_rotate(provider)?);
        entry["last"] = json!(events.remove(&provider));
        state.insert(provider.as_str().to_owned(), entry);
    }
    Ok(Value::Object(state))
}

#[derive(Deserialize)]
pub struct AutoBody {
    #[serde(flatten)]
    pub config: AutoRotate,
    /// The shared check interval; omit to leave it unchanged.
    pub interval_seconds: Option<u64>,
}

pub fn set_auto(provider: &str, body: AutoBody) -> Result<Value, String> {
    let provider = Provider::parse(provider)?;
    let store = Store::from_environment()?;
    store.set_auto_rotate(provider, body.config, body.interval_seconds)?;
    auto_payload(&store)
}

/// Re-fetch one account's quota, bypassing the cache but not the cooldown.
/// `retry_after` is the seconds until the next live fetch is allowed.
pub async fn refresh(body: RemoveBody) -> Result<Value, String> {
    let store = Store::from_environment()?;
    let (account, refreshed, retry_after) =
        refresh_account(&store, body.provider, &body.id).await?;
    Ok(json!({ "account": account, "refreshed": refreshed, "retry_after": retry_after }))
}

/// Re-fetch every account's quota; each keeps its own cooldown.
pub async fn refresh_every() -> Result<Value, String> {
    let store = Store::from_environment()?;
    let (accounts, retry_after) = refresh_all(&store).await?;
    Ok(json!({ "accounts": accounts, "retry_after": retry_after }))
}

#[derive(Deserialize)]
pub struct ResetBody {
    pub id: String,
    pub credit_id: Option<String>,
    pub idempotency_key: String,
}

/// Spend one banked Codex usage-limit reset on the given account.
pub async fn use_reset(body: ResetBody) -> Result<Value, String> {
    let store = Store::from_environment()?;
    let (account, outcome) = redeem_reset(
        &store,
        &body.id,
        body.credit_id.as_deref(),
        &body.idempotency_key,
    )
    .await?;
    invalidate();
    Ok(json!({ "account": account, "outcome": outcome }))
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
        "live_reload": spec.live_reload,
        "resume": format!("{} {}", body.provider.as_str(), (spec.resume_args)(None).join(" ")),
    }))
}

pub fn remove(body: RemoveBody) -> Result<Value, String> {
    let store = Store::from_environment()?;
    let _lock = store.lock()?;
    let account = store.remove(body.provider, &body.id)?;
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

/// Start a browser sign-in for a new account; poll it with `login_status`.
pub fn login_start(body: AddBody) -> Result<Value, String> {
    let job = login::start(Store::from_environment()?, body.provider)?;
    Ok(json!({ "job": job }))
}

pub use login::{cancel as login_cancel, status as login_status};

#[derive(Deserialize)]
pub struct InputBody {
    pub text: String,
}

/// Pass a pasted code to the login command.
pub fn login_input(job: &str, body: InputBody) -> Result<Value, String> {
    login::input(job, &body.text)
}

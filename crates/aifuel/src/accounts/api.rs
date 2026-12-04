//! The dashboard's view of accounts: JSON in, JSON out, never credentials.

use super::ops;
use super::quota::{candidates, collect_views, invalidate, pick_best};
use super::spec::Provider;
use super::store::Store;
use super::switch::switch_checked;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, KeyInit, Mac};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::Sha256;
use std::sync::OnceLock;

static SELECTION_KEY: OnceLock<Result<[u8; 32], String>> = OnceLock::new();

fn selection_mac(provider: Provider, id: &str, identity: &str) -> Result<Hmac<Sha256>, String> {
    let key = SELECTION_KEY
        .get_or_init(|| {
            let mut key = [0u8; 32];
            getrandom::fill(&mut key)
                .map_err(|_| "cannot create account selection key".to_owned())?;
            Ok(key)
        })
        .as_ref()
        .map_err(Clone::clone)?;
    let mut mac =
        Hmac::<Sha256>::new_from_slice(key).map_err(|_| "invalid account selection key")?;
    for part in [provider.as_str(), id, identity] {
        mac.update(&(part.len() as u64).to_be_bytes());
        mac.update(part.as_bytes());
    }
    Ok(mac)
}

fn selection_for(provider: Provider, id: &str, identity: &str) -> Result<String, String> {
    Ok(URL_SAFE_NO_PAD.encode(
        selection_mac(provider, id, identity)?
            .finalize()
            .into_bytes(),
    ))
}

fn verify_selection(
    provider: Provider,
    id: &str,
    identity: &str,
    token: &str,
) -> Result<(), String> {
    let invalid = || "the selected account changed; refresh and select it again".to_owned();
    let bytes = URL_SAFE_NO_PAD.decode(token).map_err(|_| invalid())?;
    selection_mac(provider, id, identity)?
        .verify_slice(&bytes)
        .map_err(|_| invalid())
}

fn resolve_selection(
    store: &Store,
    provider: Provider,
    id: &str,
    selection: Option<&str>,
) -> Result<Option<String>, String> {
    if provider == Provider::Claude && selection.is_none() {
        return Err(
            "refresh the account list and select the account again before switching Claude"
                .to_owned(),
        );
    }
    match selection {
        Some(token) => {
            let account = store.find(provider, id)?;
            verify_selection(provider, &account.id, &account.identity, token)?;
            Ok(Some(account.identity))
        }
        None => Ok(None),
    }
}

#[derive(Deserialize)]
pub struct SwitchBody {
    pub provider: Provider,
    pub id: Option<String>,
    #[serde(default)]
    pub best: bool,
    #[serde(default)]
    pub offline_confirmed: bool,
    #[serde(default)]
    pub selection: Option<String>,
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
    let report = if ops::autosave_enabled() {
        ops::ensure_active_saved(&store, None)
    } else {
        ops::AutoSave::default()
    };
    if !report.saved.is_empty() {
        invalidate();
    }
    let accounts = collect_views(&store, None, !force).await?;
    let accounts: Vec<Value> = accounts
        .iter()
        .map(|account| {
            let token = selection_for(account.provider, &account.id, &account.identity)?;
            let mut value = serde_json::to_value(account).map_err(|error| error.to_string())?;
            value["selection"] = Value::String(token);
            Ok(value)
        })
        .collect::<Result<_, String>>()?;
    let saved: Vec<Value> = report
        .saved
        .iter()
        .map(|account| json!({ "provider": account.provider.as_str(), "id": account.id }))
        .collect();
    Ok(json!({ "accounts": accounts, "saved": saved, "warnings": report.warnings }))
}

pub async fn switch(body: SwitchBody) -> Result<Value, String> {
    super::switch::require_offline_confirmation(body.provider, body.offline_confirmed)?;
    let store = Store::from_environment()?;
    let (id, identity) = match (body.id, body.best) {
        (Some(id), false) => {
            let identity =
                resolve_selection(&store, body.provider, &id, body.selection.as_deref())?;
            (id, identity)
        }
        (None, true) => {
            let views = collect_views(&store, Some(body.provider), false).await?;
            pick_best(&candidates(&views, body.provider, false))
                .map(|best| (best.id.clone(), Some(best.identity.clone())))
                .ok_or("no other account has usable quota")?
        }
        _ => return Err("pass either an account id or best:true".to_owned()),
    };
    let report = switch_checked(
        &store,
        body.provider,
        &id,
        identity.as_deref(),
        body.offline_confirmed,
    )?;
    invalidate();
    let spec = body.provider.spec();
    Ok(json!({
        "ok": true,
        "switched": !report.already_active,
        "label": report.target.label,
        "saved_previous": report.saved.as_ref().map(|account| account.id.clone()),
        "managed_followed": report.managed_followed,
        "managed_pending": report.managed_pending,
        "live_reload": spec.live_reload && body.provider != Provider::Claude,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_is_opaque_and_invalidated_when_account_is_replaced() {
        let first =
            selection_for(Provider::Claude, "selection-test", "first@example.test").unwrap();
        assert!(!first.contains("first@example.test"));
        assert!(
            verify_selection(
                Provider::Claude,
                "selection-test",
                "first@example.test",
                &first
            )
            .is_ok()
        );
        let second =
            selection_for(Provider::Claude, "selection-test", "second@example.test").unwrap();
        assert_ne!(first, second);
        assert!(
            verify_selection(
                Provider::Claude,
                "selection-test",
                "second@example.test",
                &first
            )
            .is_err()
        );
        assert!(
            verify_selection(
                Provider::Codex,
                "selection-test",
                "second@example.test",
                &second
            )
            .is_err()
        );
        assert!(
            verify_selection(
                Provider::Claude,
                "selection-test",
                "first@example.test",
                "forged"
            )
            .is_err()
        );
    }

    #[test]
    fn stale_dashboard_selection_does_not_switch_to_replacement() {
        use std::fs;
        use std::sync::atomic::{AtomicU64, Ordering};

        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "aifuel-dashboard-selection-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let home = root.join("home");
        fs::create_dir_all(home.join(".claude")).unwrap();
        let store = Store::new(home.clone(), root.join("config"));
        let credentials = home.join(".claude/.credentials.json");
        let identity = home.join(".claude.json");
        let write_login = |uuid: &str, email: &str| {
            fs::write(
                &credentials,
                json!({"claudeAiOauth":{"accessToken":uuid}}).to_string(),
            )
            .unwrap();
            fs::write(
                &identity,
                json!({"oauthAccount":{"accountUuid":uuid,"emailAddress":email}}).to_string(),
            )
            .unwrap();
        };

        write_login("first-account", "same@example.test");
        let (first, _) = ops::snapshot_default(&store, Provider::Claude, None).unwrap();
        let selection = selection_for(Provider::Claude, &first.id, &first.identity).unwrap();
        assert_eq!(
            resolve_selection(&store, Provider::Claude, &first.id.to_uppercase(), Some(&selection))
                .unwrap(),
            Some(first.identity.clone())
        );
        {
            let _lock = store.lock().unwrap();
            store.remove(Provider::Claude, &first.id).unwrap();
        }
        write_login("replacement-account", "same@example.test");
        let (replacement, _) = ops::snapshot_default(&store, Provider::Claude, None).unwrap();
        assert_eq!(replacement.id, first.id);
        let before = fs::read(&credentials).unwrap();
        let error =
            resolve_selection(&store, Provider::Claude, &first.id, Some(&selection)).unwrap_err();
        assert!(error.contains("selected account changed"));
        assert!(resolve_selection(&store, Provider::Claude, &first.id, None).is_err());
        assert!(resolve_selection(&store, Provider::Claude, &first.id, Some("forged")).is_err());
        assert_eq!(
            resolve_selection(&store, Provider::Codex, &first.id, None).unwrap(),
            None
        );
        let fresh = selection_for(Provider::Claude, &first.id, &replacement.identity).unwrap();
        assert_eq!(
            resolve_selection(&store, Provider::Claude, &first.id, Some(&fresh)).unwrap(),
            Some(replacement.identity)
        );
        assert_eq!(fs::read(&credentials).unwrap(), before);
        fs::remove_dir_all(root).unwrap();
    }
}

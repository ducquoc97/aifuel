//! Debug-build test seam: with `AIFUEL_FAKE_QUOTA=<file>` quota comes from a
//! JSON file instead of the providers, so isolated runs never touch a real
//! account's usage. The file is re-read on every call, so a run can change it.
//!   { "claude/work": { "remaining": 3 }, "claude/home": { "error": "expired" } }
//! `"backoff": true` makes the account look rate limited.

use super::spec::Provider;
use aifuel_core::ProviderUsage;

#[cfg(not(debug_assertions))]
pub(super) fn lookup(_: Provider, _: &str) -> Option<(ProviderUsage, bool)> {
    None
}

#[cfg(debug_assertions)]
pub(super) fn lookup(provider: Provider, id: &str) -> Option<(ProviderUsage, bool)> {
    use aifuel_core::{ProviderKey, QuotaWindow};
    use serde_json::Value;
    let path = std::env::var_os("AIFUEL_FAKE_QUOTA")?;
    let file: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let entry = file.get(format!("{}/{id}", provider.as_str()))?;
    let key = match provider {
        Provider::Claude => ProviderKey::Claude,
        Provider::Codex => ProviderKey::Codex,
        Provider::Copilot => ProviderKey::Copilot,
    };
    let usage = match (entry.get("error"), entry.get("remaining")) {
        (Some(error), _) => ProviderUsage::error(key, error.as_str().unwrap_or("error")),
        (None, Some(left)) => {
            let left = left.as_f64()?;
            let resets = entry.get("resets_at").and_then(Value::as_f64);
            ProviderUsage::success(
                key,
                vec![QuotaWindow::new(
                    "Current session",
                    "5h",
                    Some(100.0 - left),
                    Some(left),
                    resets,
                )],
            )
        }
        _ => return None,
    };
    let backoff = entry.get("backoff").and_then(Value::as_bool) == Some(true);
    Some((usage, backoff))
}

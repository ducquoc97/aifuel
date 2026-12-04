//! Debug-build test seam: with `AIFUEL_FAKE_QUOTA=<file>` quota comes from a
//! JSON file instead of the providers, so isolated runs never touch a real
//! account's usage. The file is re-read on every call, so a run can change it.
//!   { "claude/work": { "remaining": 3 }, "claude/home": { "error": "expired" } }
//! `"backoff": true` makes the account look rate limited. Real plans have
//! several windows; `"windows": [{"label","remaining"|null,"resets_at"?}]`
//! seeds them, and a null `remaining` is a window with no percent.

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
        (None, _) if entry.get("windows").is_some() => ProviderUsage::success(
            key,
            entry["windows"]
                .as_array()?
                .iter()
                .map(|w| {
                    let left = w.get("remaining").and_then(Value::as_f64);
                    let resets = w.get("resets_at").and_then(Value::as_f64);
                    let label = w.get("label").and_then(Value::as_str).unwrap_or("Window");
                    QuotaWindow::new(label, "fake", None, left, resets)
                })
                .collect(),
        ),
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

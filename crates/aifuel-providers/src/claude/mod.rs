use super::{CatalogProvider, MonitoringFuture, ProviderMonitoring};
use crate::usage_helpers::{
    credentials_expired, deep_find, percent, read_json, response_json, timestamp, unix_timestamp,
    value_string, with_reauth_hint,
};
use aifuel_core::{ProviderKey, ProviderStatus, ProviderUsage, QuotaWindow};
use serde_json::Value;
use std::path::Path;
use std::time::Duration;

mod agent_run;
pub(crate) use agent_run::ADAPTER as AGENT_RUN_ADAPTER;
mod registration;
mod usage_cache;
pub(crate) use registration::ADAPTER as MCP_REGISTRATION_ADAPTER;

pub static DEFINITION: CatalogProvider =
    CatalogProvider::file_source(ProviderKey::Claude, ".claude/.credentials.json");

pub(crate) fn collect(service: &ProviderMonitoring) -> MonitoringFuture<'_> {
    Box::pin(collect_live(service))
}

async fn collect_live(service: &ProviderMonitoring) -> ProviderUsage {
    collect_at(service, &service.home_dir.join(".claude/.credentials.json")).await
}

/// Name the account behind the credential file at `path`, in the shape of
/// Claude Code's `oauthAccount` record in `.claude.json`.
pub(crate) async fn oauth_account(
    service: &ProviderMonitoring,
    path: &Path,
) -> Result<Value, String> {
    let credentials = read_json(path)?;
    let token = deep_find(&credentials, &["accessToken", "access_token"])
        .and_then(Value::as_str)
        .ok_or("No access token in credentials")?;
    let response = service
        .client
        .get(&service.config.claude_profile_url)
        .bearer_auth(token)
        .header("anthropic-beta", "oauth-2025-04-20")
        .send()
        .await
        .map_err(|error| error.to_string())?;
    let profile = response_json(response)
        .await
        .map_err(|error| with_reauth_hint(&error, "claude"))?;
    let field = |section: &str, key: &str| {
        profile
            .get(section)
            .and_then(|value| value.get(key))
            .cloned()
    };
    let uuid = field("account", "uuid").ok_or("OAuth profile has no account uuid")?;
    Ok(serde_json::json!({
        "accountUuid": uuid,
        "emailAddress": field("account", "email"),
        "displayName": field("account", "display_name"),
        "organizationUuid": field("organization", "uuid"),
        "organizationName": field("organization", "name"),
    }))
}

/// Collect usage with the credential file at `path` instead of the default login.
pub(crate) async fn collect_at(service: &ProviderMonitoring, path: &Path) -> ProviderUsage {
    let credentials = match read_json(path) {
        Ok(value) => value,
        Err(error) => return ProviderUsage::error(ProviderKey::Claude, error),
    };
    let fallback = local_snapshot(path);
    collect_snapshot(service, &credentials, fallback).await
}

pub(crate) async fn collect_snapshot(
    service: &ProviderMonitoring,
    credentials: &Value,
    fallback: Option<(Duration, ProviderUsage)>,
) -> ProviderUsage {
    // Claude Code renews OAuth tokens only from interactive sessions, and the
    // rotating refresh grant cannot be replayed safely here, so an expired
    // token is reported as a re-authentication instruction.
    // Claude Code's own cached usage is the freshest honest number, so show it
    // with its age instead of an error.
    if credentials_expired(&credentials) {
        if let Some((age, mut usage)) = fallback
            && usage.status == ProviderStatus::Ok
        {
            usage.detail = Some(format!(
                "Cached {} ago · token expired, run `claude` once to renew",
                usage_cache::short(age)
            ));
            return usage;
        }
        return ProviderUsage::error(
            ProviderKey::Claude,
            "Claude token expired - run `claude` once to renew, no re-login needed",
        );
    }
    let Some(token) =
        deep_find(&credentials, &["accessToken", "access_token"]).and_then(Value::as_str)
    else {
        return ProviderUsage::error(ProviderKey::Claude, "No access token in credentials");
    };
    usage_cache::collect(
        &service.config.claude_usage_url,
        token,
        service.config.claude_usage_min_interval,
        || fetch_usage(service, token, fallback),
    )
    .await
}

async fn fetch_usage(
    service: &ProviderMonitoring,
    token: &str,
    fallback: Option<(Duration, ProviderUsage)>,
) -> usage_cache::Fetched {
    let response = match service
        .client
        .get(&service.config.claude_usage_url)
        .bearer_auth(token)
        .header("anthropic-beta", "oauth-2025-04-20")
        .header("anthropic-version", "2023-06-01")
        .header("User-Agent", "claude-cli/usage-monitor")
        .send()
        .await
    {
        Ok(response) => response,
        Err(error) => {
            return usage_cache::Fetched::Usage(ProviderUsage::error(
                ProviderKey::Claude,
                error.to_string(),
            ));
        }
    };
    if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        let retry_after = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<u64>().ok())
            .map(Duration::from_secs);
        return usage_cache::Fetched::RateLimited(retry_after, fallback);
    }
    let data = match response_json(response).await {
        Ok(data) => data,
        Err(error) => {
            return usage_cache::Fetched::Usage(ProviderUsage::error(
                ProviderKey::Claude,
                with_reauth_hint(&error, "claude"),
            ));
        }
    };
    usage_cache::Fetched::Usage(parse_usage(&data))
}

/// The usage Claude Code last cached in the `.claude.json` beside
/// `credentials`, when it belongs to the same account. Read-only: the file is
/// never written. Windows whose reset time has passed are dropped, because
/// their cached utilization no longer holds.
fn local_snapshot(credentials: &Path) -> Option<(Duration, ProviderUsage)> {
    let dir = credentials.parent()?;
    let identity = if dir.file_name().is_some_and(|name| name == ".claude") {
        dir.parent()?.join(".claude.json")
    } else {
        dir.join(".claude.json")
    };
    let config = read_json(&identity).ok()?;
    snapshot_from_config(&config)
}

pub(crate) fn snapshot_from_config(config: &Value) -> Option<(Duration, ProviderUsage)> {
    let cached = config.get("cachedUsageUtilization")?;
    let account = config.get("oauthAccount")?.get("accountUuid")?;
    if cached.get("accountUuid") != Some(account) {
        return None;
    }
    let fetched_at = timestamp(cached.get("fetchedAtMs")?)?;
    let mut utilization = cached.get("utilization")?.clone();
    let now = unix_timestamp();
    for window in utilization.as_object_mut()?.values_mut() {
        let reset = window
            .as_object()
            .and_then(|object| object.get("resets_at"))
            .and_then(timestamp);
        if reset.is_some_and(|reset| reset <= now) {
            *window = Value::Null;
        }
    }
    let mut usage = parse_usage(&utilization);
    if usage.status != ProviderStatus::Ok {
        return None;
    }
    usage.source = Some("cache".to_owned());
    Some((
        Duration::try_from_secs_f64((now - fetched_at).max(0.0)).ok()?,
        usage,
    ))
}

#[cfg(test)]
mod snapshot_tests {
    use super::snapshot_from_config;
    use serde_json::json;

    #[test]
    fn malformed_cache_timestamp_is_ignored() {
        let config = json!({
            "oauthAccount": {"accountUuid": "fake"},
            "cachedUsageUtilization": {
                "accountUuid": "fake", "fetchedAtMs": -1e100,
                "utilization": {"five_hour": {"utilization": 10}}
            }
        });
        assert!(snapshot_from_config(&config).is_none());
    }
}

fn parse_usage(data: &Value) -> ProviderUsage {
    let mut windows = Vec::new();
    let claims = [
        ("five_hour", "Current session", "5h"),
        ("5_hour", "Current session", "5h"),
        ("5h", "Current session", "5h"),
        ("seven_day", "Current week (all models)", "weekly"),
        ("weekly", "Current week (all models)", "weekly"),
        ("7d", "Current week (all models)", "weekly"),
        ("seven_day_opus", "Current week (Opus only)", "weekly"),
        ("seven_day_sonnet", "Current week (Sonnet only)", "weekly"),
        ("overage", "Usage credits", "monthly"),
    ];
    if let Some(object) = data.as_object() {
        for (key, label, period) in claims {
            let Some(window) = object.get(key).and_then(Value::as_object) else {
                continue;
            };
            let used = percent(window, &["used_percentage", "used_percent", "utilization"]);
            let remaining = percent(
                window,
                &["remaining_percentage", "remaining_percent", "remaining"],
            );
            let resets = window
                .get("resets_at")
                .or_else(|| window.get("resetsAt"))
                .or_else(|| window.get("reset_at"))
                .or_else(|| window.get("resetAt"))
                .and_then(timestamp);
            if used.is_some() || remaining.is_some() || resets.is_some() {
                windows.push(QuotaWindow::new(label, period, used, remaining, resets));
            }
        }
    }
    if windows.is_empty() {
        return ProviderUsage::error(
            ProviderKey::Claude,
            "connected but no usage windows in response",
        );
    }
    let mut result = ProviderUsage::success(ProviderKey::Claude, windows);
    result.plan = deep_find(data, &["plan", "subscription", "tier"]).and_then(value_string);
    result
}

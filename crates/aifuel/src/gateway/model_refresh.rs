//! `aifuel models refresh` / `aifuel models import` and
//! `POST /api/gateway/models/refresh`: discover each integration's current
//! models and record them in the model cache.
//!
//! Every call here is a free metadata read - a local CLI catalog, a local
//! config file, or a `GET /models` listing. Nothing in this module sends a
//! prompt or a completion.

use super::model_cache::{self, Cache, Entry};
use super::model_sources;
use super::route_config::DeclaredModel;
use aifuel_core::{AuthBinding, ExecutionConfig, KeyDelivery, WireApi};
use aifuel_providers::ForwardOutcome;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;

/// The outcome for one integration: how many models it now lists, or why
/// the refresh failed (its previous cache entry is kept).
#[derive(Debug, Serialize)]
pub struct RefreshResult {
    pub integration: String,
    pub count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

type Fetched = Result<(String, Vec<DeclaredModel>), String>;

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Refresh every integration with a model source - or just `only` - and
/// persist the cache. Integrations without a source (no API key stored,
/// OAuth-only HTTP endpoints, local servers) are left out of the results
/// unless named in `only`.
pub fn refresh(only: Option<&str>) -> Result<Vec<RefreshResult>, String> {
    let registry = crate::integration_registry()?;
    let credentials = aifuel_providers::CredentialStore::new(crate::aifuel_config_dir()?);
    let runtime = tokio::runtime::Runtime::new()
        .map_err(|error| format!("could not start the model refresh runtime: {error}"))?;

    let mut fetched: Vec<(String, Fetched)> = Vec::new();
    let mut shared: BTreeMap<String, Fetched> = BTreeMap::new();
    for descriptor in registry.list() {
        let id = descriptor.id().as_str().to_owned();
        if only.is_some_and(|only| only != id) {
            continue;
        }
        let family = id.split(':').next().unwrap_or_default();
        let result = match (&descriptor.integration.execution, family) {
            (ExecutionConfig::Cli { .. }, "codex" | "claude" | "copilot")
            | (ExecutionConfig::Http { .. }, "codex" | "claude" | "copilot") => {
                // Harness families share one listing across their ids.
                shared
                    .entry(family.to_owned())
                    .or_insert_with(|| runtime.block_on(fetch_harness(family)))
                    .clone()
            }
            (
                ExecutionConfig::Http {
                    endpoint,
                    protocol,
                    auth:
                        auth @ AuthBinding::ApiKey {
                            delivery: KeyDelivery::Bearer | KeyDelivery::Header { .. },
                            ..
                        },
                },
                _,
            ) => {
                let resolved = aifuel_providers::oauth::resolve_ready_with_env(
                    &credentials,
                    auth,
                    descriptor.id(),
                    &BTreeMap::new(),
                );
                match resolved {
                    Ok(auth) => runtime.block_on(fetch_api_key(endpoint, protocol, &auth)),
                    Err(_) if only.is_none() => continue,
                    Err(_) => Err("no API key is configured (`aifuel auth set-key`)".to_owned()),
                }
            }
            _ if only.is_some() => Err("this integration has no model listing source".to_owned()),
            _ => continue,
        };
        fetched.push((id, result));
    }
    if let (Some(only), true) = (only, fetched.is_empty()) {
        return Err(format!("unknown integration {only:?}"));
    }

    let path = model_cache::path()?;
    let mut cache = model_cache::load(&path);
    let results = apply(&mut cache, fetched, now());
    model_cache::save(&path, &cache)?;
    Ok(results)
}

/// Fold fetch outcomes into the cache: a success replaces that
/// integration's entry, a failure leaves the previous one untouched.
fn apply(cache: &mut Cache, fetched: Vec<(String, Fetched)>, now: u64) -> Vec<RefreshResult> {
    fetched
        .into_iter()
        .map(|(integration, result)| match result {
            Ok((source, models)) => {
                let count = models.len();
                cache.integrations.insert(
                    integration.clone(),
                    Entry {
                        fetched_at: now,
                        source,
                        models,
                    },
                );
                RefreshResult {
                    integration,
                    count,
                    error: None,
                }
            }
            Err(error) => RefreshResult {
                integration,
                count: 0,
                error: Some(error),
            },
        })
        .collect()
}

async fn fetch_harness(family: &str) -> Fetched {
    match family {
        "codex" => {
            let listed = aifuel_providers::codex_listed_models().await?;
            Ok((
                "codex debug models --bundled".to_owned(),
                model_sources::from_codex(listed),
            ))
        }
        "claude" => {
            let config = aifuel_core::user_home_dir()
                .ok()
                .and_then(|home| std::fs::read_to_string(home.join(".claude.json")).ok())
                .and_then(|text| serde_json::from_str::<Value>(&text).ok());
            Ok((
                "claude aliases + ~/.claude.json".to_owned(),
                model_sources::from_claude(config.as_ref()),
            ))
        }
        _ => {
            let body = aifuel_providers::copilot_list_models().await?;
            Ok((
                "GET {copilot api}/models".to_owned(),
                model_sources::parse_listing(&body)?,
            ))
        }
    }
}

async fn fetch_api_key(
    endpoint: &aifuel_core::EndpointConfig,
    protocol: &WireApi,
    auth: &aifuel_providers::ResolvedAuth,
) -> Fetched {
    let mut endpoint = endpoint.clone();
    let path = if endpoint
        .base_url
        .contains("generativelanguage.googleapis.com")
    {
        "models?pageSize=1000"
    } else if matches!(protocol, WireApi::AnthropicMessages) {
        endpoint
            .extra_headers
            .entry("anthropic-version".to_owned())
            .or_insert_with(|| "2023-06-01".to_owned());
        "v1/models?limit=1000"
    } else {
        "models"
    };
    let outcome = aifuel_providers::get_json(&endpoint, auth, path).await?;
    let source = format!("GET {}/{}", endpoint.base_url.trim_end_matches('/'), path);
    match outcome {
        ForwardOutcome::Answered { status, body, .. } if (200..300).contains(&status) => {
            let body: Value = serde_json::from_slice(&body)
                .map_err(|error| format!("the /models response is not JSON: {error}"))?;
            Ok((source, model_sources::parse_listing(&body)?))
        }
        ForwardOutcome::Answered { status, .. } => Err(match status {
            401 | 403 => format!("HTTP {status} - the API key was rejected"),
            _ => format!("HTTP {status} from the /models endpoint"),
        }),
        ForwardOutcome::Unreachable { reason } => Err(format!("unreachable: {reason}")),
    }
}

/// `aifuel models import [url|file]`: seed API-key integrations from a
/// models.dev `api.json` (default `https://models.dev/api.json`). Each
/// `<provider>:api-key` integration takes the provider's entry of the
/// same id.
pub fn import(source: Option<&str>) -> Result<Vec<RefreshResult>, String> {
    let source = source.unwrap_or("https://models.dev/api.json");
    let text = if source.starts_with("http://") || source.starts_with("https://") {
        let after = source.find("://").map_or(0, |i| i + 3);
        let split = source[after..]
            .find('/')
            .map_or(source.len(), |i| after + i);
        let (origin, path) = source.split_at(split);
        let endpoint = aifuel_core::EndpointConfig {
            base_url: origin.to_owned(),
            extra_headers: BTreeMap::new(),
            request_timeout_seconds: None,
        };
        let runtime = tokio::runtime::Runtime::new()
            .map_err(|error| format!("could not start the import runtime: {error}"))?;
        let outcome = runtime.block_on(aifuel_providers::get_json(
            &endpoint,
            &aifuel_providers::ResolvedAuth::None,
            path,
        ))?;
        match outcome {
            ForwardOutcome::Answered { status, body, .. } if (200..300).contains(&status) => {
                String::from_utf8(body).map_err(|_| "the catalog is not UTF-8".to_owned())?
            }
            ForwardOutcome::Answered { status, .. } => {
                return Err(format!("HTTP {status} from {source}"));
            }
            ForwardOutcome::Unreachable { reason } => return Err(format!("unreachable: {reason}")),
        }
    } else {
        std::fs::read_to_string(source)
            .map_err(|error| format!("could not read {source}: {error}"))?
    };
    let catalog: Value = serde_json::from_str(&text)
        .map_err(|error| format!("{source} is not valid JSON: {error}"))?;

    let registry = crate::integration_registry()?;
    let mut fetched: Vec<(String, Fetched)> = Vec::new();
    for descriptor in registry.list() {
        let id = descriptor.id().as_str();
        if !id.ends_with(":api-key") {
            continue;
        }
        if let Some(models) =
            model_sources::from_models_dev(&catalog, descriptor.provider().as_str())
        {
            fetched.push((id.to_owned(), Ok(("models.dev import".to_owned(), models))));
        }
    }
    let path = model_cache::path()?;
    let mut cache = model_cache::load(&path);
    let results = apply(&mut cache, fetched, now());
    model_cache::save(&path, &cache)?;
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str) -> DeclaredModel {
        DeclaredModel::Id(id.to_owned())
    }

    #[test]
    fn a_failed_refresh_keeps_the_previous_cache_entry() {
        let mut cache = Cache::default();
        apply(
            &mut cache,
            vec![("codex".into(), Ok(("v1".into(), vec![model("a")])))],
            100,
        );
        let results = apply(
            &mut cache,
            vec![
                (
                    "codex".into(),
                    Err("HTTP 401 - the API key was rejected".into()),
                ),
                (
                    "claude".into(),
                    Ok(("aliases".into(), vec![model("opus"), model("sonnet")])),
                ),
            ],
            200,
        );
        assert_eq!(
            results[0].error.as_deref(),
            Some("HTTP 401 - the API key was rejected")
        );
        assert_eq!(results[1].count, 2);
        let kept = &cache.integrations["codex"];
        assert_eq!(
            (kept.fetched_at, kept.source.as_str(), kept.models.len()),
            (100, "v1", 1)
        );
        assert_eq!(cache.integrations["claude"].fetched_at, 200);
    }
}

//! The discovered-model cache: `<aifuel config dir>/models-cache.json`,
//! written by `aifuel models refresh` and merged between the release
//! defaults and `gateway.json`'s `models` (builtin < cache < user).
//!
//! A failed refresh never touches an existing entry, and a missing or
//! malformed file reads as an empty cache so the model list cannot break
//! over it.

use crate::gateway::route_config::DeclaredModel;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const FILE_NAME: &str = "models-cache.json";

/// A cache entry older than this is `stale`; it still serves until the
/// next refresh replaces it.
pub(crate) const TTL_SECONDS: u64 = 24 * 60 * 60;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Cache {
    #[serde(default)]
    pub(crate) integrations: BTreeMap<String, Entry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub(crate) fetched_at: u64,
    pub(crate) source: String,
    pub(crate) models: Vec<DeclaredModel>,
}

impl Entry {
    pub(crate) fn is_stale(&self, now: u64) -> bool {
        now.saturating_sub(self.fetched_at) >= TTL_SECONDS
    }
}

pub(crate) fn path() -> Result<PathBuf, String> {
    Ok(crate::aifuel_config_dir()?.join(FILE_NAME))
}

pub(crate) fn load_default() -> Cache {
    path().map(|path| load(&path)).unwrap_or_default()
}

pub(crate) fn load(path: &Path) -> Cache {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub(crate) fn save(path: &Path, cache: &Cache) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(cache)
        .map_err(|error| format!("could not serialize the model cache: {error}"))?;
    let parent = path
        .parent()
        .ok_or_else(|| "the model cache path has no parent directory".to_owned())?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
    let temp = parent.join(format!(".{FILE_NAME}.{}.tmp", std::process::id()));
    fs::write(&temp, bytes)
        .and_then(|()| fs::rename(&temp, path))
        .map_err(|error| format!("could not write {}: {error}", path.display()))
}

/// Per-integration cache metadata for the list endpoint: when it was
/// fetched, from where, how many models, and whether the TTL has lapsed.
pub(crate) fn summary() -> serde_json::Value {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let integrations: serde_json::Map<_, _> = load_default()
        .integrations
        .into_iter()
        .map(|(id, entry)| {
            let value = serde_json::json!({
                "fetched_at": entry.fetched_at,
                "source": entry.source,
                "count": entry.models.len(),
                "stale": entry.is_stale(now),
            });
            (id, value)
        })
        .collect();
    serde_json::Value::Object(integrations)
}

/// Lay the cache over the bundled defaults. A discovered model replaces
/// the bundled entry of the same id but inherits its label and efforts
/// when the listing carries none (a bare `/models` response has no effort
/// data); new ids append. Once an integration has a cache entry, only
/// its discovered models stay flagged `latest`.
pub(crate) fn overlay(
    mut base: BTreeMap<String, Vec<DeclaredModel>>,
    cache: &Cache,
) -> BTreeMap<String, Vec<DeclaredModel>> {
    for (integration, entry) in &cache.integrations {
        let models = base.entry(integration.clone()).or_default();
        for model in models.iter_mut() {
            clear_latest(model);
        }
        for found in &entry.models {
            let mut found = found.clone();
            match models.iter_mut().find(|m| m.id() == found.id()) {
                Some(existing) => {
                    inherit(&mut found, existing);
                    *existing = found;
                }
                None => models.push(found),
            }
        }
    }
    base
}

fn clear_latest(model: &mut DeclaredModel) {
    if let DeclaredModel::Full { latest, .. } = model {
        *latest = false;
    }
}

fn inherit(found: &mut DeclaredModel, existing: &DeclaredModel) {
    if let DeclaredModel::Full {
        label,
        efforts,
        default_effort,
        ..
    } = found
    {
        if label.is_none() {
            *label = existing.label().map(str::to_owned);
        }
        if efforts.is_empty() {
            *efforts = existing.efforts().to_vec();
            if default_effort.is_none() {
                *default_effort = existing.default_effort().map(str::to_owned);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full(id: &str, efforts: &[&str], latest: bool, discovered: bool) -> DeclaredModel {
        DeclaredModel::Full {
            id: id.to_owned(),
            label: Some(format!("label {id}")),
            efforts: efforts.iter().map(|e| (*e).to_owned()).collect(),
            default_effort: efforts.first().map(|e| (*e).to_owned()),
            released: None,
            latest,
            discovered,
        }
    }

    fn cache_with(integration: &str, fetched_at: u64, models: Vec<DeclaredModel>) -> Cache {
        let mut cache = Cache::default();
        cache.integrations.insert(
            integration.to_owned(),
            Entry {
                fetched_at,
                source: "test".to_owned(),
                models,
            },
        );
        cache
    }

    #[test]
    fn cache_overrides_builtin_and_user_overrides_cache() {
        let builtin =
            BTreeMap::from([("codex".to_owned(), vec![full("a", &["low"], true, false)])]);
        let cache = cache_with(
            "codex",
            1,
            vec![
                full("a", &["high"], false, true),
                full("b", &[], true, true),
            ],
        );
        let user = BTreeMap::from([("codex".to_owned(), vec![DeclaredModel::Id("b".to_owned())])]);

        let layered = overlay(builtin, &cache);
        assert_eq!(layered["codex"][0].efforts(), ["high"]);
        assert!(layered["codex"][1].discovered());

        let merged = crate::gateway::route_config::merge_declared(layered, user);
        let b = merged["codex"].iter().find(|m| m.id() == "b").unwrap();
        assert!(!b.discovered(), "the user declaration wins over the cache");
        assert_eq!(merged["codex"].len(), 2);
    }

    #[test]
    fn a_listing_without_efforts_keeps_the_bundled_efforts_and_label() {
        let builtin = BTreeMap::from([(
            "x".to_owned(),
            vec![full("m", &["low", "high"], false, false)],
        )]);
        let bare = DeclaredModel::Full {
            id: "m".to_owned(),
            label: None,
            efforts: vec![],
            default_effort: None,
            released: Some("2026-01-01".to_owned()),
            latest: false,
            discovered: true,
        };
        let layered = overlay(builtin, &cache_with("x", 1, vec![bare]));
        let m = &layered["x"][0];
        assert_eq!(m.efforts(), ["low", "high"]);
        assert_eq!(m.label(), Some("label m"));
        assert_eq!(m.released(), Some("2026-01-01"));
    }

    #[test]
    fn a_cached_integration_drops_stale_latest_flags() {
        let builtin = BTreeMap::from([(
            "codex".to_owned(),
            vec![
                full("old", &[], true, false),
                full("new", &[], false, false),
            ],
        )]);
        let layered = overlay(
            builtin,
            &cache_with("codex", 1, vec![full("new", &[], true, true)]),
        );
        assert!(!layered["codex"][0].latest());
        assert!(layered["codex"][1].latest());
    }

    #[test]
    fn entries_go_stale_after_the_ttl() {
        let entry = &cache_with("x", 1_000, vec![]).integrations["x"].clone();
        assert!(!entry.is_stale(1_000 + TTL_SECONDS - 1));
        assert!(entry.is_stale(1_000 + TTL_SECONDS));
    }

    #[test]
    fn a_malformed_or_missing_cache_reads_empty_and_save_round_trips() {
        let dir = std::env::temp_dir().join(format!("aifuel-model-cache-{}", std::process::id()));
        let file = dir.join(FILE_NAME);
        assert!(load(&file).integrations.is_empty());
        fs::create_dir_all(&dir).unwrap();
        fs::write(&file, "{not json").unwrap();
        assert!(load(&file).integrations.is_empty());
        save(
            &file,
            &cache_with("x", 5, vec![full("m", &["low"], true, true)]),
        )
        .unwrap();
        let back = load(&file);
        assert_eq!(back.integrations["x"].fetched_at, 5);
        assert_eq!(back.integrations["x"].models[0].efforts(), ["low"]);
        fs::remove_dir_all(&dir).unwrap();
    }
}

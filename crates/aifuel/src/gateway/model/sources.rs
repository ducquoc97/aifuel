//! Parsers for the model listings `aifuel models refresh` reads. Pure
//! functions over already-fetched bodies so every shape is testable from
//! a fixture without network.

use crate::gateway::route_config::DeclaredModel;
use aifuel_providers::ProviderCatalogModel;
use serde_json::Value;
use std::collections::BTreeSet;

/// How many of a listing's newest models carry the `latest` flag.
const LATEST_COUNT: usize = 3;

/// Claude Code resolves these aliases to the newest model itself, so they
/// stay fresh without a release or a refresh.
pub(super) const CLAUDE_ALIASES: &[(&str, &str)] = &[
    ("opus", "Opus (latest)"),
    ("sonnet", "Sonnet (latest)"),
    ("haiku", "Haiku (latest)"),
    ("fable", "Fable (latest)"),
];

/// The levels `claude --effort` accepts. Haiku models take none.
const CLAUDE_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

fn claude_efforts(id: &str) -> Vec<String> {
    if id.contains("haiku") {
        return Vec::new();
    }
    CLAUDE_EFFORTS.iter().map(|e| (*e).to_owned()).collect()
}

/// Ids that never serve a chat selector.
const NON_CHAT: &[&str] = &[
    "embed",
    "whisper",
    "tts",
    "dall-e",
    "moderation",
    "transcribe",
    "rerank",
    "imagen",
];

fn discovered(id: String, label: Option<String>) -> DeclaredModel {
    DeclaredModel::Full {
        id,
        label,
        efforts: Vec::new(),
        default_effort: None,
        released: None,
        latest: false,
        discovered: true,
    }
}

fn set_released(model: &mut DeclaredModel, date: Option<String>) {
    if let DeclaredModel::Full { released, .. } = model {
        *released = date;
    }
}

fn set_efforts(model: &mut DeclaredModel, values: Vec<String>) {
    if let DeclaredModel::Full { efforts, .. } = model {
        *efforts = values;
    }
}

/// Newest first (undated models keep their order after the dated ones),
/// duplicates dropped, and the newest dated few flagged `latest`.
fn finish(models: Vec<DeclaredModel>) -> Vec<DeclaredModel> {
    let mut seen = BTreeSet::new();
    let mut models: Vec<_> = models
        .into_iter()
        .filter(|model| seen.insert(model.id().to_owned()))
        .collect();
    models.sort_by(|a, b| b.released().cmp(&a.released()));
    for model in models.iter_mut().take(LATEST_COUNT) {
        if let (true, DeclaredModel::Full { latest, .. }) = (model.released().is_some(), model) {
            *latest = true;
        }
    }
    models
}

fn iso_date(item: &Value) -> Option<String> {
    if let Some(text) = item.get("created_at").and_then(Value::as_str) {
        return text.get(..10).map(str::to_owned);
    }
    let secs = item
        .get("created")
        .and_then(Value::as_i64)
        .filter(|s| *s > 0)?;
    chrono::DateTime::from_timestamp(secs, 0).map(|t| t.format("%Y-%m-%d").to_string())
}

/// One `/models` response in any shape the supported APIs return:
/// OpenAI-compatible and OpenRouter (`data[].id`, `created`), Anthropic
/// (`data[].id`, `display_name`, `created_at`), Gemini (`models[].name`
/// as `models/<id>`), and Copilot (`data[]` with `model_picker_enabled`
/// and `capabilities`).
pub(super) fn parse_listing(body: &Value) -> Result<Vec<DeclaredModel>, String> {
    let items = body
        .get("data")
        .or_else(|| body.get("models"))
        .and_then(Value::as_array)
        .ok_or_else(|| "the response holds no `data` or `models` list".to_owned())?;
    let mut models = Vec::new();
    for item in items {
        let Some(raw_id) = item
            .get("id")
            .or_else(|| item.get("name"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let id = raw_id.strip_prefix("models/").unwrap_or(raw_id).trim();
        let lowered = id.to_lowercase();
        if id.is_empty() || NON_CHAT.iter().any(|marker| lowered.contains(marker)) {
            continue;
        }
        if item.get("model_picker_enabled").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        let capabilities = item.get("capabilities");
        if capabilities
            .and_then(|c| c.get("type"))
            .and_then(Value::as_str)
            .is_some_and(|kind| kind != "chat")
        {
            continue;
        }
        if item
            .get("supportedGenerationMethods")
            .and_then(Value::as_array)
            .is_some_and(|methods| !methods.iter().any(|m| m == "generateContent"))
        {
            continue;
        }
        let label = ["display_name", "displayName", "name"]
            .iter()
            .find_map(|key| item.get(key).and_then(Value::as_str))
            .filter(|label| *label != raw_id && !label.is_empty())
            .map(str::to_owned);
        let mut model = discovered(id.to_owned(), label);
        set_released(&mut model, iso_date(item));
        let efforts = capabilities
            .and_then(|c| c.get("supports"))
            .and_then(|s| s.get("reasoning_effort"))
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            });
        if let Some(efforts) = efforts {
            set_efforts(&mut model, efforts);
        }
        models.push(model);
    }
    Ok(finish(models))
}

/// Codex's own picker list: the catalog is already in priority order
/// (newest first), so the first few are the latest.
pub(super) fn from_codex(listed: Vec<ProviderCatalogModel>) -> Vec<DeclaredModel> {
    listed
        .into_iter()
        .enumerate()
        .map(|(index, model)| DeclaredModel::Full {
            id: model.model_id,
            label: model.display_label,
            efforts: model.supported_efforts.unwrap_or_default(),
            default_effort: model.default_effort,
            released: None,
            latest: index < LATEST_COUNT,
            discovered: true,
        })
        .collect()
}

/// The always-fresh Claude Code aliases, then what Claude Code itself
/// cached in `~/.claude.json`: the extra picker options
/// (`additionalModelOptionsCache`) and the priced full ids
/// (`additionalModelCostsCache`). Both caches are undocumented and
/// best-effort - absent or reshaped, only the aliases remain.
pub(super) fn from_claude(config: Option<&Value>) -> Vec<DeclaredModel> {
    let mut models: Vec<DeclaredModel> = CLAUDE_ALIASES
        .iter()
        .map(|(id, label)| DeclaredModel::Full {
            id: (*id).to_owned(),
            label: Some((*label).to_owned()),
            efforts: claude_efforts(id),
            default_effort: None,
            released: None,
            latest: true,
            discovered: true,
        })
        .collect();
    let Some(config) = config else {
        return models;
    };
    if let Some(options) = config
        .get("additionalModelOptionsCache")
        .and_then(Value::as_array)
    {
        for option in options {
            if let Some(value) = option.get("value").and_then(Value::as_str) {
                let label = option
                    .get("label")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let mut model = discovered(value.to_owned(), label);
                set_efforts(&mut model, claude_efforts(value));
                models.push(model);
            }
        }
    }
    if let Some(costs) = config
        .get("additionalModelCostsCache")
        .and_then(Value::as_object)
    {
        let mut ids: Vec<&String> = costs.keys().collect();
        ids.sort_by(|a, b| b.cmp(a));
        models.extend(ids.into_iter().map(|id| {
            let mut model = discovered(id.clone(), None);
            set_efforts(&mut model, claude_efforts(id));
            model
        }));
    }
    let mut seen = BTreeSet::new();
    models.retain(|model| seen.insert(model.id().to_owned()));
    models
}

/// The models.dev `api.json` entries for one provider id, newest release
/// first, deprecated ones dropped.
pub(super) fn from_models_dev(catalog: &Value, provider: &str) -> Option<Vec<DeclaredModel>> {
    let models = catalog.get(provider)?.get("models")?.as_object()?;
    let listed = models
        .iter()
        .filter(|(_, model)| model.get("status").and_then(Value::as_str) != Some("deprecated"))
        .map(|(id, model)| {
            let label = model.get("name").and_then(Value::as_str).map(str::to_owned);
            let mut entry = discovered(id.clone(), label.filter(|label| label != id));
            let date = model
                .get("release_date")
                .and_then(Value::as_str)
                .map(str::to_owned);
            set_released(&mut entry, date);
            entry
        })
        .collect();
    Some(finish(listed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ids(models: &[DeclaredModel]) -> Vec<&str> {
        models.iter().map(DeclaredModel::id).collect()
    }

    #[test]
    fn openai_shape_sorts_newest_first_and_drops_non_chat_models() {
        let body = json!({"data": [
            {"id": "gpt-old", "created": 1_600_000_000},
            {"id": "text-embedding-3-large", "created": 1_900_000_000},
            {"id": "gpt-new", "created": 1_800_000_000},
            {"id": "undated"}
        ]});
        let models = parse_listing(&body).unwrap();
        assert_eq!(ids(&models), ["gpt-new", "gpt-old", "undated"]);
        assert_eq!(models[0].released(), Some("2027-01-15"));
        assert!(models[0].latest() && models[1].latest() && !models[2].latest());
    }

    #[test]
    fn anthropic_shape_uses_display_name_and_created_at() {
        let body = json!({"data": [
            {"id": "claude-a", "display_name": "Claude A", "created_at": "2025-02-19T00:00:00Z", "type": "model"},
            {"id": "claude-b", "display_name": "Claude B", "created_at": "2026-01-05T00:00:00Z", "type": "model"}
        ], "has_more": false});
        let models = parse_listing(&body).unwrap();
        assert_eq!(ids(&models), ["claude-b", "claude-a"]);
        assert_eq!(models[0].label(), Some("Claude B"));
        assert_eq!(models[1].released(), Some("2025-02-19"));
    }

    #[test]
    fn gemini_shape_strips_the_models_prefix_and_needs_generate_content() {
        let body = json!({"models": [
            {"name": "models/gemini-9", "displayName": "Gemini 9", "supportedGenerationMethods": ["generateContent"]},
            {"name": "models/aqa", "displayName": "AQA", "supportedGenerationMethods": ["generateAnswer"]}
        ]});
        let models = parse_listing(&body).unwrap();
        assert_eq!(ids(&models), ["gemini-9"]);
        assert_eq!(models[0].label(), Some("Gemini 9"));
    }

    #[test]
    fn copilot_shape_honors_picker_flag_type_and_reasoning_efforts() {
        let body = json!({"data": [
            {"id": "gpt-x", "name": "GPT X", "model_picker_enabled": true,
             "capabilities": {"type": "chat", "supports": {"reasoning_effort": ["low", "high"]}}},
            {"id": "hidden", "model_picker_enabled": false, "capabilities": {"type": "chat"}},
            {"id": "text-3", "model_picker_enabled": true, "capabilities": {"type": "embeddings"}}
        ]});
        let models = parse_listing(&body).unwrap();
        assert_eq!(ids(&models), ["gpt-x"]);
        assert_eq!(models[0].efforts(), ["low", "high"]);
    }

    #[test]
    fn an_unrecognised_body_is_an_error_not_an_empty_list() {
        assert!(parse_listing(&json!({"error": "nope"})).is_err());
    }

    #[test]
    fn codex_listing_keeps_priority_order_and_flags_the_first_three() {
        let model = |id: &str| ProviderCatalogModel {
            model_id: id.to_owned(),
            display_label: None,
            default_effort: Some("low".to_owned()),
            supported_efforts: Some(vec!["low".to_owned(), "high".to_owned()]),
        };
        let models = from_codex(vec![model("a"), model("b"), model("c"), model("d")]);
        assert_eq!(ids(&models), ["a", "b", "c", "d"]);
        assert!(models[2].latest() && !models[3].latest());
        assert_eq!(models[0].efforts(), ["low", "high"]);
    }

    #[test]
    fn claude_lists_aliases_then_cached_options_and_costs_without_duplicates() {
        let config = json!({
            "additionalModelOptionsCache": [{"value": "claude-fable-5-2[1m]", "label": "Fable"}],
            "additionalModelCostsCache": {"claude-fable-5": {}, "claude-fable-5-2": {}}
        });
        let models = from_claude(Some(&config));
        assert_eq!(
            ids(&models),
            [
                "opus",
                "sonnet",
                "haiku",
                "fable",
                "claude-fable-5-2[1m]",
                "claude-fable-5-2",
                "claude-fable-5"
            ]
        );
        assert!(models[0].latest() && !models[4].latest());
        assert_eq!(models[0].efforts(), CLAUDE_EFFORTS);
        assert!(models[2].efforts().is_empty(), "haiku takes no effort");
        assert_eq!(models[5].efforts(), CLAUDE_EFFORTS);
        assert_eq!(
            ids(&from_claude(None)),
            ["opus", "sonnet", "haiku", "fable"]
        );
    }

    #[test]
    fn models_dev_orders_by_release_date_and_skips_deprecated() {
        let catalog = json!({"openai": {"models": {
            "a": {"name": "A", "release_date": "2025-01-01"},
            "b": {"name": "B", "release_date": "2026-03-01"},
            "c": {"name": "C", "release_date": "2027-01-01", "status": "deprecated"}
        }}});
        let models = from_models_dev(&catalog, "openai").unwrap();
        assert_eq!(ids(&models), ["b", "a"]);
        assert!(from_models_dev(&catalog, "missing").is_none());
    }
}

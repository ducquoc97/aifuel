//! Copilot CLI keeps every signed-in user in one `config.json`, and
//! `lastLoggedInUser` names the active one. A login here is that user's token
//! entries, carried as a minimal config so it can be merged into any other
//! `config.json` without touching its settings or the other users.

use super::fsutil::write_private;
use super::spec::{Layout, Login};
use aifuel_providers::{copilot_active_token_key, parse_copilot_config};
use serde_json::{Map, Value, json};

const TOKEN_MAPS: [&str; 2] = ["copilotTokens", "authTokens"];

pub(super) fn signed_out_config(path: &std::path::Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(config) = parse_copilot_config(&raw) else {
        return false;
    };
    let Some(object) = config.as_object() else {
        return false;
    };
    object.get("lastLoggedInUser").is_none_or(Value::is_null)
        && TOKEN_MAPS.iter().all(|key| {
            object
                .get(*key)
                .is_none_or(|value| value.as_object().is_some_and(|map| map.is_empty()))
        })
}

pub fn read_login(layout: &Layout) -> Result<Login, String> {
    let path = &layout.credentials;
    let raw = std::fs::read_to_string(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    let config = parse_copilot_config(&raw)
        .map_err(|error| format!("{} is not valid JSON: {error}", path.display()))?;
    let key = copilot_active_token_key(&config).ok_or_else(|| {
        format!(
            "{} has no unambiguous Copilot user with a valid token",
            path.display()
        )
    })?;
    login_from_config(&config, &key, path)
}

pub(super) fn login_from_config(
    config: &Value,
    key: &str,
    path: &std::path::Path,
) -> Result<Login, String> {
    let (host, login) = key
        .rsplit_once(':')
        .ok_or_else(|| format!("unrecognized Copilot token key in {}", path.display()))?;
    let user = json!({ "host": host, "login": login });
    let mut snapshot = json!({ "lastLoggedInUser": user, "loggedInUsers": [user] });
    for map in TOKEN_MAPS {
        let owned: Map<String, Value> = config
            .get(map)
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(name, _)| {
                *name == key
                    || (map == "authTokens"
                        && name.rsplit_once(':').is_some_and(|(owner, _)| owner == key))
            })
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        snapshot[map] = Value::Object(owned);
    }
    Ok(Login {
        identity: key.to_owned(),
        label: login.to_owned(),
        credentials: serde_json::to_vec_pretty(&snapshot).map_err(|error| error.to_string())?,
        oauth_account: None,
    })
}

/// Merge the login into `layout`'s `config.json` and make it the active
/// user. Everything else in the file, including its leading `//` comments,
/// is kept as it was.
pub fn write_login(layout: &Layout, login: &Login) -> Result<(), String> {
    let snapshot: Value = serde_json::from_slice(&login.credentials)
        .map_err(|error| format!("stored Copilot login is not valid JSON: {error}"))?;
    let path = &layout.credentials;
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
    };
    let mut config = if raw.trim().is_empty() {
        json!({})
    } else {
        parse_copilot_config(&raw)
            .map_err(|error| format!("{} is not valid JSON: {error}", path.display()))?
    };
    let object = config
        .as_object_mut()
        .ok_or_else(|| format!("{} is not a JSON object", path.display()))?;
    for map in TOKEN_MAPS {
        let incoming = snapshot[map].as_object().cloned().unwrap_or_default();
        let target = object.entry(map).or_insert_with(|| json!({}));
        let target = target
            .as_object_mut()
            .ok_or_else(|| format!("{map} in {} is not an object", path.display()))?;
        target.extend(incoming);
    }
    let user = snapshot["lastLoggedInUser"].clone();
    let known = object.entry("loggedInUsers").or_insert_with(|| json!([]));
    if let Some(users) = known.as_array_mut()
        && !users.contains(&user)
    {
        users.push(user.clone());
    }
    object.insert("lastLoggedInUser".to_owned(), user);

    let comments: String = raw
        .lines()
        .take_while(|line| line.trim_start().starts_with("//"))
        .map(|line| format!("{line}\n"))
        .collect();
    let body = serde_json::to_string_pretty(&config).map_err(|error| error.to_string())?;
    write_private(path, format!("{comments}{body}\n").as_bytes())
}

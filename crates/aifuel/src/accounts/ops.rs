//! Ways an account enters the registry, and shared-item linking for profiles.

use super::fsutil::create_private_dir;
use super::spec::{Layout, PROVIDERS, Provider, Shared, Spec, claude_login};
use super::store::{Account, Active, AddOutcome, Store};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// Register the provider's current default login.
pub fn snapshot_default(
    store: &Store,
    provider: Provider,
    id: Option<&str>,
) -> Result<(Account, AddOutcome), String> {
    let _lock = store.lock()?;
    let spec = provider.spec();
    let login = spec
        .read_login(&spec.default_layout(store.home()))
        .map_err(|error| format!("{error}; sign in with the {} CLI first", spec.name))?;
    store.add_login(provider, &login, id)
}

/// What `ensure_active_saved` did; warnings never stop the caller.
#[derive(Default)]
pub struct AutoSave {
    pub saved: Vec<Account>,
    pub warnings: Vec<String>,
}

/// Read once by each caller (CLI, dashboard) and never inside the save.
pub fn autosave_enabled() -> bool {
    std::env::var("AIFUEL_ACCOUNT_AUTOSAVE").map_or(true, |value| value.trim() != "0")
}

/// Save each provider's default login as an account when it is signed in,
/// has an identity and matches no saved account. Local files only: no
/// network, no token refresh. Idempotent. A busy accounts lock skips the
/// save quietly, so read paths never wait. Callers check `autosave_enabled`.
pub fn ensure_active_saved(store: &Store, only: Option<Provider>) -> AutoSave {
    let mut report = AutoSave::default();
    for provider in PROVIDERS
        .into_iter()
        .filter(|p| only.is_none_or(|only| only == *p))
    {
        match save_if_unsaved(store, provider) {
            Ok(Some(account)) => report.saved.push(account),
            Ok(None) => {}
            Err(error) => report.warnings.push(format!(
                "could not save the current {} login: {error}",
                provider.as_str()
            )),
        }
    }
    report
}

fn save_if_unsaved(store: &Store, provider: Provider) -> Result<Option<Account>, String> {
    match store.active_state(provider)? {
        Active::SignedOut => return Ok(None),
        Active::Saved(_) if provider != Provider::Copilot => return Ok(None),
        _ => {}
    }
    let Some(_lock) = store.lock_within(Duration::ZERO)? else {
        return Ok(None);
    };
    let spec = provider.spec();
    let layout = spec.default_layout(store.home());
    let mut login = spec.read_login(&layout)?;
    if provider == Provider::Copilot {
        if let Some(active) = active_copilot_login(&layout) {
            login = active;
        }
    }
    if !has_active_credential(provider, &layout, &login) {
        return Ok(None);
    }
    if store
        .load()?
        .accounts
        .iter()
        .any(|account| account.provider == provider && account.identity == login.identity)
    {
        return Ok(None);
    }
    if store.is_dismissed(provider, &login.identity)? {
        return Ok(None);
    }
    // add_login dedupes by identity, so a concurrent save is only refreshed.
    let (account, outcome) = store.add_login(provider, &login, None)?;
    Ok((outcome == AddOutcome::Added).then_some(account))
}

fn active_copilot_login(layout: &Layout) -> Option<super::spec::Login> {
    let raw = std::fs::read_to_string(&layout.credentials).ok()?;
    let config = aifuel_providers::parse_copilot_config(&raw).ok()?;
    let tokens = config.get("copilotTokens")?.as_object()?;
    let valid: Vec<_> = tokens
        .iter()
        .filter(|(key, value)| {
            key.rsplit_once(':')
                .is_some_and(|(host, name)| !host.trim().is_empty() && !name.trim().is_empty())
                && value.as_str().is_some_and(|token| !token.trim().is_empty())
        })
        .map(|(key, _)| key.as_str())
        .collect();
    let key = match config.get("lastLoggedInUser") {
        Some(user) if !user.is_null() => format!(
            "{}:{}",
            user.get("host")?.as_str()?,
            user.get("login")?.as_str()?
        ),
        _ if valid.len() == 1 => valid[0].to_owned(),
        _ => return None,
    };
    if !valid.contains(&key.as_str()) {
        return None;
    }
    super::copilot::login_from_config(&config, &key, &layout.credentials).ok()
}

fn has_active_credential(provider: Provider, layout: &Layout, login: &super::spec::Login) -> bool {
    let nonempty = |value: Option<&serde_json::Value>| {
        value
            .and_then(serde_json::Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
    };
    match provider {
        Provider::Claude | Provider::Codex => {
            let Ok(value) = serde_json::from_slice::<serde_json::Value>(&login.credentials) else {
                return false;
            };
            match provider {
                Provider::Claude => nonempty(value.pointer("/claudeAiOauth/accessToken")),
                Provider::Codex => nonempty(value.pointer("/tokens/access_token")),
                Provider::Copilot => unreachable!(),
            }
        }
        Provider::Copilot => {
            let Ok(raw) = std::fs::read_to_string(&layout.credentials) else {
                return false;
            };
            let Ok(config) = aifuel_providers::parse_copilot_config(&raw) else {
                return false;
            };
            let Some(tokens) = config
                .get("copilotTokens")
                .and_then(serde_json::Value::as_object)
            else {
                return false;
            };
            let valid: Vec<_> = tokens
                .iter()
                .filter(|(key, value)| {
                    key.rsplit_once(':').is_some_and(|(host, name)| {
                        !host.trim().is_empty() && !name.trim().is_empty()
                    }) && nonempty(Some(value))
                })
                .map(|(key, _)| key.as_str())
                .collect();
            let active = match config.get("lastLoggedInUser") {
                Some(user) if !user.is_null() => {
                    let host = user
                        .get("host")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("");
                    let name = user
                        .get("login")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("");
                    if host.trim().is_empty() || name.trim().is_empty() {
                        return false;
                    }
                    format!("{host}:{name}")
                }
                _ if valid.len() == 1 => valid[0].to_owned(),
                _ => return false,
            };
            valid.contains(&active.as_str()) && login.identity == active
        }
    }
}

/// Register a credential snapshot file (Codex `auth.json`, Claude
/// `.credentials.json`). The file is only read. A loose Claude credential
/// file carries no account record, so the account is named by asking the
/// OAuth profile endpoint.
pub fn import_file(
    store: &Store,
    provider: Provider,
    file: &Path,
    id: Option<&str>,
) -> Result<(Account, AddOutcome), String> {
    let spec = provider.spec();
    let login = match provider {
        Provider::Codex | Provider::Copilot => spec.read_login(&Layout {
            credentials: file.to_path_buf(),
            identity: file.to_path_buf(),
        })?,
        Provider::Claude => {
            let credentials = std::fs::read(file)
                .map_err(|error| format!("could not read {}: {error}", file.display()))?;
            let account = super::cli::runtime()?
                .block_on(super::quota::monitoring(store)?.claude_oauth_account(file))?;
            claude_login(credentials, Some(account), file)?
        }
    };
    let _lock = store.lock()?;
    store.add_login(provider, &login, id)
}

/// Sign a brand-new account in through the harness's own login flow, with the
/// harness pointed at a scratch profile, then register the result.
pub fn login_new(
    store: &Store,
    provider: Provider,
    id: Option<&str>,
) -> Result<(Account, AddOutcome), String> {
    let spec = provider.spec();
    let pending = store.profile_dir(provider, &format!(".pending-{}", std::process::id()));
    create_private_dir(&pending)?;
    let outcome = (|| {
        let (program, args) = spec
            .login_command
            .split_first()
            .expect("login command is never empty");
        let status = Command::new(program)
            .args(args)
            .env(spec.env_var, &pending)
            .status()
            .map_err(|error| format!("could not start {program}: {error}"))?;
        if !status.success() {
            return Err(format!(
                "{program} exited with {status}; nothing registered"
            ));
        }
        let login = spec
            .read_login(&spec.profile_layout(&pending))
            .map_err(|error| format!("{error}; the login did not complete"))?;
        let _lock = store.lock()?;
        store.add_login(provider, &login, id)
    })();
    let _ = std::fs::remove_dir_all(&pending);
    outcome
}

/// Symlink the default login's shared items into `profile` where absent, so
/// conversation history, settings and skills are common to every account.
pub fn link_shared(spec: &Spec, home: &Path, profile: &Path) -> Result<(), String> {
    let source_dir = spec.default_dir(home);
    let items: Vec<String> = match spec.shared {
        Shared::Only(items) => items.iter().map(|item| (*item).to_owned()).collect(),
        Shared::AllBut {
            private_prefix,
            create,
        } => {
            for item in create {
                create_private_dir(&source_dir.join(item))?;
            }
            std::fs::read_dir(&source_dir)
                .map_err(|error| format!("could not read {}: {error}", source_dir.display()))?
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| !name.starts_with(private_prefix))
                .collect()
        }
    };
    for item in &items {
        let source = source_dir.join(item);
        let link = profile.join(item);
        if link.symlink_metadata().is_ok() {
            continue;
        }
        if !source.exists() {
            // Create the directory items up front so the first conversation
            // lands in the shared location rather than in the profile.
            if is_directory_item(item) {
                create_private_dir(&source)?;
            } else {
                continue;
            }
        }
        symlink(&source, &link)?;
    }
    Ok(())
}

fn is_directory_item(item: &str) -> bool {
    !item.contains('.')
}

#[cfg(unix)]
fn symlink(source: &Path, link: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(source, link)
        .map_err(|error| format!("could not link {}: {error}", link.display()))
}

#[cfg(not(unix))]
fn symlink(_: &Path, _: &Path) -> Result<(), String> {
    Err("linking shared items is supported on Unix only".to_owned())
}

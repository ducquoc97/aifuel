//! The two supported harnesses, modeled as one table: where each keeps its
//! login, how an identity is read from it, and how it resumes a session.

use super::fsutil::{read_json, write_private};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Claude,
    Codex,
}

pub const PROVIDERS: [Provider; 2] = [Provider::Claude, Provider::Codex];

/// One harness's login, read out of its files.
#[derive(Debug, Clone)]
pub struct Login {
    /// Stable per-person identity used to recognize the same login again.
    pub identity: String,
    /// Human label, normally the email.
    pub label: String,
    /// The credential file, verbatim.
    pub credentials: Vec<u8>,
    /// Claude's `oauthAccount` record from `.claude.json`, which the CLI
    /// shows as the signed-in account.
    pub oauth_account: Option<Value>,
}

/// Where a login's files live. For Codex both paths are the same file.
pub struct Layout {
    pub credentials: PathBuf,
    pub identity: PathBuf,
}

pub struct Spec {
    pub provider: Provider,
    pub name: &'static str,
    pub env_var: &'static str,
    /// Command that signs a fresh profile in.
    pub login_command: &'static [&'static str],
    /// Whether a running session re-reads its credentials, so a switch takes
    /// effect without a restart (observed: Claude yes, Codex no).
    pub live_reload: bool,
    /// Arguments that reopen a conversation: the given session id, or the
    /// most recent one when None.
    pub resume_args: fn(Option<&str>) -> Vec<String>,
    /// The id of the newest conversation stored under a login directory that
    /// was written at or after `since`, when the harness exposes ids.
    pub find_session: fn(&Path, SystemTime) -> Option<String>,
    /// Items of the default login directory a profile shares by symlink, so
    /// conversations stay visible whichever account is signed in.
    pub shared_items: &'static [&'static str],
    default_dir: &'static str,
    read_login: fn(&Layout) -> Result<Login, String>,
    write_identity: fn(&Layout, &Login) -> Result<(), String>,
    default_layout: fn(&Path) -> Layout,
    profile_layout: fn(&Path) -> Layout,
}

static CLAUDE: Spec = Spec {
    provider: Provider::Claude,
    name: "Claude Code",
    env_var: "CLAUDE_CONFIG_DIR",
    login_command: &["claude"],
    live_reload: true,
    resume_args: |_| vec!["--continue".to_owned()],
    find_session: |_, _| None,
    shared_items: &[
        "settings.json",
        "CLAUDE.md",
        "skills",
        "commands",
        "agents",
        "projects",
        "history.jsonl",
    ],
    default_dir: ".claude",
    read_login: read_claude,
    write_identity: write_claude_identity,
    default_layout: |home| Layout {
        credentials: home.join(".claude/.credentials.json"),
        identity: home.join(".claude.json"),
    },
    profile_layout: |dir| Layout {
        credentials: dir.join(".credentials.json"),
        identity: dir.join(".claude.json"),
    },
};

static CODEX: Spec = Spec {
    provider: Provider::Codex,
    name: "Codex CLI",
    env_var: "CODEX_HOME",
    login_command: &["codex", "login"],
    live_reload: false,
    resume_args: |id| vec!["resume".to_owned(), id.unwrap_or("--last").to_owned()],
    find_session: newest_codex_session,
    shared_items: &["sessions", "config.toml", "AGENTS.md", "prompts", "skills"],
    default_dir: ".codex",
    read_login: read_codex,
    write_identity: |_, _| Ok(()),
    default_layout: |home| codex_layout(home.join(".codex/auth.json")),
    profile_layout: |dir| codex_layout(dir.join("auth.json")),
};

fn codex_layout(file: PathBuf) -> Layout {
    Layout {
        credentials: file.clone(),
        identity: file,
    }
}

impl Provider {
    pub fn spec(self) -> &'static Spec {
        match self {
            Self::Claude => &CLAUDE,
            Self::Codex => &CODEX,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        PROVIDERS
            .into_iter()
            .find(|provider| provider.as_str() == value)
            .ok_or_else(|| format!("unknown provider {value:?}; use claude or codex"))
    }
}

impl Spec {
    /// The harness's default login directory (`~/.claude`, `~/.codex`).
    pub fn default_dir(&self, home: &Path) -> PathBuf {
        home.join(self.default_dir)
    }

    pub fn default_layout(&self, home: &Path) -> Layout {
        (self.default_layout)(home)
    }

    pub fn profile_layout(&self, dir: &Path) -> Layout {
        (self.profile_layout)(dir)
    }

    pub fn read_login(&self, layout: &Layout) -> Result<Login, String> {
        (self.read_login)(layout)
    }

    /// Write the login's credential file and identity record into `layout`.
    pub fn write_login(&self, layout: &Layout, login: &Login) -> Result<(), String> {
        write_private(&layout.credentials, &login.credentials)?;
        (self.write_identity)(layout, login)
    }
}

fn read_claude(layout: &Layout) -> Result<Login, String> {
    let credentials = std::fs::read(&layout.credentials)
        .map_err(|error| format!("could not read {}: {error}", layout.credentials.display()))?;
    let account = read_json(&layout.identity)
        .ok()
        .and_then(|config| config.get("oauthAccount").cloned());
    claude_login(credentials, account, &layout.credentials)
}

/// A Claude login from its credential file bytes and, when known, the
/// `oauthAccount` record naming it. `origin` only labels errors.
pub fn claude_login(
    credentials: Vec<u8>,
    account: Option<Value>,
    origin: &Path,
) -> Result<Login, String> {
    let parsed: Value = serde_json::from_slice(&credentials)
        .map_err(|error| format!("{} is not valid JSON: {error}", origin.display()))?;
    let oauth = parsed
        .get("claudeAiOauth")
        .ok_or_else(|| format!("{} has no claudeAiOauth login", origin.display()))?;
    let text = |value: Option<&Value>, key: &str| {
        value
            .and_then(|object| object.get(key))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let identity = text(account.as_ref(), "accountUuid")
        .or_else(|| text(Some(oauth), "accountUuid"))
        .ok_or_else(|| {
            "cannot identify the Claude login: no accountUuid in oauthAccount; sign in with `claude` first"
                .to_owned()
        })?;
    let label = text(account.as_ref(), "emailAddress").unwrap_or_else(|| identity.clone());
    Ok(Login {
        identity,
        label,
        credentials,
        oauth_account: account,
    })
}

/// Patch only `oauthAccount`: Claude rewrites the rest of `.claude.json`
/// constantly, so everything else is carried over untouched.
fn write_claude_identity(layout: &Layout, login: &Login) -> Result<(), String> {
    let Some(account) = &login.oauth_account else {
        return Ok(());
    };
    let mut config = if layout.identity.exists() {
        read_json(&layout.identity)?
    } else {
        // A fresh profile skips Claude's first-run onboarding.
        json!({ "hasCompletedOnboarding": true })
    };
    config
        .as_object_mut()
        .ok_or_else(|| format!("{} is not a JSON object", layout.identity.display()))?
        .insert("oauthAccount".to_owned(), account.clone());
    let bytes = serde_json::to_vec_pretty(&config).map_err(|error| error.to_string())?;
    write_private(&layout.identity, &bytes)
}

fn read_codex(layout: &Layout) -> Result<Login, String> {
    let credentials = std::fs::read(&layout.credentials)
        .map_err(|error| format!("could not read {}: {error}", layout.credentials.display()))?;
    let parsed: Value = serde_json::from_slice(&credentials).map_err(|error| {
        format!(
            "{} is not valid JSON: {error}",
            layout.credentials.display()
        )
    })?;
    let tokens = parsed
        .get("tokens")
        .filter(|tokens| tokens.is_object())
        .ok_or_else(|| {
            format!(
                "{} has no ChatGPT login tokens (API-key logins are not managed as accounts)",
                layout.credentials.display()
            )
        })?;
    let claims = tokens
        .get("id_token")
        .and_then(Value::as_str)
        .and_then(jwt_claims);
    let claim = |key: &str| {
        claims
            .as_ref()
            .and_then(|claims| claims.get(key))
            .and_then(Value::as_str)
    };
    let account_id = tokens.get("account_id").and_then(Value::as_str);
    // The workspace id alone is shared by every member of a team plan, so
    // the user id distinguishes people inside it.
    let identity = match (claim("sub"), account_id) {
        (Some(sub), Some(account)) => format!("{sub}:{account}"),
        (Some(only), None) | (None, Some(only)) => only.to_owned(),
        (None, None) => {
            return Err(format!(
                "cannot identify the Codex login in {}: no account_id or id_token",
                layout.credentials.display()
            ));
        }
    };
    let label = claim("email").unwrap_or(&identity).to_owned();
    Ok(Login {
        identity,
        label,
        credentials,
        oauth_account: None,
    })
}

fn jwt_claims(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).ok()?).ok()
}

/// Codex stores each conversation as `sessions/Y/M/D/rollout-<time>-<uuid>.jsonl`.
pub(super) fn newest_codex_session(dir: &Path, since: SystemTime) -> Option<String> {
    let mut newest: Option<(SystemTime, String)> = None;
    let mut pending = vec![dir.join("sessions")];
    while let Some(current) = pending.pop() {
        for entry in std::fs::read_dir(&current).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            let name = path.file_stem()?.to_str()?.to_owned();
            let modified = entry.metadata().ok()?.modified().ok()?;
            // The uuid is the last 36 characters of `rollout-<time>-<uuid>`.
            if name.starts_with("rollout-")
                && name.len() > 36
                && modified >= since
                && newest.as_ref().is_none_or(|(best, _)| modified > *best)
            {
                newest = Some((modified, name[name.len() - 36..].to_owned()));
            }
        }
    }
    newest.map(|(_, id)| id)
}

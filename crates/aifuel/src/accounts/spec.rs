//! The supported harnesses, modeled as one table: where each keeps its
//! login, how an identity is read from it, and how it resumes a session.

use super::fsutil::{process_tree, read_json, write_private};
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
    Copilot,
}

pub const PROVIDERS: [Provider; 3] = [Provider::Claude, Provider::Codex, Provider::Copilot];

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

pub enum Shared {
    /// These items only; missing directory items (no `.`) are created first.
    Only(&'static [&'static str]),
    /// Every entry except those whose name starts with `private_prefix`;
    /// `create` makes sure these directories exist in the default login first.
    AllBut {
        private_prefix: &'static str,
        create: &'static [&'static str],
    },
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
    /// Options taking a separate value, so a relaunch can keep the original
    /// command's leading options; None relaunches with the resume arguments
    /// alone.
    pub value_options: Option<&'static [&'static str]>,
    /// The conversation a running harness process (or its descendants) is
    /// writing, when the harness exposes ids. Several sessions share one
    /// conversation store, so only the process itself tells them apart.
    pub open_session: fn(u32) -> Option<String>,
    /// What of the default login directory a run shares by symlink, so
    /// conversations stay visible whichever account is signed in.
    pub shared: Shared,
    default_dir: &'static str,
    read_login: fn(&Layout) -> Result<Login, String>,
    write_login: fn(&Layout, &Login) -> Result<(), String>,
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
    value_options: None,
    open_session: |_| None,
    shared: Shared::Only(&[
        "settings.json",
        "CLAUDE.md",
        "skills",
        "commands",
        "agents",
        "projects",
        "history.jsonl",
    ]),
    default_dir: ".claude",
    read_login: read_claude,
    write_login: write_claude_login,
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
    login_command: &["codex", "login", "--device-auth"],
    live_reload: false,
    resume_args: |id| vec!["resume".to_owned(), id.unwrap_or("--last").to_owned()],
    // From `codex --help` (0.174).
    value_options: Some(&[
        "-c",
        "--config",
        "--enable",
        "--disable",
        "--env",
        "--remote",
        "--remote-auth-token-env",
        "-i",
        "--image",
        "-m",
        "--model",
        "--local-provider",
        "-p",
        "--profile",
        "-s",
        "--sandbox",
        "-C",
        "--cd",
        "--add-dir",
        "-a",
        "--ask-for-approval",
    ]),
    open_session: codex_open_session,
    // Codex keeps its thread index and state databases beside the sessions
    // and backfills them from scratch in an empty home, so share it all.
    shared: Shared::AllBut {
        private_prefix: "auth",
        create: &["sessions"],
    },
    default_dir: ".codex",
    read_login: read_codex,
    write_login: |layout, login| write_private(&layout.credentials, &login.credentials),
    default_layout: |home| codex_layout(home.join(".codex/auth.json")),
    profile_layout: |dir| codex_layout(dir.join("auth.json")),
};

static COPILOT: Spec = Spec {
    provider: Provider::Copilot,
    name: "GitHub Copilot",
    env_var: "COPILOT_HOME",
    login_command: &["copilot", "login"],
    // Not observed: treat a switch as needing a restart.
    live_reload: false,
    resume_args: |id| match id {
        Some(id) => vec![format!("--resume={id}")],
        None => vec!["--continue".to_owned()],
    },
    value_options: None,
    open_session: |_| None,
    shared: Shared::Only(&[
        "settings.json",
        "mcp-config.json",
        "AGENTS.md",
        "hooks",
        "installed-plugins",
        "session-state",
        "session-store.db",
    ]),
    default_dir: ".copilot",
    read_login: super::copilot::read_login,
    write_login: super::copilot::write_login,
    default_layout: |home| copilot_layout(home.join(".copilot/config.json")),
    profile_layout: |dir| copilot_layout(dir.join("config.json")),
};

fn copilot_layout(file: PathBuf) -> Layout {
    Layout {
        credentials: file.clone(),
        identity: file,
    }
}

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
            Self::Copilot => &COPILOT,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Copilot => "copilot",
        }
    }

    /// Case-insensitive; also accepts the vendor and product names people
    /// reach for (anthropic, claude-code, openai, github-copilot, ...).
    pub fn parse(value: &str) -> Result<Self, String> {
        let key = value.trim().to_ascii_lowercase();
        let by_alias = match key.as_str() {
            "anthropic" | "claude-code" | "claudecode" => Some(Self::Claude),
            "openai" | "chatgpt" | "codex-cli" => Some(Self::Codex),
            "github" | "github-copilot" | "gh-copilot" => Some(Self::Copilot),
            _ => None,
        };
        PROVIDERS
            .into_iter()
            .find(|provider| provider.as_str() == key)
            .or(by_alias)
            .ok_or_else(|| {
                let hint = super::resolve::closest(&key, PROVIDERS.map(Self::as_str))
                    .map_or(String::new(), |near| format!("; did you mean {near:?}?"));
                format!("unknown provider {value:?}{hint}\nvalid providers: claude|codex|copilot")
            })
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
        (self.write_login)(layout, login)
    }
}

fn read_claude(layout: &Layout) -> Result<Login, String> {
    check_claude_write(layout)?;
    let credentials = std::fs::read(&layout.credentials)
        .map_err(|error| format!("could not read {}: {error}", layout.credentials.display()))?;
    let account = read_json(&layout.identity)
        .ok()
        .and_then(|config| config.get("oauthAccount").cloned());
    claude_login(credentials, account, &layout.credentials)
}

fn claude_write_marker(layout: &Layout) -> PathBuf {
    layout.credentials.with_extension("json.aifuel-pending")
}

pub(super) fn claude_write_pending(layout: &Layout) -> Result<bool, String> {
    let marker = claude_write_marker(layout);
    match std::fs::symlink_metadata(&marker) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("could not check {}: {error}", marker.display())),
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct ClaudeWriteJournal {
    #[serde(deserialize_with = "required_optional_bytes")]
    old_identity: Option<Vec<u8>>,
    #[serde(deserialize_with = "required_optional_bytes")]
    old_credentials: Option<Vec<u8>>,
    new_identity: Vec<u8>,
    new_credentials: Vec<u8>,
}

fn required_optional_bytes<'de, D>(deserializer: D) -> Result<Option<Vec<u8>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<Vec<u8>>::deserialize(deserializer)
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("could not read {}: {error}", path.display())),
    }
}

/// Refuse to infer identity from a potentially interrupted account write.
pub(super) fn recover_claude_write(layout: &Layout) -> Result<(), String> {
    let marker = claude_write_marker(layout);
    if claude_write_pending(layout)? {
        return Err(format!(
            "cannot recover interrupted Claude account write automatically; stop Claude and all other writers, then run `aifuel account repair-claude --help`. The private journal is at {}",
            marker.display()
        ));
    }
    Ok(())
}

pub(super) enum RepairChoice {
    Old,
    New,
}

/// Caller holds the account lock and has stopped Claude and all other writers.
pub(super) fn repair_claude_write(layout: &Layout, choice: RepairChoice) -> Result<(), String> {
    let marker = claude_write_marker(layout);
    fn read_repair_file(path: &Path) -> Result<Option<Vec<u8>>, String> {
        match std::fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
                Err(format!("{} is not a regular file; journal preserved", path.display()))
            }
            Ok(_) => read_optional(path),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("could not inspect {}: {error}", path.display())),
        }
    }
    let bytes = read_repair_file(&marker)?
        .ok_or_else(|| format!("no pending Claude journal at {}", marker.display()))?;
    let journal: ClaudeWriteJournal = serde_json::from_slice(&bytes).map_err(|_| {
        format!(
            "invalid private journal at {}; preserve it for manual recovery",
            marker.display()
        )
    })?;
    let current_identity = read_repair_file(&layout.identity)?;
    let current_credentials = read_repair_file(&layout.credentials)?;
    if (current_identity != journal.old_identity
        && current_identity.as_ref() != Some(&journal.new_identity))
        || (current_credentials != journal.old_credentials
            && current_credentials.as_ref() != Some(&journal.new_credentials))
    {
        return Err(format!(
            "Claude files changed outside this journal; no files changed. Preserve {} for manual recovery",
            marker.display()
        ));
    }
    let (identity, credentials) = match choice {
        RepairChoice::Old => (journal.old_identity, journal.old_credentials),
        RepairChoice::New => (Some(journal.new_identity), Some(journal.new_credentials)),
    };
    let account = match &identity {
        Some(bytes) => {
            let config: Value = serde_json::from_slice(bytes)
                .map_err(|_| "chosen Claude identity metadata is invalid; journal preserved")?;
            if !config.is_object() {
                return Err("chosen Claude identity metadata is invalid; journal preserved".to_owned());
            }
            config.get("oauthAccount").cloned()
        }
        None => None,
    };
    if let Some(credentials) = &credentials {
        let parsed: Value = serde_json::from_slice(credentials)
            .map_err(|_| "chosen Claude credential is invalid; journal preserved")?;
        let oauth = parsed.get("claudeAiOauth").and_then(Value::as_object)
            .ok_or("chosen Claude credential is invalid; journal preserved")?;
        if !["accessToken", "refreshToken"].iter().any(|key| oauth.get(*key).and_then(Value::as_str).is_some_and(|v| !v.trim().is_empty())) {
            return Err("chosen Claude credential has no usable token; journal preserved".to_owned());
        }
        claude_login(credentials.clone(), account, &layout.credentials)
            .map_err(|_| "chosen Claude login is invalid; journal preserved")?;
    }
    fn install(
        path: &Path,
        before: &Option<Vec<u8>>,
        chosen: &Option<Vec<u8>>,
    ) -> Result<(), String> {
        if before == chosen {
            return Ok(());
        }
        if read_repair_file(path)? != *before {
            return Err(format!(
                "{} changed while repairing; journal preserved",
                path.display()
            ));
        }
        match chosen {
            Some(bytes) => write_private(path, bytes),
            None => match std::fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(format!(
                    "could not remove {}: {error}; journal preserved",
                    path.display()
                )),
            },
        }
    }
    install(&layout.identity, &current_identity, &identity)?;
    install(&layout.credentials, &current_credentials, &credentials)?;
    if read_repair_file(&layout.identity)? != identity
        || read_repair_file(&layout.credentials)? != credentials
    {
        return Err("Claude files changed while repairing; journal preserved".to_owned());
    }
    std::fs::remove_file(&marker)
        .map_err(|error| format!("could not clear {}: {error}", marker.display()))
}

fn check_claude_write(layout: &Layout) -> Result<(), String> {
    recover_claude_write(layout)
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
            .filter(|value| !value.trim().is_empty())
            .map(str::to_owned)
    };
    if let (Some(metadata_id), Some(token_id)) = (
        text(account.as_ref(), "accountUuid"),
        text(Some(oauth), "accountUuid"),
    ) && metadata_id != token_id
    {
        return Err(
            "Claude account metadata does not match the active login credential".to_owned(),
        );
    }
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
fn write_claude_login(layout: &Layout, login: &Login) -> Result<(), String> {
    check_claude_write(layout)?;
    if login.oauth_account.is_none() && !layout.identity.exists() {
        return write_private(&layout.credentials, &login.credentials);
    }
    let previous = match std::fs::read(&layout.identity) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(format!(
                "could not read {}: {error}",
                layout.identity.display()
            ));
        }
    };
    let mut config: Value = match &previous {
        Some(bytes) => serde_json::from_slice(bytes)
            .map_err(|error| format!("{} is not valid JSON: {error}", layout.identity.display()))?,
        None => json!({ "hasCompletedOnboarding": true }),
    };
    let object = config
        .as_object_mut()
        .ok_or_else(|| format!("{} is not a JSON object", layout.identity.display()))?;
    if let Some(account) = &login.oauth_account {
        object.insert("oauthAccount".to_owned(), account.clone());
    } else {
        object.remove("oauthAccount");
    }
    let bytes = serde_json::to_vec_pretty(&config).map_err(|error| error.to_string())?;
    let marker = claude_write_marker(layout);
    let journal = ClaudeWriteJournal {
        old_identity: previous.clone(),
        old_credentials: read_optional(&layout.credentials)?,
        new_identity: bytes.clone(),
        new_credentials: login.credentials.clone(),
    };
    let journal_bytes = serde_json::to_vec(&journal).map_err(|error| error.to_string())?;
    write_private(&marker, &journal_bytes)?;
    if let Err(error) = write_private(&layout.identity, &bytes) {
        let _ = std::fs::remove_file(&marker);
        return Err(error);
    }
    if let Err(error) = write_private(&layout.credentials, &login.credentials) {
        let restore = match previous {
            Some(previous) => write_private(&layout.identity, &previous),
            None => std::fs::remove_file(&layout.identity).map_err(|error| error.to_string()),
        };
        return match restore {
            Ok(()) => {
                let _ = std::fs::remove_file(&marker);
                Err(error)
            }
            Err(restore_error) => Err(format!(
                "{error}; could not restore {}: {restore_error}",
                layout.identity.display()
            )),
        };
    }
    std::fs::remove_file(&marker)
        .map_err(|error| format!("could not clear {}: {error}", marker.display()))?;
    Ok(())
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
    if parsed
        .get("auth_mode")
        .is_some_and(|mode| !mode.is_null() && mode.as_str() != Some("chatgpt"))
        || parsed
            .get("OPENAI_API_KEY")
            .is_some_and(|key| !key.is_null())
    {
        return Err(format!(
            "{} is not an unambiguous ChatGPT login",
            layout.credentials.display()
        ));
    }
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
            .filter(|value| !value.trim().is_empty())
    };
    let account_id = tokens
        .get("account_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());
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
/// The root session id of the newest rollout file `pid` or a descendant has
/// open for writing. Codex appends to its own threads' rollouts while it runs
/// (other sessions' rollouts it opens read-only), and every rollout, subagent
/// threads included, names its root `session_id`.
fn codex_open_session(pid: u32) -> Option<String> {
    let mut newest: Option<(SystemTime, PathBuf)> = None;
    for process in process_tree(pid) {
        let fds = std::fs::read_dir(format!("/proc/{process}/fd"))
            .into_iter()
            .flatten();
        // The access mode is the low two bits of the octal `flags:` line.
        let writable = |fd: &std::fs::DirEntry| {
            let info = format!(
                "/proc/{process}/fdinfo/{}",
                fd.file_name().to_string_lossy()
            );
            std::fs::read_to_string(info)
                .ok()
                .and_then(|info| {
                    let flags = info.lines().find_map(|line| line.strip_prefix("flags:"))?;
                    u32::from_str_radix(flags.trim(), 8).ok()
                })
                .is_some_and(|flags| flags & 0o3 != 0)
        };
        for target in fds
            .flatten()
            .filter(writable)
            .filter_map(|fd| std::fs::read_link(fd.path()).ok())
        {
            let is_rollout = target
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("rollout-") && name.ends_with(".jsonl"));
            let Some(modified) = is_rollout
                .then(|| std::fs::metadata(&target).and_then(|m| m.modified()).ok())
                .flatten()
            else {
                continue;
            };
            if newest.as_ref().is_none_or(|(best, _)| modified > *best) {
                newest = Some((modified, target));
            }
        }
    }
    let file = std::fs::File::open(newest?.1).ok()?;
    let mut first = String::new();
    std::io::BufRead::read_line(&mut std::io::BufReader::new(file), &mut first).ok()?;
    let meta: Value = serde_json::from_str(&first).ok()?;
    let payload = &meta["payload"];
    payload["session_id"]
        .as_str()
        .or(payload["id"].as_str())
        .map(str::to_owned)
}

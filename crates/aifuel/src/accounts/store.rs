//! Account registry: the index file plus one profile directory per account.
//!
//! Layout under the AI Fuel config directory:
//!   accounts.json                      index (no credentials)
//!   accounts/<provider>/<id>/          profile directory, used directly as
//!                                      CLAUDE_CONFIG_DIR / CODEX_HOME
//! The active account is never stored: it is whichever account's identity
//! matches the harness's current default login.

use super::fsutil::{create_private_dir, write_private};
use super::spec::{Login, Provider};
use fs4::{FileExt, TryLockError};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const SCHEMA_VERSION: u32 = 1;
const LOCK_WAIT: Duration = Duration::from_secs(10);
const LOCK_STALE: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub provider: Provider,
    pub id: String,
    pub label: String,
    pub identity: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub auto_threshold_percent: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_threshold_percent: 90.0,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Index {
    pub schema_version: u32,
    pub accounts: Vec<Account>,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    dismissed: Vec<Dismissed>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Dismissed {
    provider: Provider,
    identity: String,
}

impl Default for Index {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            accounts: Vec::new(),
            settings: Settings::default(),
            dismissed: Vec::new(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum AddOutcome {
    Added,
    Refreshed,
}

/// What the provider's default login is, relative to the saved accounts.
#[derive(Debug, PartialEq)]
pub enum Active {
    Saved(Account),
    /// Signed in, but under no saved account; holds the login's label.
    Unsaved(String),
    SignedOut,
}

pub struct Store {
    pub(super) home: PathBuf,
    pub(super) config_dir: PathBuf,
}

/// Holds the accounts lock; released on drop.
pub struct LockGuard {
    file: fs::File,
    sentinel: PathBuf,
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.sentinel);
        let _ = FileExt::unlock(&self.file);
    }
}

impl Store {
    pub fn new(home: PathBuf, config_dir: PathBuf) -> Self {
        Self { home, config_dir }
    }

    pub fn from_environment() -> Result<Self, String> {
        Ok(Self::new(
            crate::user_home_dir()?,
            crate::aifuel_config_dir()?,
        ))
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn index_path(&self) -> PathBuf {
        self.config_dir.join("accounts.json")
    }

    pub fn profile_dir(&self, provider: Provider, id: &str) -> PathBuf {
        self.config_dir
            .join("accounts")
            .join(provider.as_str())
            .join(id)
    }

    /// Scratch login directory for one supervised `account run`.
    pub(super) fn run_dir(&self, provider: Provider) -> PathBuf {
        self.config_dir.join("accounts/runs").join(format!(
            "{}-{}",
            provider.as_str(),
            std::process::id()
        ))
    }

    pub(super) fn backup_dir(&self) -> PathBuf {
        self.config_dir.join("accounts/backups")
    }

    /// Serialize every mutation across CLI, auto-switcher and dashboard.
    pub fn lock(&self) -> Result<LockGuard, String> {
        self.lock_within(LOCK_WAIT)?.ok_or_else(|| {
            format!(
                "another aifuel account operation holds {}; retry shortly",
                self.lock_path().display()
            )
        })
    }

    fn lock_path(&self) -> PathBuf {
        self.config_dir.join("accounts/.lock")
    }

    /// Like `lock`, but `None` when another operation still holds it after
    /// `wait`. Read paths use a zero wait so they never stall behind one.
    pub fn lock_within(&self, wait: Duration) -> Result<Option<LockGuard>, String> {
        let dir = self.config_dir.join("accounts");
        create_private_dir(&dir)?;
        let path = dir.join(".lock");
        let advisory_path = dir.join(".lock-advisory");
        let mut options = fs::OpenOptions::new();
        options.read(true).write(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options
            .open(&advisory_path)
            .map_err(|error| format!("could not lock {}: {error}", advisory_path.display()))?;
        let started = Instant::now();
        loop {
            match FileExt::try_lock(&file) {
                Ok(()) => break,
                Err(TryLockError::WouldBlock) if started.elapsed() >= wait => return Ok(None),
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(100)),
                Err(TryLockError::Error(error)) => {
                    return Err(format!(
                        "could not lock {}: {error}",
                        advisory_path.display()
                    ));
                }
            }
        }
        loop {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => {
                    return Ok(Some(LockGuard {
                        file,
                        sentinel: path,
                    }));
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    let stale = fs::metadata(&path)
                        .and_then(|meta| meta.modified())
                        .ok()
                        .and_then(|time| time.elapsed().ok())
                        .is_some_and(|age| age > LOCK_STALE);
                    if stale {
                        match fs::remove_file(&path) {
                            Ok(()) => continue,
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                            Err(error) => {
                                return Err(format!(
                                    "could not remove stale lock {}: {error}",
                                    path.display()
                                ));
                            }
                        }
                    }
                    if started.elapsed() >= wait {
                        return Ok(None);
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(error) => return Err(format!("could not lock {}: {error}", path.display())),
            }
        }
    }

    pub fn load(&self) -> Result<Index, String> {
        let path = self.index_path();
        match fs::read_to_string(&path) {
            Ok(text) => {
                let index: Index = serde_json::from_str(&text)
                    .map_err(|error| format!("{} is invalid: {error}", path.display()))?;
                if index.schema_version != SCHEMA_VERSION {
                    return Err(format!(
                        "{} has unsupported schema_version {}",
                        path.display(),
                        index.schema_version
                    ));
                }
                Ok(index)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Index::default()),
            Err(error) => Err(format!("could not read {}: {error}", path.display())),
        }
    }

    pub(super) fn save(&self, index: &Index) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(index).map_err(|error| error.to_string())?;
        write_private(&self.index_path(), &bytes)
    }

    pub fn find(&self, provider: Provider, id: &str) -> Result<Account, String> {
        self.resolve(Some(provider), id)
    }

    /// The registered account matching the provider's current default login,
    /// or None when the default login is absent or not registered.
    pub fn active(&self, provider: Provider) -> Result<Option<Account>, String> {
        let spec = provider.spec();
        let Ok(login) = spec.read_login(&spec.default_layout(&self.home)) else {
            return Ok(None);
        };
        Ok(self
            .load()?
            .accounts
            .into_iter()
            .find(|account| account.provider == provider && account.identity == login.identity))
    }

    pub fn active_state(&self, provider: Provider) -> Result<Active, String> {
        let spec = provider.spec();
        if provider == Provider::Claude
            && super::spec::claude_write_pending(&spec.default_layout(&self.home))?
        {
            return Err("an interrupted Claude account write requires recovery; stop Claude and all other writers, then run `aifuel account repair-claude --help`".to_owned());
        }
        let Ok(login) = spec.read_login(&spec.default_layout(&self.home)) else {
            return Ok(Active::SignedOut);
        };
        Ok(self
            .load()?
            .accounts
            .into_iter()
            .find(|account| account.provider == provider && account.identity == login.identity)
            .map_or(Active::Unsaved(login.label), Active::Saved))
    }

    pub fn read_profile(&self, account: &Account) -> Result<Login, String> {
        let spec = account.provider.spec();
        spec.read_login(&spec.profile_layout(&self.profile_dir(account.provider, &account.id)))
    }

    pub(super) fn is_dismissed(&self, provider: Provider, identity: &str) -> Result<bool, String> {
        Ok(self
            .dismissed()?
            .iter()
            .any(|entry| entry.provider == provider && entry.identity == identity))
    }

    fn dismissed(&self) -> Result<Vec<Dismissed>, String> {
        let path = self.config_dir.join("accounts/dismissed.json");
        match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|error| format!("{} is invalid: {error}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(self.load()?.dismissed)
            }
            Err(error) => Err(format!("could not read {}: {error}", path.display())),
        }
    }

    fn save_dismissed(&self, dismissed: &[Dismissed]) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(dismissed).map_err(|error| error.to_string())?;
        write_private(&self.config_dir.join("accounts/dismissed.json"), &bytes)
    }

    /// Register `login`, or refresh the stored snapshot when the same
    /// identity is already registered. The caller holds the lock.
    pub fn add_login(
        &self,
        provider: Provider,
        login: &Login,
        requested_id: Option<&str>,
    ) -> Result<(Account, AddOutcome), String> {
        let mut index = self.load()?;
        let mut dismissed = self.dismissed()?;
        self.save_dismissed(&dismissed)?;
        dismissed.retain(|entry| entry.provider != provider || entry.identity != login.identity);
        index.dismissed.clear();
        let existing = index
            .accounts
            .iter()
            .position(|account| account.provider == provider && account.identity == login.identity);
        let (account, outcome) = match existing {
            Some(position) => {
                if let Some(id) = requested_id
                    && id != index.accounts[position].id
                {
                    return Err(format!(
                        "this login is already registered as {:?}; omit --id to refresh it",
                        index.accounts[position].id
                    ));
                }
                index.accounts[position].label = login.label.clone();
                (index.accounts[position].clone(), AddOutcome::Refreshed)
            }
            None => {
                let id = match requested_id {
                    Some(id) => validate_id(id)?,
                    None => unique_id(self, &index, provider, &login.label)?,
                };
                if index
                    .accounts
                    .iter()
                    .any(|account| account.provider == provider && account.id == id)
                {
                    return Err(format!(
                        "{} account id {id:?} is already in use",
                        provider.as_str()
                    ));
                }
                let profile = self.profile_dir(provider, &id);
                match std::fs::symlink_metadata(&profile) {
                    Ok(_) => {
                        return Err(format!(
                            "account profile {} already exists but is not registered",
                            profile.display()
                        ));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => {
                        return Err(format!(
                            "cannot check account profile {}: {error}",
                            profile.display()
                        ));
                    }
                }
                let account = Account {
                    provider,
                    id,
                    label: login.label.clone(),
                    identity: login.identity.clone(),
                };
                index.accounts.push(account.clone());
                (account, AddOutcome::Added)
            }
        };
        self.write_profile(&account, login)?;
        self.save(&index)?;
        self.save_dismissed(&dismissed)?;
        Ok((account, outcome))
    }

    pub fn write_profile(&self, account: &Account, login: &Login) -> Result<(), String> {
        let spec = account.provider.spec();
        let dir = self.profile_dir(account.provider, &account.id);
        create_private_dir(&dir)?;
        if account.provider == Provider::Claude {
            super::spec::recover_claude_write(&spec.profile_layout(&dir))?;
        }
        spec.write_login(&spec.profile_layout(&dir), login)
    }

    /// Delete the account and its profile directory. Shared items are
    /// symlinks, so the harness's real data is never touched.
    pub fn remove(&self, provider: Provider, id: &str) -> Result<Account, String> {
        let id = self.find(provider, id)?.id;
        let mut index = self.load()?;
        let position = index
            .accounts
            .iter()
            .position(|account| account.provider == provider && account.id == id)
            .expect("found account is in the index");
        let account = index.accounts.remove(position);
        let mut dismissed = self.dismissed()?;
        if !dismissed
            .iter()
            .any(|entry| entry.provider == provider && entry.identity == account.identity)
        {
            dismissed.push(Dismissed {
                provider,
                identity: account.identity.clone(),
            });
        }
        self.save_dismissed(&dismissed)?;
        index.dismissed.clear();
        self.save(&index)?;
        let dir = self.profile_dir(provider, &id);
        if dir.exists() {
            fs::remove_dir_all(&dir)
                .map_err(|error| format!("could not remove {}: {error}", dir.display()))?;
        }
        Ok(account)
    }
}

pub fn validate_id(id: &str) -> Result<String, String> {
    let valid = !id.is_empty()
        && id.len() <= 32
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if valid {
        Ok(id.to_owned())
    } else {
        Err(format!(
            "invalid account id {id:?}: use 1-32 lowercase letters, digits, '-' or '_'"
        ))
    }
}

fn slug(text: &str, max: usize) -> String {
    text.to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .chars()
        .take(max)
        .collect::<String>()
        .trim_matches('-')
        .to_owned()
}

/// A readable id from the email: the part before `@`, then (on a clash)
/// `name-company`, then a counter.
fn unique_id(
    store: &Store,
    index: &Index,
    provider: Provider,
    label: &str,
) -> Result<String, String> {
    let (local, domain) = label.split_once('@').unwrap_or((label, ""));
    let base = match slug(local, 24) {
        base if base.is_empty() => "account".to_owned(),
        base => base,
    };
    let taken = |id: &str| -> Result<bool, String> {
        if index
            .accounts
            .iter()
            .any(|account| account.provider == provider && account.id == id)
        {
            return Ok(true);
        }
        let profile = store.profile_dir(provider, id);
        match std::fs::symlink_metadata(&profile) {
            Ok(_) => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(format!(
                "cannot check account profile {}: {error}",
                profile.display()
            )),
        }
    };
    if !taken(&base)? {
        return Ok(base);
    }
    let company = slug(domain.split('.').next().unwrap_or(""), 15);
    if !company.is_empty() {
        let candidate = format!("{}-{company}", slug(&base, 16));
        if !taken(&candidate)? {
            return Ok(candidate);
        }
    }
    for n in 2.. {
        let candidate = format!("{base}-{n}");
        if !taken(&candidate)? {
            return Ok(candidate);
        }
    }
    unreachable!("an unbounded range yields a free id")
}

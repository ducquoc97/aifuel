//! `aifuel account run`: run a harness on one account without touching the
//! default login, and keep the same conversation going when that account
//! runs out of quota.
//!
//! The harness gets its own scratch login directory (CLAUDE_CONFIG_DIR /
//! CODEX_HOME) seeded from the account's profile. Claude remains on its
//! selected account. Codex may stop and relaunch on the next account with
//! the harness's own resume command. Conversation stores are symlinked to the
//! default login's, so they stay visible whichever account runs them.

use super::cli::{next_value, runtime};
use super::fsutil::{create_private_dir, is_running, process_tree};
use super::ops::link_shared;
use super::quota::{candidates, collect_usage, collect_views, monitoring, pick_best, tightest};
use super::spec::{Provider, Spec};
use super::store::{Account, Store};
use aifuel_providers::ProviderMonitoring;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::{Child, Command};

/// A process signal that interrupts or ends a watched session.
#[derive(Clone, Copy)]
enum Interruption {
    Interrupt,
    Terminate,
    Hangup,
}

/// Waits for one [`Interruption`]. `aifuel account run` supervises a child
/// with Unix process groups and signals, so it only runs on Unix; on other
/// platforms `command` stops before any of this is used and the type only keeps
/// the module compiling.
#[cfg(unix)]
struct Interrupts(tokio::signal::unix::Signal);

#[cfg(unix)]
impl Interrupts {
    fn new(kind: Interruption) -> Result<Self, String> {
        use tokio::signal::unix::{SignalKind, signal};
        let kind = match kind {
            Interruption::Interrupt => SignalKind::interrupt(),
            Interruption::Terminate => SignalKind::terminate(),
            Interruption::Hangup => SignalKind::hangup(),
        };
        signal(kind).map(Self).map_err(|error| error.to_string())
    }

    async fn recv(&mut self) {
        self.0.recv().await;
    }
}

#[cfg(not(unix))]
struct Interrupts;

#[cfg(not(unix))]
impl Interrupts {
    fn new(_kind: Interruption) -> Result<Self, String> {
        Ok(Self)
    }

    async fn recv(&mut self) {
        std::future::pending::<()>().await
    }
}

/// Percent remaining at or below which a quota window counts as exhausted.
const EXHAUSTED_REMAINING: f64 = 0.5;
/// Give up relaunching after this many consecutive quota exhaustions.
const MAX_RELAUNCHES: u32 = 5;
const TERMINATE_GRACE: Duration = Duration::from_secs(5);
const SESSION_PROBE: Duration = Duration::from_secs(2);
const SESSION_IS_DEFAULT: &str = "the session account is now the default login; stop the default session before reconciling these credentials";

pub(super) struct Request {
    id: Option<String>,
    provider: Option<Provider>,
    threshold: Option<f64>,
    interval: Duration,
    command: Vec<String>,
}

enum Watch {
    Exited(u8),
    LimitReached,
}

pub fn command(args: &[String]) -> Result<u8, String> {
    if cfg!(not(unix)) {
        return Err(
            "`aifuel account run` is not supported on Windows yet. Switch accounts with `aifuel account switch` and restart your agent."
                .into(),
        );
    }
    let request = parse(args)?;
    let store = Store::from_environment()?;
    let runtime = runtime()?;
    let provider = match request.provider.or_else(|| provider_of(&request.command)) {
        Some(provider) => provider,
        None => match request.id.as_deref() {
            Some(id) => store.resolve(None, id)?.provider,
            None => {
                return Err(
                    "cannot tell the harness from the command; pass --provider claude|codex|copilot"
                        .to_owned(),
                );
            }
        },
    };
    let current = runtime.block_on(choose(&store, provider, request.id.as_deref()))?;
    let threshold = match request.threshold {
        Some(threshold) => threshold,
        None => store.load()?.settings.auto_threshold_percent,
    };
    let mut session = Session::start(&store, current, threshold, request.interval)?;
    let result = runtime.block_on(session.supervise(&request.command));
    let finish = session.finish();
    match (result, finish) {
        (Ok(code), Ok(())) => Ok(code),
        (Err(error), Ok(())) => Err(error),
        (Ok(_), Err(error)) => Err(error),
        (Err(error), Err(finish_error)) => Err(format!("{error}; {finish_error}")),
    }
}

pub(super) fn parse(args: &[String]) -> Result<Request, String> {
    let split = args
        .iter()
        .position(|arg| arg == "--")
        .ok_or("account run needs `-- COMMAND [ARGS...]` after its options")?;
    let command = args[split + 1..].to_vec();
    if command.is_empty() {
        return Err("account run needs a command after `--`".to_owned());
    }
    let mut request = Request {
        id: None,
        provider: None,
        threshold: None,
        interval: Duration::from_secs(60),
        command,
    };
    let (mut auto, options) = (false, &args[..split]);
    let mut index = 0;
    while index < options.len() {
        match options[index].as_str() {
            "--auto" => auto = true,
            "--provider" => {
                request.provider = Some(Provider::parse(&next_value(
                    options,
                    &mut index,
                    "--provider",
                )?)?);
            }
            "--threshold" => {
                request.threshold = Some(
                    next_value(options, &mut index, "--threshold")?
                        .parse::<f64>()
                        .ok()
                        .filter(|value| (1.0..=100.0).contains(value))
                        .ok_or("--threshold must be a percentage between 1 and 100")?,
                );
            }
            "--interval" => {
                request.interval =
                    super::auto::parse_interval(&next_value(options, &mut index, "--interval")?)?;
            }
            id if !id.starts_with('-') && request.id.is_none() => request.id = Some(id.to_owned()),
            other => return Err(format!("unknown argument {other:?} for account run")),
        }
        index += 1;
    }
    if request.id.is_some() == auto {
        return Err("account run takes exactly one of an account id or --auto".to_owned());
    }
    Ok(request)
}

/// The harness named by the command, when it is one we manage.
fn provider_of(command: &[String]) -> Option<Provider> {
    let program = Path::new(&command[0]).file_name()?.to_str()?;
    super::spec::PROVIDERS
        .into_iter()
        .find(|provider| provider.as_str() == program)
}

/// The account to start on: the named one, or the best non-default one.
pub(super) async fn choose(
    store: &Store,
    provider: Provider,
    id: Option<&str>,
) -> Result<Account, String> {
    let account = match id {
        Some(id) => store.find(provider, id)?,
        None => {
            let views = collect_views(store, Some(provider), false).await?;
            let best = pick_best(&candidates(&views, provider, false))
                .map(|best| (best.id.clone(), best.identity.clone()))
                .ok_or_else(|| {
                    format!(
                        "no non-default {} account with usable quota",
                        provider.as_str()
                    )
                })?;
            let account = store.find(provider, &best.0)?;
            if account.identity != best.1 {
                return Err("the selected account changed; select it again".to_owned());
            }
            account
        }
    };
    let _lock = store.lock()?;
    if store.find(provider, &account.id)?.identity != account.identity {
        return Err("the selected account changed; select it again".to_owned());
    }
    ensure_not_default(store, &account)?;
    Ok(account)
}

// The caller holds the account lock while this validates the default login.
fn ensure_not_default(store: &Store, account: &Account) -> Result<(), String> {
    if is_default(store, account)? {
        let next = if account.provider == Provider::Claude {
            "Run the plain command, or stop Claude and all other credential writers, then run `aifuel account switch claude <other> --offline-confirmed`. Keep them stopped until the switch finishes.".to_owned()
        } else {
            format!(
                "Run the plain command, or `aifuel account switch {} <other>` first.",
                account.provider.as_str()
            )
        };
        return Err(format!(
            "{} is the default {} login: a second session would race it on the rotating refresh token. {next}",
            account.label,
            account.provider.as_str()
        ));
    }
    Ok(())
}

fn is_default(store: &Store, account: &Account) -> Result<bool, String> {
    let provider = account.provider;
    let spec = provider.spec();
    let layout = spec.default_layout(store.home());
    if provider == Provider::Claude {
        super::spec::recover_claude_write(&layout)?;
    }
    let current = match spec.read_login(&layout) {
        Ok(login) => Some(login),
        Err(error) => match layout.credentials.try_exists() {
            Ok(false) => None,
            Ok(true)
                if provider == Provider::Copilot
                    && super::copilot::signed_out_config(&layout.credentials) =>
            {
                None
            }
            Ok(true) if provider == Provider::Codex && codex_api_key_only(&layout.credentials) => {
                None
            }
            Ok(true) => {
                return Err(format!(
                    "cannot safely determine the default {} login: {error}",
                    provider.as_str()
                ));
            }
            Err(error) => {
                return Err(format!(
                    "could not check {}: {error}",
                    layout.credentials.display()
                ));
            }
        },
    };
    Ok(current.is_some_and(|login| login.identity == account.identity))
}

fn codex_api_key_only(path: &Path) -> bool {
    let Ok(config) = super::fsutil::read_json(path) else {
        return false;
    };
    let mode = config.get("auth_mode");
    let valid_mode = mode.is_none_or(|mode| mode.is_null() || mode.as_str() == Some("apikey"));
    let key = config
        .get("OPENAI_API_KEY")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|key| !key.trim().is_empty());
    let no_tokens = config.get("tokens").is_none_or(|tokens| {
        tokens.is_null() || tokens.as_object().is_some_and(|tokens| tokens.is_empty())
    });
    valid_mode && key && no_tokens
}

pub(super) struct Session<'a> {
    store: &'a Store,
    spec: &'static Spec,
    current: Account,
    dir: PathBuf,
    monitoring: ProviderMonitoring,
    threshold: f64,
    interval: Duration,
    notes: Vec<String>,
    last_synced: RefCell<Option<super::spec::Login>>,
}

impl<'a> Session<'a> {
    pub(super) fn start(
        store: &'a Store,
        current: Account,
        threshold: f64,
        interval: Duration,
    ) -> Result<Self, String> {
        let spec = current.provider.spec();
        let dir = store.run_dir(current.provider);
        let parent = dir.parent().ok_or("run directory has no parent")?;
        create_private_dir(parent)?;
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(&dir)
            .map_err(|error| format!("could not create {}: {error}", dir.display()))?;
        let result = (|| {
            let session = Self {
                store,
                spec,
                current,
                dir: dir.clone(),
                monitoring: monitoring(store)?,
                threshold,
                interval,
                notes: Vec::new(),
                last_synced: RefCell::new(None),
            };
            // Carry over the harness's own state next to the credentials
            // (Claude's trust and onboarding choices live in `.claude.json`).
            let default = spec.default_layout(store.home());
            let scratch = spec.profile_layout(&session.dir);
            if default.identity != default.credentials && default.identity.exists() {
                std::fs::copy(&default.identity, &scratch.identity).map_err(|error| {
                    format!("could not seed {}: {error}", scratch.identity.display())
                })?;
            }
            link_shared(spec, store.home(), &session.dir)?;
            session.install_current()?;
            Ok(session)
        })();
        if result.is_err() {
            let _ = std::fs::remove_dir_all(&dir);
        }
        result
    }

    fn credentials(&self) -> PathBuf {
        self.spec.profile_layout(&self.dir).credentials
    }

    fn install_current(&self) -> Result<(), String> {
        if !self.install_account(&self.current)? {
            return Err(format!(
                "{} is the default {} login: a second session would race it on the rotating refresh token",
                self.current.label,
                self.current.provider.as_str()
            ));
        }
        Ok(())
    }

    fn install_account(&self, account: &Account) -> Result<bool, String> {
        let _lock = self.store.lock()?;
        let registered = self.store.find(account.provider, &account.id)?;
        if registered.identity != account.identity {
            return Err("the selected account changed; select it again".to_owned());
        }
        if account.provider == Provider::Claude {
            super::spec::recover_claude_write(
                &self
                    .spec
                    .profile_layout(&self.store.profile_dir(account.provider, &account.id)),
            )?;
        }
        let login = self.store.read_profile(account)?;
        if login.identity != account.identity {
            return Err("the selected account's profile does not match its identity".to_owned());
        }
        if is_default(self.store, account)? {
            return Ok(false);
        }
        self.spec
            .write_login(&self.spec.profile_layout(&self.dir), &login)?;
        *self.last_synced.borrow_mut() = Some(login);
        Ok(true)
    }

    /// Persist the harness's possibly refreshed tokens into the profile of
    /// the account they belong to, so a rotated refresh token is never lost.
    pub(super) fn sync_back(&self) -> Result<(), String> {
        let login = self.spec.read_login(&self.spec.profile_layout(&self.dir))?;
        let previous = self
            .last_synced
            .borrow()
            .clone()
            .ok_or("session has no synced login")?;
        if same_login(&login, &previous) {
            return Ok(());
        }
        let Some(_lock) = self.store.lock_within(Duration::ZERO)? else {
            return Err(super::quota::QUOTA_BUSY.to_owned());
        };
        let owner = self.store.load()?.accounts.into_iter().find(|account| {
            account.provider == self.current.provider && account.identity == login.identity
        });
        match owner {
            Some(account) => {
                if is_default(self.store, &account)? {
                    return Err(SESSION_IS_DEFAULT.to_owned());
                }
                if account.provider == Provider::Claude {
                    super::spec::recover_claude_write(
                        &self
                            .spec
                            .profile_layout(&self.store.profile_dir(account.provider, &account.id)),
                    )?;
                }
                let current = self.store.read_profile(&account)?;
                if !same_login(&current, &previous) && !same_login(&current, &login) {
                    return Err("session and saved account credentials both changed; session data needs manual recovery".to_owned());
                }
                if !same_login(&current, &login) {
                    self.store.write_profile(&account, &login)?;
                }
                *self.last_synced.borrow_mut() = Some(login);
                Ok(())
            }
            None => Err("session account is no longer registered".to_owned()),
        }
    }

    /// Move the scratch login to the best other account, if one is better.
    async fn swap_to_best(&mut self) -> Result<bool, String> {
        let provider = self.current.provider;
        if provider == Provider::Claude {
            return Ok(false);
        }
        let views = collect_views(self.store, Some(provider), false).await?;
        let mut others = candidates(&views, provider, false);
        others.retain(|candidate| candidate.id != self.current.id);
        let Some(best) = pick_best(&others).map(|best| (best.id.clone(), best.identity.clone()))
        else {
            return Ok(false);
        };
        self.sync_back()?;
        let target = self.store.find(provider, &best.0)?;
        if target.identity != best.1 {
            return Err("the selected account changed; select it again".to_owned());
        }
        if !self.install_account(&target)? {
            return Ok(false);
        }
        let from = std::mem::replace(&mut self.current, target);
        self.notes.push(format!(
            "moved from {} to {}",
            from.label, self.current.label
        ));
        Ok(true)
    }

    async fn headroom(&self) -> Option<f64> {
        let usage =
            collect_usage(&self.monitoring, self.current.provider, &self.credentials()).await;
        (usage.status == aifuel_core::ProviderStatus::Ok)
            .then(|| tightest(&usage.windows).map(|(remaining, _)| remaining))
            .flatten()
    }

    pub(super) async fn supervise(&mut self, command: &[String]) -> Result<u8, String> {
        let mut args = command[1..].to_vec();
        let options = self
            .spec
            .value_options
            .map(|value_options| leading_options(&args, value_options))
            .unwrap_or_default();
        let mut conversation = None;
        for _ in 0..=MAX_RELAUNCHES {
            let mut child = Command::new(&command[0])
                .args(&args)
                .env(self.spec.env_var, &self.dir)
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .spawn()
                .map_err(|error| format!("could not start {}: {error}", command[0]))?;
            let outcome = match self.watch(&mut child, &mut conversation).await {
                Ok(outcome) => outcome,
                Err(error) => {
                    stop(&mut child).await;
                    return Err(error);
                }
            };
            // The child has exited or was stopped; do not discard its rotated
            // credentials if the accounts store cannot currently be updated.
            if let Err(error) = self.sync_back() {
                return Err(error);
            }
            let code = match outcome {
                Watch::Exited(0) => return Ok(0),
                Watch::Exited(code) => {
                    // A failed run only continues elsewhere when the quota is
                    // really why it failed.
                    if self
                        .headroom()
                        .await
                        .is_none_or(|left| left > EXHAUSTED_REMAINING)
                    {
                        return Ok(code);
                    }
                    code
                }
                Watch::LimitReached => 1,
            };
            let retry_until = tokio::time::Instant::now() + Duration::from_secs(10);
            let swapped = loop {
                match self.swap_to_best().await {
                    Err(error)
                        if error == super::quota::QUOTA_BUSY
                            && tokio::time::Instant::now() < retry_until =>
                    {
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                    result => break result?,
                }
            };
            if !swapped {
                if self.current.provider == Provider::Claude {
                    eprintln!(
                        "aifuel: {} is out of quota; automatic Claude rotation is disabled",
                        self.current.label
                    );
                } else {
                    eprintln!(
                        "aifuel: {} is out of quota and no other account has any",
                        self.current.label
                    );
                }
                return Ok(code);
            }
            args = options.clone();
            args.extend((self.spec.resume_args)(conversation.as_deref()));
            eprintln!("aifuel: continuing on {}", self.current.label);
        }
        Err(format!("gave up after {MAX_RELAUNCHES} relaunches"))
    }

    /// Wait for the child while polling the account's quota once per
    /// interval. Claude stays on its current account; Codex is stopped when exhausted.
    /// Meanwhile note which conversation the child is writing, so a relaunch
    /// resumes this session and not another one sharing the store.
    async fn watch(
        &mut self,
        child: &mut Child,
        conversation: &mut Option<String>,
    ) -> Result<Watch, String> {
        let mut ticks =
            tokio::time::interval_at(tokio::time::Instant::now() + self.interval, self.interval);
        let mut probes = tokio::time::interval(SESSION_PROBE);
        let mut interrupt = Interrupts::new(Interruption::Interrupt)?;
        let mut terminate = Interrupts::new(Interruption::Terminate)?;
        let mut hangup = Interrupts::new(Interruption::Hangup)?;
        let mut cooldown = 0_u32;
        loop {
            tokio::select! {
                status = child.wait() => {
                    let status = status.map_err(|error| error.to_string())?;
                    return Ok(Watch::Exited(status.code().unwrap_or(1).clamp(0, 255) as u8));
                }
                // The terminal already delivered Ctrl-C to the child.
                _ = interrupt.recv() => {}
                _ = probes.tick() => {
                    if let Some(id) = child.id().and_then(self.spec.open_session) {
                        *conversation = Some(id);
                    }
                }
                _ = terminate.recv() => {
                    stop(child).await;
                    return Ok(Watch::Exited(143));
                }
                // A closed terminal; stop so `finish` removes the scratch login.
                _ = hangup.recv() => {
                    stop(child).await;
                    return Ok(Watch::Exited(129));
                }
                _ = ticks.tick() => {
                    match self.sync_back() {
                        Ok(()) => {},
                        Err(error) if error == super::quota::QUOTA_BUSY || error == SESSION_IS_DEFAULT => continue,
                        Err(error) => return Err(error),
                    }
                    if self.current.provider == Provider::Claude {
                        continue;
                    }
                    cooldown = cooldown.saturating_sub(1);
                    let Some(left) = self.headroom().await else { continue };
                    if self.spec.live_reload {
                        if 100.0 - left >= self.threshold && cooldown == 0 {
                            match self.swap_to_best().await {
                                Ok(true) => {},
                                Ok(false) => cooldown = 5,
                                Err(error) if error == super::quota::QUOTA_BUSY => continue,
                                Err(error) => return Err(error),
                            }
                        }
                    } else if left <= EXHAUSTED_REMAINING {
                        stop(child).await;
                        return Ok(Watch::LimitReached);
                    }
                }
            }
        }
    }

    pub(super) fn finish(&self) -> Result<(), String> {
        self.sync_back().map_err(|error| {
            format!(
                "could not save session credentials: {error}; session data retained at {}",
                self.dir.display()
            )
        })?;
        std::fs::remove_dir_all(&self.dir)
            .map_err(|error| format!("could not remove {}: {error}", self.dir.display()))?;
        for note in &self.notes {
            eprintln!("aifuel: {note}");
        }
        Ok(())
    }
}

fn same_login(a: &super::spec::Login, b: &super::spec::Login) -> bool {
    let credentials_match = match (
        serde_json::from_slice::<serde_json::Value>(&a.credentials),
        serde_json::from_slice::<serde_json::Value>(&b.credentials),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    a.identity == b.identity && credentials_match && a.oauth_account == b.oauth_account
}

/// SIGTERM the whole process tree first so the harness can restore the
/// terminal, then SIGKILL what is left. A launcher script's child must not
/// outlive it: it would keep the conversation locked against the relaunch.
pub(super) async fn stop(child: &mut Child) {
    let tree = child.id().map(process_tree).unwrap_or_default();
    kill(&tree, "-TERM").await;
    let deadline = tokio::time::Instant::now() + TERMINATE_GRACE;
    loop {
        let _ = child.try_wait();
        let left: Vec<u32> = tree
            .iter()
            .copied()
            .filter(|pid| is_running(*pid))
            .collect();
        if left.is_empty() {
            break;
        }
        if tokio::time::Instant::now() >= deadline {
            kill(&left, "-KILL").await;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let _ = child.wait().await;
}

async fn kill(pids: &[u32], signal: &str) {
    if pids.is_empty() {
        return;
    }
    let _ = Command::new("kill")
        .arg(signal)
        .args(pids.iter().map(u32::to_string))
        .status()
        .await;
}

/// The original command's leading options, so a relaunch keeps the user's
/// model, sandbox and config overrides; its prompt or subcommand is dropped.
pub(super) fn leading_options(args: &[String], value_options: &[&str]) -> Vec<String> {
    let mut kept = Vec::new();
    let mut tokens = args.iter();
    while let Some(token) = tokens.next() {
        if !token.starts_with('-') {
            break;
        }
        kept.push(token.clone());
        if value_options.contains(&token.as_str()) {
            kept.extend(tokens.next().cloned());
        }
    }
    kept
}

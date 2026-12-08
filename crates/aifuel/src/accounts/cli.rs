//! `aifuel account` commands.

use super::quota::{collect_views, AccountView};
use super::spec::{Provider, PROVIDERS};
use super::store::{Active, AddOutcome, Store};
use super::{auto, ops, run, switch};
use aifuel_core::QuotaWindow;

const COMMANDS: [&str; 11] = [
    "list",
    "current",
    "add",
    "import",
    "switch",
    "rename",
    "remove",
    "run",
    "auto",
    "codex-daemon",
    "repair-claude",
];

pub fn run(args: &[String]) -> Result<u8, String> {
    let rest = &args[args.len().min(1)..];
    let command = match args.first().map(String::as_str) {
        Some("--help" | "-h" | "help") | None => {
            print_help();
            return Ok(0);
        }
        Some("ls") => "list",
        Some("rm" | "delete") => "remove",
        Some("use") => "switch",
        Some("mv") => "rename",
        Some(command) => command,
    };
    if command == "repair-claude" && rest.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!(
            "Usage: aifuel account repair-claude (--default | --profile ID | --run ID) --use old|new --offline-confirmed\n\nStop Claude and every other process that can modify the chosen login before running this command. Choose old to restore the pre-switch files or new to finish the interrupted switch. The command refuses files changed outside the private journal. Journal contents are credentials; do not share them."
        );
        return Ok(0);
    }
    let own_options = rest.iter().take_while(|arg| *arg != "--");
    if own_options
        .into_iter()
        .any(|arg| arg == "--help" || arg == "-h")
    {
        print_help();
        return Ok(0);
    }
    match command {
        "list" => list(rest),
        "current" => current(rest),
        "add" => add(rest),
        "import" => import(rest),
        "switch" => switch_command(rest),
        "rename" => rename(rest),
        "remove" => remove(rest),
        "run" => run::command(rest),
        "auto" => auto::command(rest),
        #[cfg(target_os = "linux")]
        "codex-daemon" => super::codex_daemon::command(rest),
        "repair-claude" => repair_claude(rest),
        unknown => {
            let hint = super::resolve::closest(unknown, COMMANDS)
                .map_or(String::new(), |near| format!("; did you mean {near:?}?"));
            Err(format!(
                "unknown account command {unknown:?}{hint}\ncommands: {}\nsee `aifuel account --help`",
                COMMANDS.join(", ")
            ))
        }
    }
}

pub(super) const HELP: &str = "\
Usage: aifuel account COMMAND [PROVIDER] [ARGS]   (PROVIDER: claude|codex|copilot, optional when the ID is unique)

  list [--json]            accounts, quota, active one marked with a dot
  current                  which account is active (offline)
  add [--id ID] [--login]  save the current login; --login signs a new one in
  import FILE [--id ID]    add an account from a credential file
  switch ID|--best         make an account the default login
  rename OLD NEW           change an account ID
  remove ID                forget an account
  run ID|--auto -- CMD     run CMD on an account without switching
  auto [--threshold N] [--interval 60s] [--once]   rotate accounts (not Claude)
  codex-daemon             managed Codex sessions on Linux (login ID | serve | status | stop | run)
  repair-claude            recover an interrupted Claude switch (see its --help)

switch: never blocked. If Claude is running it may overwrite the new login (race), so aifuel warns; quit Claude first when you can.
Codex: a running app-server daemon is restarted after the switch; other sessions need a restart.
Codex login uses a device code, so it works over SSH.
Aliases: ls, rm, use, mv.

Examples:
  aifuel account list
  aifuel account switch work
  aifuel account run work -- claude";

fn print_help() {
    println!("{HELP}");
}

fn repair_claude(args: &[String]) -> Result<u8, String> {
    let usage = || {
        "usage: aifuel account repair-claude (--default | --profile ID | --run ID) --use old|new --offline-confirmed; stop Claude and all other writers first".to_owned()
    };
    let (target_kind, target_id, flag, choice, offline) = match args {
        [target, flag, choice, offline] if target == "--default" => {
            ("default", None, flag, choice, offline)
        }
        [target, id, flag, choice, offline] if target == "--profile" => {
            ("profile", Some(id), flag, choice, offline)
        }
        [target, id, flag, choice, offline] if target == "--run" => {
            ("run", Some(id), flag, choice, offline)
        }
        _ => return Err(usage()),
    };
    if flag != "--use" || offline != "--offline-confirmed" {
        return Err(usage());
    }
    let choice = match choice.as_str() {
        "old" => super::spec::RepairChoice::Old,
        "new" => super::spec::RepairChoice::New,
        _ => return Err("choose --use old or --use new".to_owned()),
    };
    let store = Store::from_environment()?;
    let spec = Provider::Claude.spec();
    let accounts_dir = store.config_dir.join("accounts");
    if matches!(std::fs::symlink_metadata(&accounts_dir), Err(ref e) if e.kind() == std::io::ErrorKind::NotFound)
    {
        super::fsutil::create_private_dir(&accounts_dir)?;
    }
    require_repair_directory(&accounts_dir)?;
    let layout = if let Some(id) = target_id {
        let id = super::store::validate_id(id)?;
        let dir = if target_kind == "run" {
            if !id.starts_with("claude-")
                || !id[7..].chars().all(|c| c.is_ascii_digit())
                || id.len() == 7
            {
                return Err("run ID must be claude- followed by a process ID".to_owned());
            }
            let parent = accounts_dir.join("runs");
            require_repair_directory(&parent)?;
            parent.join(id)
        } else {
            require_repair_directory(&accounts_dir.join("claude"))?;
            store.profile_dir(Provider::Claude, &id)
        };
        require_repair_directory(&dir)?;
        spec.profile_layout(&dir)
    } else {
        require_repair_directory(&store.home().join(".claude"))?;
        spec.default_layout(store.home())
    };
    let _lock = store.lock()?;
    super::spec::repair_claude_write(&layout, choice)?;
    println!("Claude login repaired. You may restart Claude.");
    Ok(0)
}

fn require_repair_directory(path: &std::path::Path) -> Result<(), String> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|error| format!("could not inspect {}: {error}", path.display()))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(format!("{} is not a regular directory", path.display()));
    }
    Ok(())
}

fn list(args: &[String]) -> Result<u8, String> {
    let mut json = false;
    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            other => return Err(format!("unknown argument {other:?} for account list")),
        }
    }
    let store = Store::from_environment()?;
    autosave(&store, None, &[]);
    let views = runtime()?.block_on(collect_views(&store, None, false))?;
    if json {
        let text = serde_json::to_string_pretty(&serde_json::json!({ "accounts": views }))
            .map_err(|error| error.to_string())?;
        println!("{text}");
        return Ok(0);
    }
    let states = active_states(&store, None)?;
    let any_login = states
        .iter()
        .any(|(_, state)| state.as_ref() != Some(&Active::SignedOut));
    if views.is_empty() && !any_login {
        println!("No accounts registered. Run `aifuel account add claude`, `codex` or `copilot`.");
        return Ok(0);
    }
    for (provider, state) in &states {
        let mine: Vec<&AccountView> = views.iter().filter(|v| v.provider == *provider).collect();
        if mine.is_empty() && state.as_ref() == Some(&Active::SignedOut) {
            continue;
        }
        println!(
            "{}: active = {}",
            provider.spec().name,
            state.as_ref().map_or_else(
                || "unknown (see warning)".to_owned(),
                |s| describe_active(*provider, s)
            )
        );
        for view in mine {
            print_view(view);
        }
    }
    Ok(0)
}

/// Save unsaved default logins, reporting on stderr; never fails the caller.
pub(super) fn autosave(store: &Store, only: Option<Provider>, previous: &[String]) -> Vec<String> {
    if !ops::autosave_enabled() {
        return Vec::new();
    }
    let report = ops::ensure_active_saved(store, only);
    for account in &report.saved {
        eprintln!(
            "Saved the current {} login as {}",
            account.provider.as_str(),
            account.id
        );
    }
    for warning in &report.warnings {
        if !previous.contains(warning) {
            eprintln!("aifuel: {warning}");
        }
    }
    report.warnings
}

/// Every provider's default-login state, skipping none (callers filter).
fn active_states(
    store: &Store,
    only: Option<Provider>,
) -> Result<Vec<(Provider, Option<Active>)>, String> {
    let mut states = Vec::new();
    for provider in PROVIDERS
        .into_iter()
        .filter(|p| only.is_none_or(|v| v == *p))
    {
        match store.active_state(provider) {
            Ok(state) => states.push((provider, Some(state))),
            Err(error) if only.is_none() => {
                eprintln!("aifuel: {}: {error}", provider.as_str());
                states.push((provider, None));
            }
            Err(error) => return Err(error),
        }
    }
    Ok(states)
}

fn describe_active(provider: Provider, state: &Active) -> String {
    match state {
        Active::Saved(account) => format!("{} ({})", account.id, account.label),
        Active::Unsaved(label) => format!(
            "{label} (not saved \u{2014} run `aifuel account add {}`)",
            provider.as_str()
        ),
        Active::SignedOut => "none (not signed in)".to_owned(),
    }
}

/// Which account each provider is using now; local files only, no network.
fn current(args: &[String]) -> Result<u8, String> {
    let only = match args {
        [] => None,
        [provider] => Some(Provider::parse(provider)?),
        _ => return Err("usage: aifuel account current [PROVIDER]".to_owned()),
    };
    let store = Store::from_environment()?;
    autosave(&store, only, &[]);
    let has_accounts = store.load()?.accounts;
    for (provider, state) in active_states(&store, only)? {
        let known = has_accounts.iter().any(|a| a.provider == provider);
        if only.is_some() || known || state.as_ref() != Some(&Active::SignedOut) {
            println!(
                "{}: active = {}",
                provider.as_str(),
                state.as_ref().map_or_else(
                    || "unknown (see warning)".to_owned(),
                    |s| describe_active(provider, s)
                )
            );
        }
    }
    Ok(0)
}

/// One line per account: marker, id, plan, used % per window, soonest reset.
/// Errors and cache notes follow on an indented line.
fn print_view(view: &AccountView) {
    let marker = if view.active { "\u{25cf}" } else { " " };
    let plan = view
        .plan
        .as_deref()
        .map_or(String::new(), |plan| format!(" [{plan}]"));
    let who = if view.label == view.id {
        view.id.clone()
    } else {
        format!("{} {}", view.id, view.label)
    };
    if !view.ok {
        let detail = view.detail.as_deref().unwrap_or("usage unavailable");
        println!("{marker} {who}{plan} ERR {detail}");
        return;
    }
    let windows: Vec<String> = view.windows.iter().map(window_cell).collect();
    let reset = view
        .windows
        .iter()
        .filter_map(|window| window.resets_at)
        .min_by(f64::total_cmp)
        .map(|at| {
            format!(
                "  reset {}",
                countdown(at - chrono::Utc::now().timestamp() as f64)
            )
        })
        .unwrap_or_default();
    println!("{marker} {who}{plan} {}{reset}", windows.join(" "));
    if let Some(detail) = &view.detail {
        println!("    ! {detail}");
    }
}

fn window_cell(window: &QuotaWindow) -> String {
    let used = window
        .used_percent
        .or_else(|| window.remaining_percent.map(|remaining| 100.0 - remaining));
    let used = used.map_or("n/a".to_owned(), |used| format!("{used:.0}%"));
    format!("{}={used}", window.label)
}

fn countdown(seconds: f64) -> String {
    let minutes = (seconds.max(0.0) / 60.0).round() as u64;
    match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
        (0, 0, minutes) => format!("{minutes}m"),
        (0, hours, minutes) => format!("{hours}h {minutes}m"),
        (days, hours, _) => format!("{days}d {hours}h"),
    }
}

fn add(args: &[String]) -> Result<u8, String> {
    let (mut provider, mut id, mut login) = (None, None, false);
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--id" => id = Some(next_value(args, &mut index, "--id")?),
            "--login" => login = true,
            flag if flag.starts_with('-') => {
                return Err(format!("unknown argument {flag:?} for account add"));
            }
            value if provider.is_none() => provider = Some(Provider::parse(value)?),
            other => return Err(format!("unexpected argument {other:?} for account add")),
        }
        index += 1;
    }
    let provider = match provider {
        Some(provider) => provider,
        None => prompt_provider()?,
    };
    let store = Store::from_environment()?;
    let (account, outcome) = if login {
        ops::login_new(&store, provider, id.as_deref())?
    } else {
        ops::snapshot_default(&store, provider, id.as_deref())?
    };
    report_added(&account.label, &account.id, provider, &outcome);
    Ok(0)
}

/// Ask on a terminal; a script gets an error rather than a hang.
fn prompt_provider() -> Result<Provider, String> {
    use std::io::{IsTerminal, Write};
    if !std::io::stdin().is_terminal() {
        return Err(
            "account add needs a provider: claude|codex|copilot\nexample: aifuel account add claude"
                .to_owned(),
        );
    }
    eprint!("Which provider? (claude|codex|copilot): ");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .map_err(|error| format!("could not read the provider: {error}"))?;
    Provider::parse(line.trim())
}

fn import(args: &[String]) -> Result<u8, String> {
    let provider = parse_provider(args.first())?;
    let file = args
        .get(1)
        .ok_or("account import requires the file to import")?;
    let mut id = None;
    let mut index = 2;
    while index < args.len() {
        match args[index].as_str() {
            "--id" => id = Some(next_value(args, &mut index, "--id")?),
            other => return Err(format!("unknown argument {other:?} for account import")),
        }
        index += 1;
    }
    let store = Store::from_environment()?;
    let (account, outcome) = ops::import_file(&store, provider, file.as_ref(), id.as_deref())?;
    report_added(&account.label, &account.id, provider, &outcome);
    Ok(0)
}

fn report_added(label: &str, id: &str, provider: Provider, outcome: &AddOutcome) {
    let verb = match outcome {
        AddOutcome::Added => "Added",
        AddOutcome::Refreshed => "Refreshed",
    };
    let name = provider.as_str();
    println!("{verb} {name} account {label}");
    println!("  id:           {id}");
    println!("  rename it:    aifuel account rename {name} {id} NEW_ID");
    println!("  make default: aifuel account switch {name} {id}");
}

/// Split `[PROVIDER] WORD...` where the provider may be left off.
fn split_provider<'a>(
    args: &'a [String],
    words: usize,
    usage: &str,
) -> Result<(Option<Provider>, &'a [String]), String> {
    if args.len() == words {
        Ok((None, args))
    } else if args.len() == words + 1 {
        Ok((Some(Provider::parse(&args[0])?), &args[1..]))
    } else {
        Err(format!("usage: aifuel account {usage}"))
    }
}

fn sole_provider(store: &Store) -> Result<Provider, String> {
    let mut providers: Vec<Provider> = store.load()?.accounts.iter().map(|a| a.provider).collect();
    providers.sort();
    providers.dedup();
    match providers.as_slice() {
        [only] => Ok(*only),
        _ => Err("name the provider: aifuel account switch claude|codex|copilot --best".to_owned()),
    }
}

fn switch_command(args: &[String]) -> Result<u8, String> {
    // --offline-confirmed is still accepted so old scripts keep working.
    let filtered: Vec<String> = args
        .iter()
        .filter(|arg| *arg != "--offline-confirmed")
        .cloned()
        .collect();
    let (provider, rest) = split_provider(
        &filtered,
        1,
        "switch [PROVIDER] ID|--best\nexample: aifuel account switch mxm",
    )?;
    let store = Store::from_environment()?;
    let (provider, id, identity) = match rest[0].as_str() {
        "--best" => {
            let provider = match provider {
                Some(provider) => provider,
                None => sole_provider(&store)?,
            };
            let (id, identity) = auto::best_other(&store, provider)?;
            (provider, id, identity)
        }
        flag if flag.starts_with('-') => {
            return Err("account switch requires an account id or --best".to_owned());
        }
        id => {
            let account = store.resolve(provider, id)?;
            (account.provider, account.id, account.identity)
        }
    };
    let report = switch::switch_checked(&store, provider, &id, Some(&identity))?;
    if let Some(saved) = &report.saved {
        println!(
            "Saved the current login as {} ({}) before switching",
            saved.id, saved.label
        );
    }
    if report.already_active {
        println!(
            "{} is already the default {} login.",
            report.target.label,
            provider.as_str()
        );
    } else {
        println!(
            "Switched the default {} login: {} -> {} ({})",
            provider.as_str(),
            describe_active(provider, &report.before),
            report.target.id,
            report.target.label
        );
    }
    if let Some(warning) = &report.warning {
        eprintln!("aifuel: warning: {warning}");
    }
    if report.managed_pending {
        println!("Managed Codex switch is pending; check `aifuel account codex-daemon status`.");
    } else if report.managed_followed {
        println!("Managed Codex server is ready for {id}; connected sessions can reconnect.");
    } else if provider == Provider::Codex && restart_codex_daemon() {
        println!("Restarted the Codex app-server daemon; it now uses {id}.");
    } else {
        print_resume_hint(provider);
    }
    Ok(0)
}

/// Restart a running Codex app-server daemon so it reads the new login.
/// Does nothing, and returns false, when no daemon is running or Codex is
/// missing, so a switch never starts a daemon the user did not have.
fn restart_codex_daemon() -> bool {
    let bin = std::env::var_os("AIFUEL_CODEX_BIN").unwrap_or_else(|| "codex".into());
    let running = daemon_call(&bin, "version").is_some_and(|out| out.contains("\"running\""));
    if !running {
        return false;
    }
    if daemon_call(&bin, "restart").is_some() {
        return true;
    }
    eprintln!("aifuel: could not restart the Codex daemon; run `codex app-server daemon restart`");
    false
}

/// Run `codex app-server daemon VERB`, giving up after 20 seconds. Returns
/// stdout on success.
fn daemon_call(bin: &std::ffi::OsStr, verb: &str) -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    let mut child = Command::new(bin)
        .args(["app-server", "daemon", verb])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_secs(20);
    let status = loop {
        match child.try_wait().ok()? {
            Some(status) => break status,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    status.success().then_some(out)
}

pub(super) fn print_resume_hint(provider: Provider) {
    let spec = provider.spec();
    let resume = (spec.resume_args)(None).join(" ");
    if provider == Provider::Claude {
        println!(
            "Start Claude again after the switch. To reopen the last conversation: claude {resume}"
        );
    } else if spec.live_reload {
        println!(
            "A running {name} session picks the new login up on its next request; to reopen the last conversation in a new one: {name} {resume}",
            name = provider.as_str()
        );
    } else {
        println!(
            "A running {name} session keeps the old login; restart it to continue the same conversation: {name} {resume}",
            name = provider.as_str()
        );
    }
}

fn remove(args: &[String]) -> Result<u8, String> {
    let (provider, rest) = split_provider(
        args,
        1,
        "remove [PROVIDER] ID\nexample: aifuel account remove mxm",
    )?;
    let store = Store::from_environment()?;
    let target = store.resolve(provider, &rest[0])?;
    #[cfg(target_os = "linux")]
    let _gate = if target.provider == Provider::Codex {
        Some(super::codex_daemon::switch_lock(&store)?)
    } else {
        None
    };
    #[cfg(target_os = "linux")]
    if target.provider == Provider::Codex {
        super::codex_daemon::preflight_remove(&store, &target.id)?;
    }
    let _lock = store.lock()?;
    let current = store.resolve(provider, &rest[0])?;
    if current.provider != target.provider || current.identity != target.identity {
        return Err("the selected account changed; select it again".to_owned());
    }
    let account = store.remove(target.provider, &target.id)?;
    println!(
        "Removed {} account {} ({}).",
        account.provider.as_str(),
        account.label,
        account.id
    );
    #[cfg(target_os = "linux")]
    if account.provider == Provider::Codex {
        println!(
            "Any dedicated Codex login remains on disk and can be reused if this account is added again."
        );
    }
    Ok(0)
}

fn rename(args: &[String]) -> Result<u8, String> {
    let (provider, rest) = split_provider(
        args,
        2,
        "rename [PROVIDER] OLD NEW\nexample: aifuel account rename quoc work",
    )?;
    let store = Store::from_environment()?;
    let resolved = store.resolve(provider, &rest[0])?;
    #[cfg(target_os = "linux")]
    let _gate = if resolved.provider == Provider::Codex {
        Some(super::codex_daemon::switch_lock(&store)?)
    } else {
        None
    };
    #[cfg(target_os = "linux")]
    if _gate.is_some() {
        super::codex_daemon::preflight_rename(&store)?;
    }
    let _lock = store.lock()?;
    let current = store.resolve(provider, &rest[0])?;
    if current.provider != resolved.provider || current.identity != resolved.identity {
        return Err("the selected account changed; select it again".to_owned());
    }
    let account = store.rename(Some(resolved.provider), &rest[0], &rest[1])?;
    println!(
        "Renamed {} account {}: {} -> {}",
        account.provider.as_str(),
        account.label,
        rest[0].to_ascii_lowercase(),
        account.id
    );
    Ok(0)
}

pub(super) fn parse_provider(value: Option<&String>) -> Result<Provider, String> {
    Provider::parse(value.ok_or(
        "a provider is required: claude|codex|copilot\nexample: aifuel account add claude",
    )?)
}

pub(super) fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("could not start async runtime: {error}"))
}

pub(super) fn next_value(args: &[String], index: &mut usize, flag: &str) -> Result<String, String> {
    *index += 1;
    args.get(*index)
        .cloned()
        .ok_or_else(|| format!("{flag} requires a value"))
}

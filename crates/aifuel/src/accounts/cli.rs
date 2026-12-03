//! `aifuel account` commands.

use super::quota::{AccountView, collect_views};
use super::spec::Provider;
use super::store::{AddOutcome, Store};
use super::{auto, ops, run, switch};
use aifuel_core::QuotaWindow;

const COMMANDS: [&str; 8] = [
    "list", "add", "import", "switch", "rename", "remove", "run", "auto",
];

pub fn run(args: &[String]) -> Result<u8, String> {
    let rest = &args[args.len().min(1)..];
    let command = match args.first().map(String::as_str) {
        None => {
            list(&[])?;
            println!();
            print_quick_help();
            return Ok(0);
        }
        Some("--help" | "-h" | "help") => {
            print_help();
            return Ok(0);
        }
        Some("ls") => "list",
        Some("rm" | "delete") => "remove",
        Some("use") => "switch",
        Some("mv") => "rename",
        Some(command) => command,
    };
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
        "add" => add(rest),
        "import" => import(rest),
        "switch" => switch_command(rest),
        "rename" => rename(rest),
        "remove" => remove(rest),
        "run" => run::command(rest),
        "auto" => auto::command(rest),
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

fn print_quick_help() {
    println!(
        "Next: aifuel account switch ID | add PROVIDER | rename OLD NEW | --help for all commands"
    );
}

fn print_help() {
    println!("Usage: aifuel account                              (list accounts)");
    println!("       aifuel account list [--json]");
    println!("       aifuel account add [claude|codex|copilot] [--id ID] [--login]");
    println!("       aifuel account import [claude|codex|copilot] FILE [--id ID]");
    println!("       aifuel account switch [claude|codex|copilot] ID|--best");
    println!("       aifuel account rename [claude|codex|copilot] OLD NEW");
    println!("       aifuel account remove [claude|codex|copilot] ID");
    println!(
        "       aifuel account run ID|--auto [--provider claude|codex|copilot] -- COMMAND [ARGS...]"
    );
    println!("       aifuel account auto [--threshold N] [--interval 60s] [--once]");
    println!();
    println!("Manage several Claude Code, Codex CLI and GitHub Copilot logins.");
    println!("The provider is optional wherever the ID is unique across providers, and");
    println!("accepts aliases (anthropic, claude-code, openai) in any letter case.");
    println!("add snapshots the current default login; --login signs a new one in instead.");
    println!("The ID is derived from the email (will.nguyen@x.com -> will-nguyen);");
    println!("change it any time with rename.");
    println!("switch makes an account the default login. Claude Code picks the new login");
    println!("up on its next request; Codex and Copilot need a restart (codex resume --last,");
    println!("copilot --continue).");
    println!("run keeps the default login untouched and, when the session hits its quota,");
    println!("moves to the best other account and resumes the same conversation.");
    println!();
    println!("Examples:");
    println!("  aifuel account add claude            register the current Claude login");
    println!("  aifuel account rename quoc work      rename account quoc to work");
    println!("  aifuel account switch work           make it the default login");
    println!("  aifuel account run work -- claude    run Claude on it without switching");
    println!("Aliases: ls = list, rm = remove, use = switch, mv = rename.");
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
    let views = runtime()?.block_on(collect_views(&store, None, false))?;
    if json {
        let text = serde_json::to_string_pretty(&serde_json::json!({ "accounts": views }))
            .map_err(|error| error.to_string())?;
        println!("{text}");
        return Ok(0);
    }
    if views.is_empty() {
        println!("No accounts registered. Run `aifuel account add claude`, `codex` or `copilot`.");
        return Ok(0);
    }
    let mut current = None;
    for view in &views {
        if current != Some(view.provider) {
            current = Some(view.provider);
            println!("{}", view.provider.spec().name);
        }
        print_view(view);
    }
    Ok(0)
}

fn print_view(view: &AccountView) {
    let marker = if view.active { "*" } else { " " };
    let plan = view
        .plan
        .as_deref()
        .map(|plan| format!(" [{plan}]"))
        .unwrap_or_default();
    println!("  {marker} {}  ({}){plan}", view.label, view.id);
    if !view.ok {
        println!(
            "      {}",
            view.detail.as_deref().unwrap_or("usage unavailable")
        );
        return;
    }
    for window in &view.windows {
        println!("      {}", window_line(window));
    }
}

fn window_line(window: &QuotaWindow) -> String {
    let used = window
        .used_percent
        .or_else(|| window.remaining_percent.map(|remaining| 100.0 - remaining));
    let used = used.map_or("n/a".to_owned(), |used| format!("{used:.0}% used"));
    let reset = window.resets_at.map_or(String::new(), |at| {
        let seconds = at - chrono::Utc::now().timestamp() as f64;
        format!(", resets in {}", countdown(seconds))
    });
    format!("{}: {used}{reset}", window.label)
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
    let (provider, rest) = split_provider(
        args,
        1,
        "switch [PROVIDER] ID|--best\nexample: aifuel account switch mxm",
    )?;
    let store = Store::from_environment()?;
    let (provider, id) = match rest[0].as_str() {
        "--best" => {
            let provider = match provider {
                Some(provider) => provider,
                None => sole_provider(&store)?,
            };
            (provider, auto::best_other(&store, provider)?)
        }
        flag if flag.starts_with('-') => {
            return Err("account switch requires an account id or --best".to_owned());
        }
        id => {
            let account = store.resolve(provider, id)?;
            (account.provider, account.id)
        }
    };
    let report = switch::switch(&store, provider, &id)?;
    if report.already_active {
        println!(
            "{} is already the default {} login.",
            report.target.label,
            provider.as_str()
        );
    } else {
        println!(
            "Switched the default {} login to {}.",
            provider.as_str(),
            report.target.label
        );
    }
    print_resume_hint(provider);
    Ok(0)
}

pub(super) fn print_resume_hint(provider: Provider) {
    let spec = provider.spec();
    let resume = (spec.resume_args)(None).join(" ");
    if spec.live_reload {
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
    let _lock = store.lock()?;
    let target = store.resolve(provider, &rest[0])?;
    let account = store.remove(target.provider, &target.id)?;
    println!(
        "Removed {} account {} ({}).",
        account.provider.as_str(),
        account.label,
        account.id
    );
    Ok(0)
}

fn rename(args: &[String]) -> Result<u8, String> {
    let (provider, rest) = split_provider(
        args,
        2,
        "rename [PROVIDER] OLD NEW\nexample: aifuel account rename quoc work",
    )?;
    let store = Store::from_environment()?;
    let _lock = store.lock()?;
    let account = store.rename(provider, &rest[0], &rest[1])?;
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

//! `aifuel account` commands.

use super::quota::{AccountView, collect_views};
use super::spec::Provider;
use super::store::{AddOutcome, Store};
use super::{auto, ops, run, switch};
use aifuel_core::QuotaWindow;

pub fn run(args: &[String]) -> Result<u8, String> {
    let rest = &args[args.len().min(1)..];
    match args.first().map(String::as_str) {
        None | Some("--help") | Some("-h") => {
            print_help();
            Ok(0)
        }
        Some("list") => list(rest),
        Some("add") => add(rest),
        Some("import") => import(rest),
        Some("switch") => switch_command(rest),
        Some("remove") => remove(rest),
        Some("run") => run::command(rest),
        Some("auto") => auto::command(rest),
        Some(unknown) => Err(format!(
            "unknown account command {unknown:?}; use aifuel account --help"
        )),
    }
}

fn print_help() {
    println!("Usage: aifuel account list [--json]");
    println!("       aifuel account add PROVIDER [--id ID] [--login]");
    println!("       aifuel account import PROVIDER FILE [--id ID]");
    println!("       aifuel account switch PROVIDER ID|--best");
    println!("       aifuel account run ID|--auto [--provider P] -- COMMAND [ARGS...]");
    println!("       aifuel account remove PROVIDER ID");
    println!("       aifuel account auto [--threshold N] [--interval 60s] [--once]");
    println!();
    println!("Manage several Claude Code, Codex CLI and GitHub Copilot logins. PROVIDER is claude, codex or copilot.");
    println!("add snapshots the current default login; --login signs a new one in instead.");
    println!("switch makes an account the default login. Claude Code picks the new login");
    println!("up on its next request; Codex and Copilot need a restart (codex resume --last,");
    println!("copilot --continue).");
    println!("run keeps the default login untouched and, when the session hits its quota,");
    println!("moves to the best other account and resumes the same conversation.");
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
    let (provider, mut id, mut login) = (parse_provider(args.first())?, None, false);
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--id" => id = Some(next_value(args, &mut index, "--id")?),
            "--login" => login = true,
            other => return Err(format!("unknown argument {other:?} for account add")),
        }
        index += 1;
    }
    let store = Store::from_environment()?;
    let (account, outcome) = if login {
        ops::login_new(&store, provider, id.as_deref())?
    } else {
        ops::snapshot_default(&store, provider, id.as_deref())?
    };
    report_added(&account.label, &account.id, provider, &outcome);
    Ok(0)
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
    println!("{verb} {} account {label} as {id:?}.", provider.as_str());
}

fn switch_command(args: &[String]) -> Result<u8, String> {
    let provider = parse_provider(args.first())?;
    let store = Store::from_environment()?;
    let id = match args.get(1).map(String::as_str) {
        Some("--best") => auto::best_other(&store, provider)?,
        Some(id) if !id.starts_with('-') => id.to_owned(),
        _ => return Err("account switch requires an account id or --best".to_owned()),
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
    let provider = parse_provider(args.first())?;
    let id = args.get(1).ok_or("account remove requires an account id")?;
    let store = Store::from_environment()?;
    let _lock = store.lock()?;
    let account = store.remove(provider, id)?;
    println!("Removed {} account {}.", provider.as_str(), account.label);
    Ok(0)
}

pub(super) fn parse_provider(value: Option<&String>) -> Result<Provider, String> {
    Provider::parse(value.ok_or("a provider (claude, codex or copilot) is required")?)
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

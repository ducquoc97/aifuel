//! `aifuel account auto`: move the default login to the best account when
//! the active one is nearly out of quota.

use super::cli::{autosave, next_value, parse_provider, print_resume_hint, runtime};
use super::quota::{AccountView, candidates, collect_views, pick_best};
use super::spec::{PROVIDERS, Provider};
use super::store::Store;
use super::switch;
use std::time::Duration;

#[derive(Debug, PartialEq)]
pub enum Decision {
    Stay,
    Switch(String),
    /// The active account is over the threshold but nothing is better.
    NoBetterAccount,
}

/// Pure policy: switch only when the active account's tightest window is at
/// or past `threshold` percent used and another usable account has more
/// headroom. Accounts with errors are never candidates.
pub fn decide(views: &[AccountView], provider: Provider, threshold: f64) -> Decision {
    let Some(active) = views
        .iter()
        .find(|view| view.provider == provider && view.active)
    else {
        return Decision::Stay;
    };
    let Some((headroom, _)) = active.headroom() else {
        return Decision::Stay;
    };
    if 100.0 - headroom < threshold {
        return Decision::Stay;
    }
    let others = candidates(views, provider, false);
    match pick_best(&others) {
        Some(best) if best.headroom > headroom => Decision::Switch(best.id.clone()),
        _ => Decision::NoBetterAccount,
    }
}

/// The id of the best account other than the active one.
pub fn best_other(store: &Store, provider: Provider) -> Result<(String, String), String> {
    let views = runtime()?.block_on(collect_views(store, Some(provider), false))?;
    let others = candidates(&views, provider, false);
    pick_best(&others)
        .map(|best| (best.id.clone(), best.identity.clone()))
        .ok_or_else(|| format!("no other {} account with usable quota", provider.as_str()))
}

pub fn command(args: &[String]) -> Result<u8, String> {
    let mut threshold = None;
    let mut interval = Duration::from_secs(60);
    let mut once = false;
    let mut provider = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--threshold" => {
                threshold = Some(
                    next_value(args, &mut index, "--threshold")?
                        .parse::<f64>()
                        .ok()
                        .filter(|value| (1.0..=100.0).contains(value))
                        .ok_or("--threshold must be a percentage between 1 and 100")?,
                );
            }
            "--interval" => {
                interval = parse_interval(&next_value(args, &mut index, "--interval")?)?
            }
            "--provider" => {
                provider = Some(parse_provider(Some(&next_value(
                    args,
                    &mut index,
                    "--provider",
                )?))?);
            }
            "--once" => once = true,
            other => return Err(format!("unknown argument {other:?} for account auto")),
        }
        index += 1;
    }
    if provider == Some(Provider::Claude) {
        return Err("automatic Claude switching is disabled; stop Claude and all credential writers and switch manually with --offline-confirmed".to_owned());
    }
    if provider.is_none() {
        eprintln!(
            "aifuel: automatic Claude switching is disabled; switch manually after stopping Claude and all credential writers"
        );
    }
    let store = Store::from_environment()?;
    let threshold = match threshold {
        Some(value) => value,
        None => store.load()?.settings.auto_threshold_percent,
    };
    let runtime = runtime()?;
    let mut warnings = Vec::new();
    loop {
        warnings = autosave(&store, provider, &warnings);
        for candidate in PROVIDERS
            .into_iter()
            .filter(|p| *p != Provider::Claude && provider.is_none_or(|only| only == *p))
        {
            if let Err(error) = tick(&runtime, &store, candidate, threshold) {
                eprintln!("aifuel: auto {}: {error}", candidate.as_str());
            }
        }
        if once {
            return Ok(0);
        }
        std::thread::sleep(interval);
    }
}

fn tick(
    runtime: &tokio::runtime::Runtime,
    store: &Store,
    provider: Provider,
    threshold: f64,
) -> Result<(), String> {
    let views = runtime.block_on(collect_views(store, Some(provider), false))?;
    if views.is_empty() {
        return Ok(());
    }
    match decide(&views, provider, threshold) {
        Decision::Stay => println!(
            "{}: active account is under {threshold}% used.",
            provider.as_str()
        ),
        Decision::NoBetterAccount => {
            println!(
                "{}: active account is over {threshold}% used and no better account exists.",
                provider.as_str()
            );
        }
        Decision::Switch(id) => {
            let identity = views
                .iter()
                .find(|view| view.provider == provider && view.id == id)
                .ok_or("selected account is missing from quota results")?
                .identity
                .as_str();
            let report = switch::switch_checked(store, provider, &id, Some(identity), false)?;
            if let Some(saved) = &report.saved {
                println!(
                    "{}: saved the current login as {} ({}) before switching",
                    provider.as_str(),
                    saved.id,
                    saved.label
                );
            }
            println!(
                "{}: switched the default login to {}.",
                provider.as_str(),
                report.target.label
            );
            if report.managed_pending {
                println!(
                    "Managed Codex switch is pending; check `aifuel account codex-daemon status`."
                );
            } else if report.managed_followed {
                println!("Managed Codex sessions can reconnect to the new account.");
            } else {
                print_resume_hint(provider);
            }
        }
    }
    Ok(())
}

pub(super) fn parse_interval(value: &str) -> Result<Duration, String> {
    let (digits, unit) = match value.char_indices().find(|(_, c)| !c.is_ascii_digit()) {
        Some((at, _)) => value.split_at(at),
        None => (value, "s"),
    };
    let amount: u64 = digits
        .parse()
        .map_err(|_| format!("invalid interval {value:?}; use e.g. 60s or 5m"))?;
    let seconds = match unit {
        "s" => amount,
        "m" => amount * 60,
        "h" => amount * 3600,
        _ => return Err(format!("invalid interval {value:?}; use e.g. 60s or 5m")),
    };
    if seconds == 0 {
        return Err("--interval must be positive".to_owned());
    }
    Ok(Duration::from_secs(seconds))
}

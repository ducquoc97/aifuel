//! `aifuel account auto`: move the default login to the best account when
//! the active one is nearly out of quota.

mod background;
mod config;
mod event;
mod policy;
mod tick;

pub use background::spawn as spawn_background;
pub use config::{AutoRotate, DEFAULT_INTERVAL_SECONDS, INTERVAL_RANGE, MAX_THRESHOLD};
pub use tick::{Outcome, check};

#[cfg(test)]
mod tests;

use super::cli::{next_value, parse_provider, print_resume_hint, runtime};
use super::quota::{candidates, collect_views, pick_best};
use super::spec::{PROVIDERS, Provider};
use super::store::Store;
use std::time::Duration;

/// The id of the best account other than the active one.
pub fn best_other(store: &Store, provider: Provider) -> Result<String, String> {
    let views = runtime()?.block_on(collect_views(store, Some(provider), false))?;
    let others = candidates(&views, provider, false);
    pick_best(&others)
        .map(|best| best.id.clone())
        .ok_or_else(|| format!("no other {} account with usable quota", provider.as_str()))
}

pub fn command(args: &[String]) -> Result<u8, String> {
    let mut threshold = None;
    let mut interval = None;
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
                        .filter(|value| (0.0..=MAX_THRESHOLD).contains(value))
                        .ok_or("--threshold must be the percent remaining, 0 to 99")?,
                );
            }
            "--interval" => {
                interval = Some(parse_interval(&next_value(
                    args,
                    &mut index,
                    "--interval",
                )?)?)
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
    let store = Store::from_environment()?;
    store.ensure_rotation_allowed()?;
    let runtime = runtime()?;
    loop {
        for candidate in PROVIDERS
            .into_iter()
            .filter(|p| provider.is_none_or(|only| only == *p))
        {
            let max_age = match interval {
                Some(interval) => interval,
                None => store.auto_interval()?,
            };
            if let Err(error) = tick(&runtime, &store, candidate, threshold, max_age) {
                eprintln!("aifuel: auto {}: {error}", candidate.as_str());
            }
        }
        if once {
            return Ok(0);
        }
        std::thread::sleep(match interval {
            Some(interval) => interval,
            None => store.auto_interval()?,
        });
    }
}

/// Running the command is the opt-in, so `enabled` is not consulted; the
/// saved threshold and pool apply unless `--threshold` overrides it.
fn tick(
    runtime: &tokio::runtime::Runtime,
    store: &Store,
    provider: Provider,
    threshold: Option<f64>,
    max_age: Duration,
) -> Result<(), String> {
    let mut config = store.auto_rotate(provider)?;
    if let Some(threshold) = threshold {
        config.threshold_remaining = threshold;
    }
    let name = provider.as_str();
    let Some(outcome) = runtime.block_on(check(store, provider, &config, max_age))? else {
        return Ok(());
    };
    match outcome {
        Outcome::BackingOff => {
            println!("{name}: quota reads are rate limited; waiting for the next check.")
        }
        Outcome::Stayed => println!(
            "{name}: active account has more than {}% left.",
            config.threshold_remaining
        ),
        Outcome::NoBetterAccount => {
            println!("{name}: active account is low and no other account has more left.")
        }
        Outcome::Exhausted => println!("{name}: every account in the pool is out of quota."),
        Outcome::Raced => println!("{name}: the default login changed meanwhile; not switching."),
        Outcome::Switched(report) => {
            if let Some(saved) = &report.saved {
                println!(
                    "{name}: saved the current login as {} ({}) before switching",
                    saved.id, saved.label
                );
            }
            println!(
                "{name}: switched the default login to {}.",
                report.target.label
            );
            print_resume_hint(provider);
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
    if !INTERVAL_RANGE.contains(&seconds) {
        return Err(format!(
            "--interval must be {} to {} seconds",
            INTERVAL_RANGE.start(),
            INTERVAL_RANGE.end()
        ));
    }
    Ok(Duration::from_secs(seconds))
}

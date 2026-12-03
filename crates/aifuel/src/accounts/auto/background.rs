//! The dashboard's rotation loop: every enabled provider is checked once per
//! interval, with settings re-read each tick so UI changes apply at once.

use super::super::spec::PROVIDERS;
use super::super::store::Store;
use super::DEFAULT_INTERVAL_SECONDS;
use super::tick::{Outcome, check};
use std::collections::BTreeSet;
use std::time::Duration;

pub fn spawn() {
    if let Err(error) = Store::from_environment().and_then(|store| store.ensure_rotation_allowed())
    {
        eprintln!("aifuel: auto-rotate not started: {error}");
        return;
    }
    let _ = std::thread::Builder::new()
        .name("aifuel-auto-rotate".to_owned())
        .spawn(run);
}

fn run() {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        eprintln!("aifuel: auto-rotate unavailable: could not start its runtime");
        return;
    };
    let mut announced = BTreeSet::new();
    loop {
        let wait = match Store::from_environment() {
            Ok(store) => {
                tick(&runtime, &store, &mut announced);
                store.auto_interval().unwrap_or(default_interval())
            }
            Err(error) => {
                eprintln!("aifuel: auto-rotate: {error}");
                default_interval()
            }
        };
        std::thread::sleep(wait);
    }
}

fn default_interval() -> Duration {
    Duration::from_secs(DEFAULT_INTERVAL_SECONDS)
}

fn tick(
    runtime: &tokio::runtime::Runtime,
    store: &Store,
    announced: &mut BTreeSet<super::super::spec::Provider>,
) {
    let Ok(max_age) = store.auto_interval() else {
        return;
    };
    for provider in PROVIDERS {
        let config = match store.auto_rotate(provider) {
            Ok(config) if config.enabled => config,
            _ => continue,
        };
        let name = provider.as_str();
        match runtime.block_on(check(store, provider, &config, max_age)) {
            Ok(Some(Outcome::Switched(report))) => {
                announced.remove(&provider);
                eprintln!(
                    "aifuel: auto-rotate {name}: switched to {}",
                    report.target.label
                );
            }
            Ok(Some(Outcome::Exhausted)) => {
                if announced.insert(provider) {
                    eprintln!("aifuel: auto-rotate {name}: every account is out of quota");
                }
            }
            Ok(_) => {
                announced.remove(&provider);
            }
            Err(error) => eprintln!("aifuel: auto-rotate {name}: {error}"),
        }
    }
}

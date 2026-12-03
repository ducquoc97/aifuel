//! Per-provider auto-rotation settings, stored in `accounts.json`.

use super::super::spec::Provider;
use super::super::store::Store;
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const DEFAULT_THRESHOLD: f64 = 5.0;
pub const MAX_THRESHOLD: f64 = 99.0;
pub const DEFAULT_INTERVAL_SECONDS: u64 = 30;
pub const INTERVAL_RANGE: std::ops::RangeInclusive<u64> = 10..=3600;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoRotate {
    /// Never switch unless the user opted in.
    pub enabled: bool,
    /// Switch away when the tightest window has this much or less left.
    pub threshold_remaining: f64,
    /// Account ids allowed as rotation targets; None means every account.
    pub pool: Option<Vec<String>>,
}

impl Default for AutoRotate {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold_remaining: DEFAULT_THRESHOLD,
            pool: None,
        }
    }
}

impl AutoRotate {
    pub fn allows(&self, id: &str) -> bool {
        self.pool
            .as_ref()
            .is_none_or(|pool| pool.iter().any(|member| member == id))
    }

    /// Reject what the policy could not honor; `known` are the provider's
    /// registered account ids.
    pub fn validate(&self, known: &[String]) -> Result<(), String> {
        if !(0.0..=MAX_THRESHOLD).contains(&self.threshold_remaining) {
            return Err(format!(
                "threshold_remaining must be between 0 and {MAX_THRESHOLD}"
            ));
        }
        if let Some(unknown) = self
            .pool
            .iter()
            .flatten()
            .find(|id| !known.iter().any(|k| k == *id))
        {
            return Err(format!("unknown account {unknown:?} in the pool"));
        }
        Ok(())
    }
}

impl Store {
    pub fn auto_rotate(&self, provider: Provider) -> Result<AutoRotate, String> {
        Ok(self
            .load()?
            .settings
            .auto
            .get(&provider)
            .cloned()
            .unwrap_or_default())
    }

    pub fn auto_interval(&self) -> Result<Duration, String> {
        Ok(Duration::from_secs(
            self.load()?.settings.auto_interval_seconds,
        ))
    }

    /// Validate and save one provider's settings, and the shared check
    /// interval when given.
    pub fn set_auto_rotate(
        &self,
        provider: Provider,
        config: AutoRotate,
        interval_seconds: Option<u64>,
    ) -> Result<(), String> {
        if let Some(seconds) = interval_seconds
            && !INTERVAL_RANGE.contains(&seconds)
        {
            return Err(format!(
                "interval_seconds must be between {} and {}",
                INTERVAL_RANGE.start(),
                INTERVAL_RANGE.end()
            ));
        }
        let _lock = self.lock()?;
        let mut index = self.load()?;
        let known: Vec<String> = index
            .accounts
            .iter()
            .filter(|account| account.provider == provider)
            .map(|account| account.id.clone())
            .collect();
        config.validate(&known)?;
        index.settings.auto.insert(provider, config);
        if let Some(seconds) = interval_seconds {
            index.settings.auto_interval_seconds = seconds;
        }
        self.save(&index)
    }
}

impl Store {
    /// Debug builds are what developers and tests run, and they must never
    /// rotate a real login: they only do so when the home and config dir
    /// both sit under `AIFUEL_ISOLATED_ROOT`. Release builds always may.
    pub fn ensure_rotation_allowed(&self) -> Result<(), String> {
        // Unit tests only ever hold scratch stores (`Store::from_environment` is
        // refused under cfg(test)).
        if !cfg!(debug_assertions) || cfg!(test) {
            return Ok(());
        }
        let root = std::env::var_os("AIFUEL_ISOLATED_ROOT")
            .map(std::path::PathBuf::from)
            .filter(|root| root.is_absolute());
        match root {
            Some(root) if self.home.starts_with(&root) && self.config_dir.starts_with(&root) => {
                Ok(())
            }
            _ => Err(
                "auto-rotation is off in debug builds unless the home and config dir \
                      are inside AIFUEL_ISOLATED_ROOT"
                    .to_owned(),
            ),
        }
    }
}

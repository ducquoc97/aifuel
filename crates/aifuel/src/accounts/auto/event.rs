//! The last auto-rotation event per provider, shared by every runner and
//! shown by the dashboard.

use super::super::fsutil::write_private;
use super::super::spec::Provider;
use super::super::store::Store;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Unix seconds.
    pub at: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exhausted: bool,
    /// Unix seconds when the soonest pool account comes back, when exhausted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_reset: Option<f64>,
}

impl Event {
    pub fn switched(from: Option<String>, to: String) -> Self {
        Self {
            at: now(),
            from,
            to: Some(to),
            exhausted: false,
            next_reset: None,
        }
    }

    pub fn exhausted(next_reset: Option<f64>) -> Self {
        Self {
            at: now(),
            from: None,
            to: None,
            exhausted: true,
            next_reset,
        }
    }
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

impl Store {
    fn events_path(&self) -> std::path::PathBuf {
        self.config_dir.join("auto-events.json")
    }

    pub fn auto_events(&self) -> BTreeMap<Provider, Event> {
        std::fs::read_to_string(self.events_path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Record (or with None, clear) a provider's last event. Callers hold the lock.
    pub fn set_auto_event(&self, provider: Provider, event: Option<Event>) -> Result<(), String> {
        let mut events = self.auto_events();
        match event {
            Some(event) => events.insert(provider, event),
            None => events.remove(&provider),
        };
        let bytes = serde_json::to_vec_pretty(&events).map_err(|error| error.to_string())?;
        write_private(&self.events_path(), &bytes)
    }
}

//! The last quota that was read live for each account, kept so a login that
//! can no longer be read live still shows its most recent known numbers, with
//! their age. Local file only; it holds percentages, never credentials.

use super::fsutil::write_private;
use aifuel_core::{ProviderStatus, ProviderUsage, QuotaWindow};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize)]
struct Saved {
    at: i64,
    plan: Option<String>,
    windows: Vec<QuotaWindow>,
}

fn path(config_dir: &Path, identity: &str) -> PathBuf {
    let name: String = Sha256::digest(identity.as_bytes())
        .iter()
        .take(12)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    config_dir
        .join("accounts/last-usage")
        .join(format!("{name}.json"))
}

/// Remember a live reading. Failures are ignored: this is only a convenience.
pub(super) fn save(config_dir: &Path, identity: &str, usage: &ProviderUsage, now: i64) {
    if usage.status != ProviderStatus::Ok
        || usage.windows.is_empty()
        || usage.source.as_deref() == Some("cache")
    {
        return;
    }
    let saved = Saved {
        at: now,
        plan: usage.plan.clone(),
        windows: usage.windows.clone(),
    };
    if let Ok(bytes) = serde_json::to_vec(&saved) {
        let _ = write_private(&path(config_dir, identity), &bytes);
    }
}

/// Replace a failed reading with the saved one. `None` when nothing usable is
/// saved. Windows that have reset since are dropped, as their numbers are void.
pub(super) fn stand_in(
    config_dir: &Path,
    identity: &str,
    failed: &ProviderUsage,
    now: i64,
) -> Option<ProviderUsage> {
    let saved: Saved =
        serde_json::from_slice(&std::fs::read(path(config_dir, identity)).ok()?).ok()?;
    let windows: Vec<QuotaWindow> = saved
        .windows
        .into_iter()
        .filter(|window| window.resets_at.is_none_or(|at| at > now as f64))
        .collect();
    if windows.is_empty() {
        return None;
    }
    let minutes = (now - saved.at).max(0) / 60;
    let age = match minutes {
        0..60 => format!("{minutes}m"),
        60..1440 => format!("{}h", minutes / 60),
        _ => format!("{}d", minutes / 1440),
    };
    let mut usage = failed.clone();
    usage.status = ProviderStatus::Ok;
    usage.plan = saved.plan.or(usage.plan);
    usage.windows = windows;
    usage.detail = Some(format!(
        "Cached {age} ago - {}",
        failed.detail.as_deref().unwrap_or("live usage unavailable")
    ));
    Some(usage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aifuel_core::ProviderKey;

    fn dir() -> PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "aifuel-last-usage-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn live(resets_at: f64) -> ProviderUsage {
        let mut usage = ProviderUsage::error(ProviderKey::Claude, "x");
        usage.status = ProviderStatus::Ok;
        usage.detail = None;
        usage.windows = vec![QuotaWindow::new(
            "5h",
            "5h",
            Some(40.0),
            None,
            Some(resets_at),
        )];
        usage
    }

    #[test]
    fn a_failed_reading_shows_the_saved_one_with_its_age() {
        let dir = dir();
        save(&dir, "ann", &live(10_000.0), 1_000);
        let failed = ProviderUsage::error(ProviderKey::Claude, "session expired");
        let shown = stand_in(&dir, "ann", &failed, 1_000 + 12 * 60).unwrap();
        assert_eq!(shown.status, ProviderStatus::Ok);
        assert_eq!(shown.windows.len(), 1);
        assert_eq!(
            shown.detail.as_deref(),
            Some("Cached 12m ago - session expired")
        );
    }

    #[test]
    fn windows_that_reset_since_are_dropped_and_other_accounts_are_separate() {
        let dir = dir();
        save(&dir, "ann", &live(2_000.0), 1_000);
        let failed = ProviderUsage::error(ProviderKey::Claude, "session expired");
        assert!(stand_in(&dir, "ann", &failed, 3_000).is_none());
        assert!(stand_in(&dir, "bob", &failed, 1_100).is_none());
    }
}

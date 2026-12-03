//! The pure rotation policy.

use super::super::quota::{AccountView, Candidate, pick_best};
use super::super::spec::Provider;
use super::config::AutoRotate;

#[derive(Debug, PartialEq)]
pub enum Decision {
    Stay,
    Switch(String),
    /// The active account is low and nothing else is better, but some quota
    /// is left on it.
    NoCandidate,
    /// The active account is out and so is everything in the pool.
    /// `next_reset` is when the soonest of them comes back, when known.
    Exhausted {
        next_reset: Option<f64>,
    },
}

/// Switch when the active account's tightest window is at or under the
/// threshold and a pool account with strictly more remaining exists. The
/// strict gain is what stops two low accounts from trading places forever,
/// and what keeps rotation going while any account still has quota.
pub fn decide(views: &[AccountView], provider: Provider, config: &AutoRotate) -> Decision {
    let Some(active) = views
        .iter()
        .find(|view| view.provider == provider && view.active)
    else {
        return Decision::Stay;
    };
    let Some((remaining, _)) = active.headroom() else {
        return Decision::Stay;
    };
    if remaining > config.threshold_remaining {
        return Decision::Stay;
    }
    let others: Vec<Candidate> = views
        .iter()
        .filter(|view| view.provider == provider && !view.active && config.allows(&view.id))
        .filter_map(|view| {
            let (headroom, resets_at) = view.headroom()?;
            (headroom > 0.0).then(|| Candidate {
                id: view.id.clone(),
                headroom,
                resets_at,
            })
        })
        .collect();
    match pick_best(&others) {
        Some(best) if best.headroom > remaining => Decision::Switch(best.id.clone()),
        _ if remaining <= 0.0 => Decision::Exhausted {
            next_reset: views
                .iter()
                .filter(|view| {
                    view.provider == provider && (view.active || config.allows(&view.id))
                })
                .filter_map(|view| view.headroom()?.1)
                .min_by(f64::total_cmp),
        },
        _ => Decision::NoCandidate,
    }
}

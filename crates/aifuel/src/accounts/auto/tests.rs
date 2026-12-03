use super::super::ops::snapshot_default;
use super::super::quota::AccountView;
use super::super::spec::Provider;
use super::super::tests::{scratch, view, window, write_claude_login};
use super::config::AutoRotate;
use super::policy::{Decision, decide};
use super::tick::{Outcome, step};

fn on(threshold: f64, pool: Option<&[&str]>) -> AutoRotate {
    AutoRotate {
        enabled: true,
        threshold_remaining: threshold,
        pool: pool.map(|ids| ids.iter().map(|id| (*id).to_owned()).collect()),
    }
}

fn left(id: &str, active: bool, remaining: f64) -> AccountView {
    view(id, active, true, vec![window(remaining, 1.0)])
}

fn pick(views: &[AccountView], config: &AutoRotate) -> Decision {
    decide(views, Provider::Claude, config)
}

#[test]
fn stays_while_the_active_account_has_more_than_the_threshold() {
    let views = [left("a", true, 6.0), left("b", false, 90.0)];
    assert_eq!(pick(&views, &on(5.0, None)), Decision::Stay);
    assert_eq!(
        pick(&views, &on(6.0, None)),
        Decision::Switch("b".into()),
        "the threshold itself already counts as low"
    );
}

#[test]
fn rotates_through_the_pool_and_never_ping_pongs_between_two_low_accounts() {
    let active_a = [
        left("a", true, 3.0),
        left("b", false, 2.0),
        left("c", false, 40.0),
    ];
    assert_eq!(
        pick(&active_a, &on(5.0, None)),
        Decision::Switch("c".into())
    );

    // Everyone is low: only a strict gain justifies another switch.
    let low = [left("a", true, 2.0), left("b", false, 4.0)];
    assert_eq!(pick(&low, &on(5.0, None)), Decision::Switch("b".into()));
    let low = [left("a", false, 2.0), left("b", true, 4.0)];
    assert_eq!(pick(&low, &on(5.0, None)), Decision::NoCandidate);
}

#[test]
fn stops_only_when_the_whole_pool_is_out() {
    let out = [left("a", true, 0.0), left("b", false, 0.0)];
    assert_eq!(pick(&out, &on(5.0, None)), Decision::Exhausted);
    let one_left = [left("a", true, 0.0), left("b", false, 1.0)];
    assert_eq!(
        pick(&one_left, &on(5.0, None)),
        Decision::Switch("b".into())
    );
}

#[test]
fn a_restricted_pool_is_the_only_target_set_and_an_empty_pool_is_not_all() {
    let views = [
        left("a", true, 1.0),
        left("b", false, 90.0),
        left("c", false, 50.0),
    ];
    assert_eq!(
        pick(&views, &on(5.0, Some(&["c"]))),
        Decision::Switch("c".into())
    );
    assert_eq!(pick(&views, &on(5.0, Some(&[]))), Decision::NoCandidate);
    // An active login outside the pool is still left when low.
    assert_eq!(
        pick(&views, &on(5.0, Some(&["b"]))),
        Decision::Switch("b".into())
    );
}

#[test]
fn broken_logins_are_never_targets() {
    let views = [
        left("a", true, 1.0),
        view("b", false, false, vec![window(100.0, 1.0)]),
    ];
    assert_eq!(pick(&views, &on(5.0, None)), Decision::NoCandidate);
}

fn two_accounts() -> (super::super::store::Store, Vec<AccountView>) {
    let store = scratch();
    write_claude_login(&store, "u-a", "a@example.com", "ta");
    snapshot_default(&store, Provider::Claude, None).unwrap();
    write_claude_login(&store, "u-b", "b@example.com", "tb");
    snapshot_default(&store, Provider::Claude, None).unwrap();
    super::super::switch::switch(&store, Provider::Claude, "a").unwrap();
    (store, vec![left("a", true, 2.0), left("b", false, 80.0)])
}

#[test]
fn a_second_runner_with_the_same_stale_view_cannot_switch_twice() {
    let (store, views) = two_accounts();
    let config = on(5.0, None);
    assert!(matches!(
        step(&store, Provider::Claude, &config, &views).unwrap(),
        Outcome::Switched(_)
    ));
    assert_eq!(store.active(Provider::Claude).unwrap().unwrap().id, "b");
    assert!(matches!(
        step(&store, Provider::Claude, &config, &views).unwrap(),
        Outcome::Raced
    ));
    assert_eq!(store.active(Provider::Claude).unwrap().unwrap().id, "b");

    let event = store.auto_events()[&Provider::Claude].clone();
    assert_eq!(event.from.as_deref(), Some("a@example.com"));
    assert_eq!(event.to.as_deref(), Some("b@example.com"));
}

#[test]
fn rate_limited_quota_is_never_acted_on() {
    let (store, mut views) = two_accounts();
    views[0].backing_off = true;
    assert!(matches!(
        step(&store, Provider::Claude, &on(5.0, None), &views).unwrap(),
        Outcome::BackingOff
    ));
    assert_eq!(store.active(Provider::Claude).unwrap().unwrap().id, "a");
}

#[test]
fn exhaustion_is_recorded_once_and_cleared_when_quota_returns() {
    let (store, _) = two_accounts();
    let config = on(5.0, None);
    let out = [left("a", true, 0.0), left("b", false, 0.0)];
    step(&store, Provider::Claude, &config, &out).unwrap();
    let first = store.auto_events()[&Provider::Claude].at;
    step(&store, Provider::Claude, &config, &out).unwrap();
    assert_eq!(store.auto_events()[&Provider::Claude].at, first);
    let back = [left("a", true, 50.0), left("b", false, 0.0)];
    step(&store, Provider::Claude, &config, &back).unwrap();
    assert!(store.auto_events().get(&Provider::Claude).is_none());
}

#[test]
fn settings_are_validated_and_follow_account_removal_and_rename() {
    let (store, _) = two_accounts();
    assert!(
        store
            .set_auto_rotate(Provider::Claude, on(100.0, None), None)
            .is_err()
    );
    assert!(
        store
            .set_auto_rotate(Provider::Claude, on(5.0, Some(&["ghost"])), None)
            .is_err()
    );
    assert!(
        store
            .set_auto_rotate(Provider::Claude, on(5.0, None), Some(9))
            .is_err()
    );
    store
        .set_auto_rotate(Provider::Claude, on(5.0, Some(&["a", "b"])), Some(45))
        .unwrap();
    assert_eq!(store.auto_interval().unwrap().as_secs(), 45);
    store.rename(Some(Provider::Claude), "b", "bee").unwrap();
    {
        let _lock = store.lock().unwrap();
        store.remove(Provider::Claude, "a").unwrap();
    }
    assert_eq!(
        store.auto_rotate(Provider::Claude).unwrap().pool,
        Some(vec!["bee".to_owned()])
    );
}

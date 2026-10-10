//! One retry schedule for the node, `ctl` and the Workers (REVIEW-AZCTL-2026-10 D5): the
//! schedules written by hand before reproduce exactly, so their callers can switch without a
//! behaviour change.

use core::time::Duration;

use crate::retry::Backoff;

const MS: Duration = Duration::from_millis(1);

#[test]
fn the_first_try_waits_nothing_and_the_tries_run_out() {
    let b = Backoff::doubling(Duration::from_secs(1), Duration::from_secs(30), 3);
    assert_eq!(b.before(0), Some(Duration::ZERO));
    assert_eq!(b.before(1), Some(Duration::from_secs(1)));
    assert_eq!(b.before(2), Some(Duration::from_secs(2)));
    assert_eq!(b.before(3), None, "three tries in all");
}

#[test]
fn a_doubling_wait_stops_at_its_cap_and_never_overflows() {
    let b = Backoff::doubling(Duration::from_secs(1), Duration::from_secs(60), u32::MAX);
    assert_eq!(b.before(7), Some(Duration::from_secs(60)));
    assert_eq!(b.before(40), Some(Duration::from_secs(60)));
    assert_eq!(b.after_failures(u32::MAX), Duration::from_secs(60));
}

#[test]
fn it_reproduces_the_supervisors_restart_wait() {
    // azinit/src/init/supervisor.rs: Duration::from_secs((1u64 << failures.min(6)).min(60))
    let b = Backoff::doubling(Duration::from_secs(1), Duration::from_secs(60), u32::MAX);
    for failures in 0..20u32 {
        let by_hand = Duration::from_secs((1u64 << failures.min(6)).min(60));
        assert_eq!(
            b.after_failures(failures),
            by_hand,
            "after {failures} failures"
        );
    }
}

#[test]
fn it_reproduces_the_raft_proposals_retry_wait() {
    // azinit/src/s3d/mod.rs propose / at_leader: 4 tries, 200 ms x attempt before each retry
    let b = Backoff::linear(200 * MS, Duration::from_secs(60), 4);
    for attempt in 0..4u32 {
        let by_hand = if attempt > 0 {
            Duration::from_millis(200 * u64::from(attempt))
        } else {
            Duration::ZERO
        };
        assert_eq!(b.before(attempt), Some(by_hand), "attempt {attempt}");
    }
    assert_eq!(b.before(4), None);
}

#[test]
fn it_reproduces_inits_metadata_wait() {
    // azinit/src/init/mod.rs: for attempt in 1..=10 { ...; sleep(attempt.min(5) s) }
    let b = Backoff::linear(Duration::from_secs(1), Duration::from_secs(5), 10);
    for attempt in 1..=10u32 {
        let by_hand = Duration::from_secs(u64::from(attempt.min(5)));
        assert_eq!(b.after_failures(attempt - 1), by_hand, "attempt {attempt}");
    }
}

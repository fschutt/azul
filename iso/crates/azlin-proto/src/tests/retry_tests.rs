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

// ---- RF30 4d: the pace of a loop and the cap on a reaction ------------------------------------------

use crate::retry::{Attempt, Cap, CapWindow, Pacer};
use crate::units::{Millis, Secs};

fn ms(n: u64) -> Millis {
    Millis::new(n)
}

/// B2-1: a failed try waits out its backoff whatever else happens, the wait doubles up to the cap,
/// and a success forgets the failures but still keeps the minimum gap.
#[test]
fn rf30_a_failed_try_waits_out_its_backoff_whatever_else_happens() {
    let b = Backoff::doubling(Duration::from_secs(1), Duration::from_secs(8), u32::MAX);
    let mut p = Pacer::new(b, Secs::new(1));
    assert!(p.ready(ms(0)), "the first try starts at once");
    p.failed(ms(0));
    assert_eq!((p.failures(), p.not_before()), (1, ms(1_000)));
    assert!(!p.ready(ms(999)) && p.ready(ms(1_000)));
    assert_eq!(p.wait(ms(400)), ms(600));
    p.failed(ms(1_000));
    assert_eq!(p.not_before(), ms(3_000), "the second failure waits 2 s");
    p.failed(ms(3_000));
    assert_eq!(p.not_before(), ms(7_000), "the third waits 4 s");
    p.failed(ms(7_000));
    p.failed(ms(15_000));
    p.failed(ms(23_000));
    assert_eq!(p.not_before(), ms(31_000), "the wait stops at the cap, 8 s");
    p.succeeded(ms(40_000));
    assert_eq!((p.failures(), p.not_before()), (0, ms(41_000)));
    assert!(
        !p.ready(ms(40_500)),
        "after a success the minimum gap still holds"
    );
    p.failed(ms(41_000));
    assert_eq!(
        p.not_before(),
        ms(42_000),
        "the backoff starts again from its first wait"
    );
}

/// The minimum gap floors a short backoff, and a huge `now` does not overflow.
#[test]
fn rf30_the_minimum_gap_floors_the_backoff_and_time_never_overflows() {
    let b = Backoff::doubling(Duration::from_millis(100), Duration::from_secs(1), u32::MAX);
    let mut p = Pacer::new(b, Secs::new(2));
    p.failed(ms(0));
    assert_eq!(p.not_before(), ms(2_000), "100 ms is below the 2 s gap");
    let late = ms(u64::MAX - 10);
    p.failed(late);
    assert_eq!(p.not_before(), ms(u64::MAX), "saturates");
    assert!(!p.ready(late) && p.wait(late) == ms(10));
    for _ in 0..70 {
        p.failed(late);
    }
    assert!(p.failures() >= 70);
}

/// "At most 3 per 15 minutes": the fourth within the window is capped and says when the oldest
/// leaves; the window slides; a clock that steps back does not let one more through; a cap of
/// zero never allows; the window never holds more than `max`.
#[test]
fn rf30_a_cap_allows_max_per_window_and_says_when() {
    let cap = Cap {
        per: Secs::mins(15),
        max: 3,
    };
    let mut w = CapWindow::new();
    assert_eq!(w.attempt(cap, ms(0)), Attempt::Go);
    assert_eq!(w.attempt(cap, ms(1_000)), Attempt::Go);
    assert_eq!(w.attempt(cap, ms(2_000)), Attempt::Go);
    assert_eq!(
        w.attempt(cap, ms(3_000)),
        Attempt::Capped {
            retry_after: Secs::new(897)
        },
        "the first leaves at 900 s: 897 s after t = 3 s"
    );
    assert_eq!(w.used(cap, ms(3_000)), 3, "a capped attempt is not counted");
    assert_eq!(
        w.attempt(cap, ms(900_000)),
        Attempt::Go,
        "the oldest has left"
    );
    assert_eq!(w.used(cap, ms(900_000)), 3);
    // the clock stepped back: stamps from the future count, nothing more gets through
    assert!(matches!(w.attempt(cap, ms(10)), Attempt::Capped { .. }));
    let never = Cap {
        per: Secs::mins(1),
        max: 0,
    };
    assert_eq!(
        CapWindow::new().attempt(never, ms(5)),
        Attempt::Capped {
            retry_after: Secs::new(60)
        }
    );
}

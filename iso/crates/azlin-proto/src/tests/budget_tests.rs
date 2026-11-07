//! RF30 4a: a transfer is judged against its budget with the clock passed in, so every case here
//! runs without a sleep.

use crate::budget::{Budget, Meter, Over, RATE_WINDOW};
use crate::units::{ByteSize, Millis, Secs, Throughput};

fn ms(n: u64) -> Millis {
    Millis::new(n)
}

fn b(n: u64) -> ByteSize {
    ByteSize::new(n)
}

fn budget() -> Budget {
    Budget {
        idle: Secs::new(10),
        total: Some(Secs::new(30)),
        floor: None,
        window: RATE_WINDOW,
        grace: Secs::new(10),
        max: ByteSize::kib(1),
    }
}

#[test]
fn a_transfer_over_its_max_is_too_big() {
    let mut m = Meter::new(budget(), ms(0));
    assert_eq!(m.took(b(1000), ms(1)), Ok(()));
    assert_eq!(m.took(b(24), ms(2)), Ok(()), "exactly the max is within it");
    assert_eq!(m.took(b(1), ms(3)), Err(Over::TooBig));
    assert_eq!(m.carried(), b(1025));
}

#[test]
fn silence_is_idle_and_a_byte_resets_it() {
    let mut m = Meter::new(budget(), ms(0));
    assert_eq!(
        m.waited(ms(10_000)),
        Ok(()),
        "exactly the idle is within it"
    );
    assert_eq!(m.waited(ms(10_001)), Err(Over::Idle));
    assert_eq!(m.took(b(1), ms(9_000)), Ok(()));
    assert_eq!(m.waited(ms(18_000)), Ok(()));
    assert_eq!(m.waited(ms(19_001)), Err(Over::Idle));
    // a zero-byte read is no progress
    assert_eq!(m.took(b(0), ms(19_000)), Ok(()));
    assert_eq!(m.waited(ms(19_001)), Err(Over::Idle));
}

#[test]
fn the_total_limits_the_whole_even_while_bytes_keep_coming() {
    let mut m = Meter::new(budget(), ms(0));
    assert_eq!(m.took(b(1), ms(29_000)), Ok(()));
    assert_eq!(m.took(b(1), ms(30_000)), Ok(()));
    assert_eq!(m.took(b(1), ms(30_001)), Err(Over::Total));
    assert_eq!(m.waited(ms(30_001)), Err(Over::Total));
    // none: no limit but the others
    let open = Budget {
        total: None,
        idle: Secs::new(1_000_000),
        max: ByteSize::MAX,
        ..budget()
    };
    let mut m = Meter::new(open, ms(0));
    assert_eq!(m.took(b(1), ms(100_000_000)), Ok(()));
}

/// The slow-loris: one byte a second never trips the idle limit; the floor judges it, once the
/// grace has passed and a window is full.
#[test]
fn a_trickle_is_too_slow_after_the_grace_and_a_fast_transfer_never_is() {
    let floor = Budget {
        idle: Secs::new(60),
        total: None,
        floor: Some(Throughput::bytes_per_sec(1000)),
        window: RATE_WINDOW,
        grace: Secs::new(10),
        max: ByteSize::MAX,
    };
    let mut slow = Meter::new(floor, ms(0));
    let mut over = None;
    for t in 1..=20u64 {
        if let Err(o) = slow.took(b(1), ms(t * 1000)) {
            over = Some((t, o));
            break;
        }
    }
    assert_eq!(
        over,
        Some((10, Over::TooSlow)),
        "the window at 5 s is inside the grace; the one at 10 s is judged"
    );
    let mut fast = Meter::new(floor, ms(0));
    for t in 1..=40u64 {
        assert_eq!(fast.took(b(2000), ms(t * 1000)), Ok(()), "t = {t}");
    }
    // a stall inside a full window is caught by the timer too
    let mut stalled = Meter::new(floor, ms(0));
    assert_eq!(stalled.took(b(100), ms(1_000)), Ok(()));
    assert_eq!(stalled.waited(ms(12_000)), Err(Over::TooSlow));
    // a floor of none never calls a quiet window slow
    let quiet = Meter::new(
        Budget {
            floor: None,
            ..floor
        },
        ms(0),
    );
    assert_eq!(quiet.waited(ms(50_000)), Ok(()));
    assert_eq!(RATE_WINDOW, Secs::new(5));
}

#[test]
fn time_and_sizes_at_the_extremes_do_not_overflow() {
    let mut m = Meter::new(budget(), ms(u64::MAX - 5));
    assert_eq!(m.took(ByteSize::MAX, ms(u64::MAX)), Err(Over::TooBig));
    assert_eq!(m.took(ByteSize::MAX, ms(u64::MAX)), Err(Over::TooBig));
    // time that goes backwards is no elapsed time
    let m = Meter::new(budget(), ms(100));
    assert_eq!(m.waited(ms(0)), Ok(()));
    for o in [Over::Idle, Over::Total, Over::TooSlow, Over::TooBig] {
        assert!(!o.name().is_empty());
    }
}

/// REVIEW28 B6-1 (the S3 front's per-minute judgement, kept when `Pace` became the `Meter`): a rate is
/// judged over the budget's own window. A client that sends 480 KiB in bursts 30 s apart (16 KiB/s)
/// against an 8 KiB/s floor is never slow over a minute, though every 5 s window of its silence
/// would be; the same client against the cluster's 5 s window is cut. A crawl of 1 KiB every 59 s
/// is cut at the end of its first minute after the grace.
#[test]
fn a_budget_judges_the_rate_over_its_own_window() {
    let minute = Budget {
        idle: Secs::new(60),
        total: None,
        floor: Some(Throughput::kib_per_sec(8)),
        window: Secs::new(60),
        grace: Secs::new(60),
        max: ByteSize::MAX,
    };
    // bursts of 480 KiB every 30 s, for ten minutes: never cut, whatever the timer says between
    let mut bursts = Meter::new(minute, ms(0));
    for t in 1..=20u64 {
        assert_eq!(
            bursts.waited(ms(t * 30_000 - 1)),
            Ok(()),
            "silence before burst {t}"
        );
        assert_eq!(
            bursts.took(b(480 * 1024), ms(t * 30_000)),
            Ok(()),
            "burst {t}"
        );
    }
    // the same bursts judged over 5 s windows are slow in the silence
    let short = Budget {
        window: RATE_WINDOW,
        ..minute
    };
    let mut quick = Meter::new(short, ms(0));
    assert_eq!(quick.took(b(480 * 1024), ms(30_000)), Ok(()));
    assert_eq!(quick.waited(ms(70_000)), Err(Over::TooSlow));
    // a byte-ish crawl every 59 s: the idle limit never fires, the minute's window judges it
    let mut crawl = Meter::new(minute, ms(0));
    assert_eq!(crawl.took(b(1024), ms(59_000)), Ok(()), "inside the grace");
    assert_eq!(crawl.took(b(1024), ms(118_000)), Err(Over::TooSlow));
}

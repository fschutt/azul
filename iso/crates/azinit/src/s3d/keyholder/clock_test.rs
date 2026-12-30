use azlin_keys::SystemClockSeam;

use super::*;

const NOW: u64 = 1_760_000_000;

fn at(now: Result<u64, ClockError>) -> OwnClock {
    OwnClock::of_a_test(SystemClockSeam::new(move || now.map(UnixTime::from_secs)))
}

#[test]
fn a_time_counts_for_ten_minutes_before_and_after_the_own_one() {
    let clock = at(Ok(NOW));
    for near in [NOW - 600, NOW - 1, NOW, NOW + 1, NOW + 600] {
        assert_eq!(clock.agrees(LeaderTime::from_secs(near)), Ok(()), "{near}");
    }
    for asked in [0, NOW - 601, NOW + 601, NOW + 7 * 24 * 60 * 60, u64::MAX] {
        let far = AnotherTime::TooFar { asked, own: NOW };
        assert_eq!(clock.agrees(LeaderTime::from_secs(asked)), Err(far));
    }
}

/// A clock that cannot be read says neither yes nor "now".
#[test]
fn without_a_clock_no_time_counts() {
    let clock = at(Err(ClockError::Unreadable));
    let why = AnotherTime::NoClock(ClockError::Unreadable);
    assert_eq!(clock.agrees(LeaderTime::from_secs(NOW)), Err(why));
}

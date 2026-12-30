//! The two clocks.

use super::*;
use crate::testing::{ms, steady};

#[test]
fn a_moment_belongs_to_the_second_it_is_in() {
    assert_eq!(
        WallTime::from_millis(ms(10_000)).whole_secs(),
        LeaderTime::from_secs(10)
    );
    assert_eq!(
        WallTime::from_millis(ms(10_999)).whole_secs(),
        LeaderTime::from_secs(10)
    );
    assert_eq!(
        WallTime::from_leader(LeaderTime::from_secs(10)),
        WallTime::from_millis(ms(10_000))
    );
    // The largest second of the log does not wrap around.
    assert_eq!(
        WallTime::from_leader(LeaderTime::from_secs(u64::MAX)),
        WallTime::from_millis(ms(u64::MAX))
    );
}

#[test]
fn an_offset_has_a_side() {
    let (early, late) = (
        WallTime::from_millis(ms(1_000)),
        WallTime::from_millis(ms(1_500)),
    );
    assert_eq!(late.seen_from(early), Offset::Ahead(ms(500)));
    assert_eq!(early.seen_from(late), Offset::Behind(ms(500)));
    assert_eq!(early.seen_from(early), Offset::Ahead(ms(0)));
    assert_eq!(late.seen_from(early).size(), early.seen_from(late).size());
}

#[test]
fn a_steady_clock_that_shows_less_is_another_clock() {
    assert_eq!(steady(700).since(steady(200)), Elapsed::Passed(ms(500)));
    assert_eq!(steady(700).since(steady(700)), Elapsed::Passed(ms(0)));
    assert_eq!(steady(200).since(steady(700)), Elapsed::NotTheSameClock);
}

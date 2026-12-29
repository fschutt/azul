//! Which dates of another device say when something was written.

use chrono::{Duration, NaiveDate};

use super::*;

const NOW: u64 = 1_798_000_000_000;

#[test]
fn a_date_says_something_up_to_a_little_after_now() {
    for (written, says) in [
        (0, Dated::Honest),
        (NOW, Dated::Honest),
        (NOW + AHEAD_MS, Dated::Honest),
        (NOW + AHEAD_MS + 1, Dated::StillToCome),
        (u64::MAX, Dated::StillToCome),
    ] {
        assert_eq!(dated(written, NOW), says, "{written}");
    }
    assert_eq!(dated(u64::MAX, u64::MAX), Dated::Honest);
}

#[test]
fn a_wall_clock_of_another_time_zone_is_honest_and_one_of_next_year_is_not() {
    let now = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap().and_hms_opt(4, 30, 0).unwrap();
    for (ahead, says) in [
        (Duration::days(-40_000), Dated::Honest),
        (Duration::hours(-26), Dated::Honest),
        (Duration::hours(8), Dated::Honest),
        (Duration::hours(26), Dated::Honest),
        (Duration::hours(27), Dated::StillToCome),
        (Duration::days(365), Dated::StillToCome),
    ] {
        assert_eq!(dated_by_wall_clock(now + ahead, now), says, "{ahead}");
    }
}

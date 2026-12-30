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
fn a_moment_is_asked_by_the_same_rule() {
    let now = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap().and_hms_opt(4, 30, 0).unwrap().and_utc();
    for (ahead, says) in [
        (Duration::days(-40_000), Dated::Honest),
        (Duration::zero(), Dated::Honest),
        (Duration::minutes(5), Dated::Honest),
        (Duration::minutes(6), Dated::StillToCome),
        (Duration::hours(8), Dated::StillToCome),
        (Duration::days(365), Dated::StillToCome),
    ] {
        assert_eq!(dated_at(now + ahead, now), says, "{ahead}");
    }
}

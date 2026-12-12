//! Dates: the two directions agree, and a date that is not one is nothing.

use crate::time::{format_utc, parse_utc, Clock, FixedClock};

#[test]
fn known_dates_are_written_as_jmap_writes_them() {
    assert_eq!(format_utc(0), "1970-01-01T00:00:00Z");
    assert_eq!(format_utc(951_782_400), "2000-02-29T00:00:00Z");
    assert_eq!(format_utc(1_765_274_400), "2025-12-09T10:00:00Z");
    assert_eq!(format_utc(4_102_444_799), "2099-12-31T23:59:59Z");
}

#[test]
fn what_is_written_is_read_back_for_many_days() {
    let mut at = 0u64;
    while at < 4_000_000_000 {
        assert_eq!(parse_utc(&format_utc(at)), Some(at), "at {at}");
        at += 86_399 * 7 + 13;
    }
}

#[test]
fn a_fraction_and_an_offset_are_read() {
    assert_eq!(parse_utc("2025-12-09T10:00:00.123Z"), Some(1_765_274_400));
    assert_eq!(parse_utc("2025-12-09T11:00:00+01:00"), Some(1_765_274_400));
    assert_eq!(parse_utc("2025-12-09T05:30:00-04:30"), Some(1_765_274_400));
    assert_eq!(parse_utc(" 2025-12-09t10:00:00z "), Some(1_765_274_400));
}

#[test]
fn text_that_is_no_date_is_none() {
    for bad in [
        "",
        "yesterday",
        "2025-13-01T00:00:00Z",
        "2025-12-32T00:00:00Z",
        "2025-12-09",
        "2025-12-09T25:00:00Z",
        "2025-12-09T10:00Z",
        "1969-12-31T00:00:00Z",
        "2025-12-09T10:00:00",
    ] {
        assert_eq!(parse_utc(bad), None, "{bad}");
    }
}

#[test]
fn a_fixed_clock_moves_when_it_is_told_to() {
    let clock = FixedClock::new(100);
    let same = clock.clone();
    assert_eq!(clock.now(), 100);
    same.advance(50);
    assert_eq!(clock.now(), 150);
    clock.set(7);
    assert_eq!(same.now(), 7);
}

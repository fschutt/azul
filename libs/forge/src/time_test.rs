//! ISO 8601 dates as the forges send them, round trips, and what is not a date.

use super::*;

#[test]
fn the_epoch_and_known_dates() {
    assert_eq!(parse_iso8601_ms("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(parse_iso8601_ms("2000-03-01T00:00:00Z"), Some(951_868_800_000));
    // 2026-12-09T14:25:03Z
    assert_eq!(parse_iso8601_ms("2026-12-09T14:25:03Z"), Some(1_796_826_303_000));
    assert_eq!(parse_iso8601_ms("1969-12-31T23:59:59Z"), Some(-1000));
}

#[test]
fn offsets_and_fractions() {
    let z = parse_iso8601_ms("2026-12-09T14:25:03Z").expect("z");
    assert_eq!(parse_iso8601_ms("2026-12-09T15:25:03+01:00"), Some(z));
    assert_eq!(parse_iso8601_ms("2026-12-09T09:55:03-04:30"), Some(z));
    assert_eq!(parse_iso8601_ms("2026-12-09T15:25:03+0100"), Some(z));
    assert_eq!(parse_iso8601_ms("2026-12-09T15:25:03+01"), Some(z));
    assert_eq!(parse_iso8601_ms("2026-12-09T14:25:03.123Z"), Some(z + 123));
    assert_eq!(parse_iso8601_ms("2026-12-09T14:25:03.5Z"), Some(z + 500));
    assert_eq!(parse_iso8601_ms("2026-12-09T14:25:03.123456789Z"), Some(z + 123));
    // No offset: UTC. A space instead of the T (GitLab's older form).
    assert_eq!(parse_iso8601_ms("2026-12-09T14:25:03"), Some(z));
    assert_eq!(parse_iso8601_ms("2026-12-09 14:25:03 +0000"), None, "a space before the offset is not ISO");
    assert_eq!(parse_iso8601_ms("2026-12-09 14:25:03"), Some(z));
    // No seconds.
    assert_eq!(parse_iso8601_ms("2026-12-09T14:25Z"), Some(z - 3000));
}

#[test]
fn a_bare_date_is_midnight_utc() {
    assert_eq!(parse_iso8601_ms("2026-12-09"), parse_iso8601_ms("2026-12-09T00:00:00Z"));
}

#[test]
fn leap_days_are_checked() {
    assert!(parse_iso8601_ms("2024-02-29T00:00:00Z").is_some());
    assert!(parse_iso8601_ms("2026-02-29T00:00:00Z").is_none());
    assert!(parse_iso8601_ms("2100-02-29T00:00:00Z").is_none());
    assert!(parse_iso8601_ms("2000-02-29T00:00:00Z").is_some());
}

#[test]
fn what_is_not_a_date_is_none() {
    for bad in ["", "yesterday", "2026-13-01T00:00:00Z", "2026-00-10", "2026-12-32", "2026-12-09T25:00:00Z", "2026-12-09T10:61:00Z", "2026-12-09T10:00:00.Z", "2026-12-09T10:00:00+25:00", "2026-12-09-01", "12/09/2026", "2026-12-09T10:00:00:00Z"] {
        assert_eq!(parse_iso8601_ms(bad), None, "{bad:?}");
    }
}

#[test]
fn it_formats_and_round_trips() {
    assert_eq!(format_iso8601_ms(0), "1970-01-01T00:00:00.000Z");
    assert_eq!(format_iso8601_ms(1_796_826_303_123), "2026-12-09T14:25:03.123Z");
    assert_eq!(format_iso8601_ms(-1), "1969-12-31T23:59:59.999Z");
    for ms in [0i64, 1, 951_868_800_000, 1_796_826_303_123, 4_102_444_800_000, -86_400_000, 1_709_164_800_000] {
        assert_eq!(parse_iso8601_ms(&format_iso8601_ms(ms)), Some(ms), "{ms}");
    }
}

#[test]
fn huge_years_do_not_overflow() {
    assert_eq!(parse_iso8601_ms("999999999999-01-01T00:00:00Z"), None);
}

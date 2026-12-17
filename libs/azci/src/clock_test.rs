use super::*;

#[test]
fn the_time_is_written_as_utc() {
    assert_eq!(iso_time(0), "1970-01-01T00:00:00Z");
    assert_eq!(iso_time(1_000_000_000_000), "2001-09-09T01:46:40Z");
    assert_eq!(iso_time(951_782_400_000), "2000-02-29T00:00:00Z");
    assert_eq!(iso_time(1_797_050_483_000), "2026-12-12T04:41:23Z");
}

#[test]
fn a_day_count_is_a_date_and_the_leap_days_are_right() {
    assert_eq!(civil(0), (1970, 1, 1));
    assert_eq!(civil(-1), (1969, 12, 31));
    assert_eq!(civil(11_016), (2000, 2, 29));
    assert_eq!(civil(11_017), (2000, 3, 1));
    assert_eq!(civil(19_782), (2024, 2, 29));
    assert_eq!(civil(20_803), (2026, 12, 16));
    assert_eq!(civil(47_541), (2100, 3, 1));
}

#[test]
fn a_span_is_read_from_seconds_minutes_hours_and_on_request_days() {
    assert_eq!(parse_span("45", false), Some(45));
    assert_eq!(parse_span("90s", false), Some(90));
    assert_eq!(parse_span("30m", false), Some(1_800));
    assert_eq!(parse_span("2h", false), Some(7_200));
    assert_eq!(parse_span("0m", false), Some(0));
    assert_eq!(parse_span("1d", true), Some(86_400));
    assert_eq!(parse_span("1d", false), None);
    for bad in ["", "m", "-5", "1.5h", "soon", "10 m", "99999999999999999999h"] {
        assert_eq!(parse_span(bad, true), None, "{bad:?}");
    }
    assert_eq!(parse_span("18446744073709551615h", false), Some(u64::MAX));
}

#[test]
fn a_span_is_said_in_the_unit_a_person_uses() {
    assert_eq!(span(0), "0 s");
    assert_eq!(span(45), "45 s");
    assert_eq!(span(90), "90 s");
    assert_eq!(span(119), "119 s");
    assert_eq!(span(120), "2 min");
    assert_eq!(span(600), "10 min");
    assert_eq!(span(7_199), "119 min");
    assert_eq!(span(7_200), "2 h");
    assert_eq!(span(90_000), "25 h");
    assert_eq!(span(172_799), "47 h");
    assert_eq!(span(172_800), "2 days");
}

#[test]
fn how_long_ago_is_a_span_with_the_word_ago() {
    assert_eq!(ago(45), "45 s ago");
    assert_eq!(ago(240), "4 min ago");
    assert_eq!(ago(10_800), "3 h ago");
    assert_eq!(ago(31 * 86_400), "31 days ago");
}

#[test]
fn the_three_readings_of_the_clock_are_one_moment() {
    let before = now_ns();
    let (s, ms) = (now_s(), now_ms());
    let after = now_ns();
    assert!(before / 1_000_000 <= u128::from(ms) && u128::from(ms) <= after / 1_000_000);
    assert!(u128::from(s) >= before / 1_000_000_000 && u128::from(s) <= after / 1_000_000_000);
    assert!(s > 1_700_000_000, "the clock of this machine reads after the year 2023");
}

#[test]
fn milliseconds_read_as_seconds_with_one_decimal() {
    assert_eq!(seconds(0), "0.0 s");
    assert_eq!(seconds(1_500), "1.5 s");
    assert_eq!(seconds(59_960), "60.0 s");
    assert_eq!(seconds(3_600_000), "3600.0 s");
}

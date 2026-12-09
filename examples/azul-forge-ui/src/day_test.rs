use azul_appkit::l10n::set_locale;
use azul_forge::time::parse_iso8601_ms;

use super::*;
use crate::l10n::in_english;

fn ms(iso: &str) -> i64 {
    parse_iso8601_ms(iso).expect("a time")
}

#[test]
fn known_days_convert_to_their_calendar_date() {
    for (iso, ymd) in [
        ("1970-01-01T00:00:00Z", (1970, 1, 1)),
        ("1970-01-01T23:59:59Z", (1970, 1, 1)),
        ("1970-01-02T00:00:00Z", (1970, 1, 2)),
        ("2000-02-29T12:00:00Z", (2000, 2, 29)),
        ("2000-03-01T00:00:00Z", (2000, 3, 1)),
        ("1900-02-28T00:00:00Z", (1900, 2, 28)),
        ("1900-03-01T00:00:00Z", (1900, 3, 1)),
        ("2024-02-29T00:00:00Z", (2024, 2, 29)),
        ("2026-12-09T12:00:00Z", (2026, 12, 9)),
        ("2026-12-31T23:59:59Z", (2026, 12, 31)),
        ("2027-01-01T00:00:00Z", (2027, 1, 1)),
        ("2100-12-31T00:00:00Z", (2100, 12, 31)),
    ] {
        assert_eq!(civil(ms(iso)), ymd, "{iso}");
    }
}

#[test]
fn a_time_before_1970_is_a_day_before() {
    assert_eq!(civil(-1), (1969, 12, 31));
    assert_eq!(day_number(-1), -1);
    assert_eq!(day_number(0), 0);
    assert_eq!(day_number(86_399_999), 0);
    assert_eq!(day_number(86_400_000), 1);
    assert_eq!(civil(-86_400_000 * 365), (1969, 1, 1));
}

#[test]
fn every_day_for_a_few_years_follows_the_one_before() {
    let mut last = civil(ms("2023-01-01T00:00:00Z"));
    let mut t = ms("2023-01-01T00:00:00Z");
    for _ in 0..(366 * 4) {
        t += 86_400_000;
        let now = civil(t);
        let next_day = (last.0, last.1, last.2 + 1);
        let next_month = (last.0, last.1 + 1, 1);
        let next_year = (last.0 + 1, 1, 1);
        assert!(
            now == next_day || now == next_month || now == next_year,
            "{last:?} then {now:?}"
        );
        last = now;
    }
}

#[test]
fn the_extremes_of_the_time_type_do_not_panic() {
    for t in [i64::MIN, i64::MAX, i64::MIN / 2, i64::MAX / 2] {
        let _ = civil(t);
        let _ = day_number(t);
    }
}

#[test]
fn the_text_names_the_month_in_both_languages() {
    let _words = in_english();
    assert_eq!(day_text(ms("2026-12-09T12:00:00Z")), "Dec 9, 2026");
    assert_eq!(day_text(ms("2026-01-31T12:00:00Z")), "Jan 31, 2026");
    let _language = set_locale("de-DE");
    assert_eq!(day_text(ms("2026-12-09T12:00:00Z")), "9. Dez. 2026");
    assert_eq!(day_text(ms("2026-03-01T12:00:00Z")), "1. Mär. 2026");
    let _language = set_locale("en-US");
}

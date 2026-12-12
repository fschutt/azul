//! The Date modified column's short date: today the time, another day of this year its day, short
//! month and time, a day of another year its day, short month and year - in the words of the
//! window's language, in the time zone the list is drawn in.

use chrono::{FixedOffset, TimeZone, Utc};

use super::*;

/// Seconds since 1970 of `year`-`month`-`day` `hour`:`minute` in UTC.
fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> u64 {
    let time = Utc
        .with_ymd_and_hms(year, month, day, hour, minute, 0)
        .single()
        .expect("a real date");
    u64::try_from(time.timestamp()).expect("after 1970")
}

/// The moment the list is drawn at in these tests: 8 December 2026, 10:00 UTC.
fn now() -> i64 {
    i64::try_from(at(2026, 12, 8, 10, 0)).expect("a small number")
}

fn short(unix: u64) -> String {
    short_modified(Some(unix), now(), &Utc)
}

/// A day before today of this year is its day and short month, then the time; a time of today is
/// the time alone; a day of another year is its day, short month and year.
#[test]
fn a_date_is_short_today_the_time_this_year_the_day_and_time_before() {
    let _words = crate::l10n::in_english();
    assert_eq!(short(at(2026, 12, 7, 9, 55)), "7 Dec 09:55");
    assert_eq!(
        short(at(2026, 12, 8, 8, 42)),
        "08:42",
        "today: the time alone"
    );
    assert_eq!(short(at(2026, 1, 31, 23, 5)), "31 Jan 23:05");
    assert_eq!(
        short(at(2025, 11, 30, 17, 5)),
        "30 Nov 2025",
        "another year: no time"
    );
    assert_eq!(short(at(2009, 10, 12, 17, 50)), "12 Oct 2009");
}

/// The same dates in German: the month's short name and the dot after the day are the language's.
#[test]
fn the_german_short_date_has_the_dot_after_the_day_and_the_short_month() {
    let _words = crate::l10n::in_english();
    let _language = azul_appkit::l10n::set_locale("de-DE");
    assert_eq!(short(at(2026, 12, 7, 9, 55)), "7. Dez. 09:55");
    assert_eq!(short(at(2026, 12, 8, 8, 42)), "08:42");
    assert_eq!(short(at(2025, 11, 30, 17, 5)), "30. Nov. 2025");
    let _language = azul_appkit::l10n::set_locale("en-US");
}

/// A date nobody knows is no text; one the calendar cannot hold is none either.
#[test]
fn an_unknown_or_impossible_time_is_no_text() {
    let _words = crate::l10n::in_english();
    assert_eq!(short_modified(None, now(), &Utc), "");
    assert_eq!(short_modified(Some(u64::MAX), now(), &Utc), "");
    assert_eq!(short_modified(Some(1 << 62), now(), &Utc), "");
}

/// "Today" and "this year" are the days and years of the zone the list is drawn in, not of UTC.
#[test]
fn today_and_this_year_are_those_of_the_zone() {
    let _words = crate::l10n::in_english();
    // 23:30 UTC on the 7th is 01:30 on the 8th at +2 hours: today there, yesterday in UTC.
    let late = at(2026, 12, 7, 23, 30);
    let berlin_winter = FixedOffset::east_opt(2 * 3600).expect("a zone");
    assert_eq!(short_modified(Some(late), now(), &berlin_winter), "01:30");
    assert_eq!(short_modified(Some(late), now(), &Utc), "7 Dec 23:30");
    // New year's eve 23:59 UTC is already 2027 at +2 hours: a day of this year there, of the last
    // year in UTC.
    let new_year = at(2026, 12, 31, 23, 59);
    let drawn_in_2027 = i64::try_from(at(2027, 1, 2, 12, 0)).expect("a small number");
    assert_eq!(
        short_modified(Some(new_year), drawn_in_2027, &berlin_winter),
        "1 Jan 01:59"
    );
    assert_eq!(
        short_modified(Some(new_year), drawn_in_2027, &Utc),
        "31 Dec 2026"
    );
}

/// A file dated after the clock (a skewed clock, a time zone ahead) is shown as a day of this year,
/// not as a day of another one.
#[test]
fn a_date_after_now_is_a_day_of_this_year() {
    let _words = crate::l10n::in_english();
    assert_eq!(short(at(2026, 12, 20, 6, 30)), "20 Dec 06:30");
    // No clock to compare with: the day and the time.
    assert_eq!(
        short_modified(Some(at(2025, 3, 2, 6, 30)), i64::MAX, &Utc),
        "2 Mar 06:30"
    );
}

/// The cell of the list says the short date; the full stamp is the tooltip's and Properties'.
#[test]
fn the_full_stamp_stays_in_its_own_format() {
    let _words = crate::l10n::in_english();
    assert_eq!(
        format_modified(Some(at(2026, 12, 7, 9, 55)), &Utc),
        "2026-12-07 09:55"
    );
}

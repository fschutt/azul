//! The short date of a list's date column (`l10n::short_date`) and its spoken form
//! (`l10n::spoken_date`), in English and in German. The days are of the week that began on
//! Monday 7 December 2026; "today" is Tuesday 8 December.

use chrono::NaiveDate;

use crate::l10n::{keep, set_locale, short_date, sources, spoken_date};

fn day(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).expect("a day")
}

fn today() -> NaiveDate {
    day(2026, 12, 8)
}

#[test]
fn a_day_of_last_week_is_the_weekday_and_the_day_in_english() {
    let _words = keep(&sources(&[]));
    let _language = set_locale("en-US");
    assert_eq!(short_date(day(2026, 12, 3), today()), "Thu 3");
    assert_eq!(short_date(day(2026, 12, 6), today()), "Sun 6");
    assert_eq!(short_date(day(2026, 11, 30), today()), "Mon 30", "the first day of last week");
}

#[test]
fn a_day_of_last_week_is_the_weekday_and_the_day_in_german() {
    let _words = keep(&sources(&[]));
    let _language = set_locale("de-DE");
    assert_eq!(short_date(day(2026, 12, 3), today()), "Do. 3.");
    assert_eq!(short_date(day(2026, 12, 6), today()), "So. 6.");
    let _language = set_locale("en-US");
}

#[test]
fn an_older_day_is_the_day_and_the_month_and_the_year_only_when_it_is_another_year() {
    let _words = keep(&sources(&[]));
    let _language = set_locale("en-US");
    assert_eq!(short_date(day(2026, 11, 7), today()), "7 Nov");
    assert_eq!(short_date(day(2026, 1, 20), today()), "20 Jan");
    assert_eq!(short_date(day(2025, 12, 7), today()), "7 Dec 2025");
    assert_eq!(short_date(day(2025, 12, 31), day(2026, 1, 20)), "31 Dec 2025");
    let _language = set_locale("de-DE");
    assert_eq!(short_date(day(2026, 11, 7), today()), "7. Nov.");
    assert_eq!(short_date(day(2026, 1, 20), today()), "20. Jan.");
    assert_eq!(short_date(day(2025, 12, 7), today()), "7. Dez. 2025");
    let _language = set_locale("en-US");
}

#[test]
fn the_week_before_the_last_one_is_a_day_and_a_month_not_a_weekday() {
    let _words = keep(&sources(&[]));
    let _language = set_locale("en-US");
    // Sunday 29 November is in "Two weeks ago": the weekday no longer says which day it was.
    assert_eq!(short_date(day(2026, 11, 29), today()), "29 Nov");
    assert_eq!(short_date(day(2026, 11, 23), today()), "23 Nov");
}

#[test]
fn the_spoken_date_names_the_day_and_the_month_in_full() {
    let _words = keep(&sources(&[]));
    let _language = set_locale("en-US");
    assert_eq!(spoken_date(day(2026, 12, 3), today()), "Thursday 3");
    assert_eq!(spoken_date(day(2026, 11, 7), today()), "7 November");
    assert_eq!(spoken_date(day(2025, 12, 7), today()), "7 December 2025");
    let _language = set_locale("de-DE");
    assert_eq!(spoken_date(day(2026, 12, 3), today()), "Donnerstag, 3.");
    assert_eq!(spoken_date(day(2026, 11, 7), today()), "7. November");
    assert_eq!(spoken_date(day(2025, 12, 7), today()), "7. Dezember 2025");
    let _language = set_locale("en-US");
}

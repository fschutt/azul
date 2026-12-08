use super::*;
use azul_appkit::l10n::set_locale;

fn day(y: i32, m: u32, d: u32) -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

#[test]
fn a_place_is_said_in_the_windows_language() {
    let _words = crate::l10n::in_english();
    assert_eq!(Words.year(2026), "2026");
    assert_eq!(Words.month(11), "November");
    assert_eq!(Words.month(1), "January");
    assert_eq!(Words.day(day(2026, 11, 28)), "Sat 28 Nov");
    assert_eq!(Words.range(day(2026, 11, 23), day(2026, 11, 29)), "23 - 29 Nov");
    assert_eq!(Words.range(day(2026, 11, 30), day(2026, 12, 6)), "30 Nov - 6 Dec");
    assert_eq!(Words.list(), "Next 7 Days");
    let _language = set_locale("de-DE");
    assert_eq!(Words.month(3), "März");
    let _language = set_locale("en-US");
}

#[test]
fn a_month_that_does_not_exist_is_held_to_the_year() {
    let _words = crate::l10n::in_english();
    assert_eq!(Words.month(0), "January");
    assert_eq!(Words.month(13), "December");
}

#[test]
fn every_month_name_has_its_word_in_both_languages() {
    for language in ["en-US", "de-DE"] {
        let _words = crate::l10n::in_english();
        let _language = set_locale(language);
        for month in 1..=12 {
            let said = Words.month(month);
            assert!(
                !said.is_empty() && !said.starts_with("kit-month-"),
                "{language}: month {month} is {said:?}"
            );
        }
    }
    let _language = set_locale("en-US");
}

#[test]
fn the_band_says_the_trail_over_the_range_and_the_apps_name_when_there_is_none() {
    let _words = crate::l10n::in_english();
    let week = nav::place_of(ViewKind::Week, day(2026, 11, 25), (day(2026, 11, 23), day(2026, 11, 29)), &Words);
    assert_eq!(where_of(&week), "2026 / November");
    assert_eq!(week.name, "23 - 29 Nov");
    let none = Place { crumbs: Vec::new(), name: String::from("Next 7 Days") };
    assert_eq!(where_of(&none), "AzCalendar");
}

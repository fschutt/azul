//! The date style of a list's short date (feature `azul`): the day and the short month, and the
//! year when the day is not of this year, in the words of the window's language.

use crate::l10n::{date_text, keep, set_locale, sources, DateStyle};

/// A day of another year is written with its short month and its year, no weekday.
#[test]
fn a_day_of_another_year_is_written_with_its_short_month_and_its_year() {
    keep(&sources(&[]));
    // Wednesday (the third day from Monday), 30 September 2026.
    set_locale("en-US");
    assert_eq!(
        date_text(DateStyle::DayShortMonthYear, 2026, 9, 30, 2),
        "30 Sep 2026"
    );
    assert_eq!(
        date_text(DateStyle::DayShortMonthYear, 2025, 11, 30, 6),
        "30 Nov 2025"
    );
    set_locale("de-DE");
    assert_eq!(
        date_text(DateStyle::DayShortMonthYear, 2026, 9, 30, 2),
        "30. Sept. 2026"
    );
    assert_eq!(
        date_text(DateStyle::DayShortMonthYear, 2025, 12, 7, 6),
        "7. Dez. 2025"
    );
    set_locale("en-US");
}

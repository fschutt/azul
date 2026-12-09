use super::*;
use crate::l10n::in_english;

const NOW: i64 = 1_800_000_000_000;

fn back(ms: i64) -> Ago {
    ago(NOW, NOW - ms)
}

#[test]
fn the_steps_of_the_scale() {
    assert_eq!(back(0), Ago::JustNow);
    assert_eq!(back(2_999), Ago::JustNow);
    assert_eq!(back(3 * SECOND), Ago::Seconds(3));
    assert_eq!(back(59 * SECOND), Ago::Seconds(59));
    assert_eq!(back(MINUTE), Ago::Minutes(1));
    assert_eq!(back(59 * MINUTE + 59 * SECOND), Ago::Minutes(59));
    assert_eq!(back(HOUR), Ago::Hours(1));
    assert_eq!(back(23 * HOUR + 59 * MINUTE), Ago::Hours(23));
    assert_eq!(back(DAY), Ago::Yesterday);
    assert_eq!(back(47 * HOUR), Ago::Yesterday);
    assert_eq!(back(2 * DAY), Ago::Days(2));
    assert_eq!(back(6 * DAY + 23 * HOUR), Ago::Days(6));
    assert_eq!(back(7 * DAY), Ago::Weeks(1));
    assert_eq!(back(21 * DAY), Ago::Weeks(3));
    assert_eq!(back(35 * DAY), Ago::Months(1));
    assert_eq!(back(60 * DAY), Ago::Months(2));
    assert_eq!(back(364 * DAY), Ago::Months(12));
    assert_eq!(back(365 * DAY), Ago::Years(1));
    assert_eq!(back(800 * DAY), Ago::Years(2));
}

#[test]
fn a_time_after_now_is_just_now() {
    assert_eq!(ago(NOW, NOW + 10 * MINUTE), Ago::JustNow);
    assert_eq!(ago(i64::MIN, i64::MAX), Ago::JustNow, "no overflow at the ends of the range");
    assert!(matches!(ago(i64::MAX, i64::MIN), Ago::Years(_)));
}

#[test]
fn the_words_of_the_pictures() {
    let _words = in_english();
    assert_eq!(back(2 * HOUR).text(), "2 hours ago");
    assert_eq!(back(HOUR).text(), "1 hour ago");
    assert_eq!(back(DAY + HOUR).text(), "yesterday");
    assert_eq!(back(3 * DAY).text(), "3 days ago");
    assert_eq!(back(21 * DAY).text(), "3 weeks ago");
    assert_eq!(back(7 * DAY).text(), "1 week ago");
    assert_eq!(back(60 * DAY).text(), "2 months ago");
    assert_eq!(back(12 * SECOND).text(), "12 s ago");
    assert_eq!(back(5 * MINUTE).text(), "5 minutes ago");
    assert_eq!(back(MINUTE).text(), "1 minute ago");
    assert_eq!(back(2 * 365 * DAY).text(), "2 years ago");
    assert_eq!(back(1).text(), "just now");
    assert_eq!(ago_text(NOW, NOW - 2 * HOUR), "2 hours ago");
}

#[test]
fn the_german_words() {
    let _words = in_english();
    let _language = azul_appkit::l10n::set_locale("de-DE");
    assert_eq!(back(2 * HOUR).text(), "vor 2 Stunden");
    assert_eq!(back(HOUR).text(), "vor einer Stunde");
    assert_eq!(back(DAY + HOUR).text(), "gestern");
    assert_eq!(back(7 * DAY).text(), "vor einer Woche");
    assert_eq!(back(60 * DAY).text(), "vor 2 Monaten");
    assert_eq!(back(1).text(), "gerade eben");
}

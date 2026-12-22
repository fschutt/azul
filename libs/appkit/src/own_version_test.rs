//! The titles of two versions of one document.

use super::*;

#[test]
fn an_own_version_says_the_device_and_the_time_and_does_not_collect_them() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let first = titled("Budget", &mark("Laptop", "14:05"));
    assert_eq!(first, "Budget (from Laptop, 14:05)");
    assert_eq!(titled(&first, &mark("Desk", "15:10")), "Budget (from Desk, 15:10)", "one mark, the newest");
    assert_eq!(titled("Budget", &mark("", "14:05")), "Budget (14:05)");
    assert_eq!(titled("Budget (14:05)", "15:10"), "Budget (15:10)");
}

#[test]
fn a_bracket_of_the_persons_own_stays() {
    for title in ["Budget (2027)", "Trip (day 12:5)", "Notes ()", "(14:05)", "Plan (final)", "Meeting (room 3 14:05)"] {
        assert_eq!(titled(title, "15:10"), format!("{title} (15:10)"));
    }
    assert_eq!(titled("", "15:10"), " (15:10)");
}

#[test]
fn an_export_has_the_title_without_the_device() {
    assert_eq!(without_mark("Budget (from Laptop, 14:05)"), "Budget");
    assert_eq!(without_mark("Budget (14:05)"), "Budget");
    assert_eq!(without_mark("Budget (2027)"), "Budget (2027)");
}

#[test]
fn a_document_that_was_renamed_meanwhile_is_another_one() {
    assert!(is_of("Budget (from Laptop, 14:05)", "Budget") && is_of("Budget (14:05)", "Budget (13:00)"));
    assert!(!is_of("Budget (from Laptop, 14:05)", "Budget 2028"));
}

#[test]
fn a_hosts_name_is_short_and_a_phones_is_none() {
    assert_eq!(device_of("Annas-Laptop.local"), "Annas-Laptop");
    assert_eq!(device_of("localhost"), "");
    assert_eq!(device_of(""), "");
    assert_eq!(device_of("a (b) -->"), "a b --");
    assert_eq!(device_of(&"x".repeat(80)).chars().count(), DEVICE_CHARS);
}

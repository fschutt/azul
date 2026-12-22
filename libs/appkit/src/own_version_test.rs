//! The titles of two versions of one document.

use super::*;

#[test]
fn an_own_version_says_the_device_and_the_time_and_does_not_collect_them() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let first = titled("Budget", &mark("Laptop", "14:05"));
    assert_eq!(first, "Budget (from Laptop, 14:05)");
    assert_eq!(titled(&first, &mark("Desk", "15:10")), "Budget (from Desk, 15:10)", "one mark, the newest");
    assert_eq!(titled("Budget", &mark("", "14:05")), "Budget (14:05)", "a phone has no name to say");
}

#[test]
fn a_mark_is_known_in_every_language_of_the_kit() {
    for words in [include_str!("../resources/en.ftl"), include_str!("../resources/de.ftl")] {
        let line = words.lines().find_map(|line| line.strip_prefix("kit-own-version = ")).expect("the words of the mark");
        let mark = line.replace("{ $device }", "Laptop").replace("{ $time }", "14:05");
        assert_eq!(mark_of(&format!("Budget ({mark})")), Some(mark.as_str()));
    }
}

#[test]
fn a_bracket_of_the_persons_own_stays() {
    for title in ["Budget (2027)", "Trip (day 12:5)", "Notes ()", "(14:05)", "Plan (final)", "Stand-up (09:30)", "Meeting (Monday, 14:05)", ""] {
        assert_eq!(without_mark(title), title);
        assert_eq!(titled(title, "15:10"), format!("{title} (15:10)"));
        assert!(is_of(&titled(title, "15:10"), title));
    }
}

#[test]
fn what_goes_to_other_people_does_not_say_the_device() {
    assert_eq!(without_mark("Budget (from Laptop, 14:05)"), "Budget");
    assert_eq!(without_mark("Budget (von Laptop, 14:05)"), "Budget");
}

#[test]
fn a_mark_the_person_writes_around_is_no_part_of_the_title() {
    let mark = "from Laptop, 14:05";
    for (text, title) in [
        ("Budget (from Laptop, 14:05)", "Budget"),
        ("Budget (from Laptop, 14:05) final", "Budget final"),
        ("(from Laptop, 14:05)", ""),
        (" Budget 2028 ", "Budget 2028"),
    ] {
        assert_eq!(typed(text, mark), title);
    }
}

#[test]
fn a_document_that_was_renamed_meanwhile_is_another_one() {
    assert!(is_of("Budget (from Laptop, 14:05)", "Budget") && is_of("Budget (from Laptop, 14:05)", "Budget (from Desk, 13:00)"));
    assert!(is_of("Budget (14:05)", "Budget") && is_of("Budget (14:05)", "Budget (14:05)"));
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

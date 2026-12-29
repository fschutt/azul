use azworkspace_core::words::Words;

use super::*;
use crate::has_id;

#[test]
fn words_are_said_in_english_with_their_arguments_and_a_number_stays_a_number() {
    let _words = crate::l10n::in_english();
    assert_eq!(say(&Words::new("azworkspace-ssh-port-invalid")), "The port must be a number from 1 to 65535.");
    assert_eq!(say(&Words::new("azworkspace-line-updates").arg("count", 1)), "One app has an update.");
    assert_eq!(say(&Words::new("azworkspace-line-updates").arg("count", 3)), "3 apps have an update.");
    assert_eq!(say(&Words::new("azworkspace-ssh-unreachable").arg("host", "203.0.113.10")), "203.0.113.10 did not answer.");
    // A key as an argument is a word of the window; a name that only looks like one stays.
    assert_eq!(say(&Words::new("azworkspace-ssh-unreachable").arg("host", "azworkspace-answer-old")), "Its azproxy is too old. Update the server. did not answer.");
    assert_eq!(say(&Words::new("azworkspace-ssh-unreachable").arg("host", "azworkspace-1.example.org")), "azworkspace-1.example.org did not answer.");
}

#[test]
fn every_level_has_words_for_a_screen_reader() {
    for level in [Level::Ok, Level::Warn, Level::Fail] {
        assert!(level_words(level).starts_with("azworkspace-level-"));
    }
    assert_ne!(level_colour(Level::Ok), level_colour(Level::Fail));
}

#[test]
fn a_code_block_has_one_box_per_line_and_its_id() {
    let block = code_block("a-block", "one\ntwo\nthree");
    assert!(has_id(&block, "a-block"));
    assert_eq!(block.children.as_slice().len(), 3);
}

#[test]
fn a_page_has_its_id() {
    assert!(has_id(&frame_page("a-page", vec![heading("Title")]), "a-page"));
}

#[test]
fn how_long_ago_is_said_in_the_unit_that_reads_best() {
    let _words = crate::l10n::in_english();
    assert_eq!(ago_seconds(0), "just now");
    assert_eq!(ago_seconds(4), "just now");
    assert_eq!(ago_seconds(30), "30 seconds ago");
    assert_eq!(ago_seconds(10 * 60), "10 minutes ago");
    assert_eq!(ago_seconds(5 * 3600), "5 hours ago");
    assert_eq!(ago_seconds(35 * 3600), "35 hours ago");
    assert_eq!(ago_seconds(3 * 86_400), "3 days ago");
    assert_eq!(ago_seconds(36 * 3600), "a day ago");
}

/// The button beside a field stands level with the line to type into, not in the middle of the label and the line.
#[test]
fn a_row_with_a_labelled_field_ends_at_the_foot() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let add = || button(&app, "azworkspace-domain-add", "a-button", Act::AddDomain);
    let typed = field(&app, Field::Domain, "", "azworkspace-domain-field", "azworkspace-domain-placeholder", "a-field", "");
    assert_eq!(level_of(&[typed, add()]), "flex-end");
    assert_eq!(level_of(&[plain("a text"), add()]), "center");
}

//! The limits: the most decks and slides, how a typed title is cleaned, where a long text is cut.

use super::*;

// the relations between the limits, checked when the crate is built
const _: () = assert!(MAX_OPEN_DECKS >= 2, "two decks side by side must work");
const _: () = assert!(
    MAX_OPEN_DECKS <= azul_appkit::docs::MAX_OPEN_DOCS,
    "the sidebar's tags stop at the kit's cap"
);
const _: () = assert!(MAX_NOTES_CHARS >= 5_000, "a talk's notes for one slide fit");
const _: () = assert!(MAX_NOTES_CHARS <= 1_000_000, "a page of text, not a book");
const _: () = assert!(MAX_OUTLINE_CHARS >= MAX_TITLE_CHARS);

#[test]
fn the_apps_cap_of_open_decks_stops_the_next_one() {
    assert!(can_open_more(0));
    assert!(can_open_more(MAX_OPEN_DECKS - 1));
    assert!(!can_open_more(MAX_OPEN_DECKS));
    assert!(!can_open_more(usize::MAX));
}

#[test]
fn a_deck_takes_slides_up_to_its_cap_and_never_overflows() {
    assert!(can_add_slides(1, 1));
    assert!(can_add_slides(MAX_SLIDES - 1, 1));
    assert!(!can_add_slides(MAX_SLIDES, 1));
    assert!(can_add_slides(MAX_SLIDES, 0), "adding nothing is always allowed");
    assert!(!can_add_slides(usize::MAX, 5), "a count that would wrap is refused");
}

#[test]
fn a_typed_title_is_trimmed_to_its_first_line() {
    assert_eq!(clean_title("  Quarterly plan  "), Title::Kept("Quarterly plan".to_string()));
    assert_eq!(clean_title("\n\n  Roadmap\nsecond line"), Title::Kept("Roadmap".to_string()));
}

#[test]
fn a_blank_title_changes_nothing() {
    assert_eq!(clean_title(""), Title::Blank);
    assert_eq!(clean_title("   \n\t "), Title::Blank);
}

#[test]
fn a_title_over_the_cap_is_cut_and_says_so() {
    let long = "x".repeat(MAX_TITLE_CHARS + 40);
    match clean_title(&long) {
        Title::Cut(cut) => assert_eq!(cut.chars().count(), MAX_TITLE_CHARS),
        other => panic!("{other:?}"),
    }
    let exact = "y".repeat(MAX_TITLE_CHARS);
    assert_eq!(clean_title(&exact), Title::Kept(exact));
}

#[test]
fn a_title_is_cut_between_characters_not_inside_one() {
    // 101 letters with an umlaut: the cut falls after the 100th character, not the 100th byte
    let long: String = "\u{e4}".repeat(MAX_TITLE_CHARS + 1);
    match clean_title(&long) {
        Title::Cut(cut) => {
            assert_eq!(cut.chars().count(), MAX_TITLE_CHARS);
            assert!(cut.chars().all(|c| c == '\u{e4}'));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_text_that_fits_is_left_alone_and_a_longer_one_is_cut_at_the_cap() {
    assert_eq!(over("", 3), None);
    assert_eq!(over("abc", 3), None);
    assert_eq!(over("abcd", 3), Some("abc"));
    assert_eq!(over("a\u{1f600}", 2), None, "two characters fit, whatever their bytes");
    assert_eq!(over("a\u{1f600}c", 2), Some("a\u{1f600}"));
    assert_eq!(over("a\u{1f600}cd", 3), Some("a\u{1f600}c"));
    assert_eq!(over("abc", 0), Some(""));
}

#[test]
fn a_typed_position_is_held_to_the_slides_neighbourhood_and_a_non_number_is_zero() {
    assert_eq!(frame_value(120.0), 120.0);
    assert_eq!(frame_value(-35.5), -35.5);
    assert_eq!(frame_value(1.0e9), MAX_FRAME);
    assert_eq!(frame_value(-1.0e9), -MAX_FRAME);
    assert_eq!(frame_value(f32::NAN), 0.0);
    assert_eq!(frame_value(f32::INFINITY), 0.0);
    assert_eq!(frame_value(f32::NEG_INFINITY), 0.0);
}

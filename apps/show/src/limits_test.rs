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

const _: () = assert!(MAX_MARKDOWN_BYTES >= MAX_OUTLINE_CHARS * 4, "a slide's longest text fits in the file");
const _: () = assert!(MAX_MARKDOWN_BYTES as u64 <= azul_appkit::docs::MAX_OPEN_BYTES, "the kit opens every file this app reads");
const _: () = assert!(MAX_TABLE_ROWS >= 100 && MAX_TABLE_COLUMNS >= 12, "a table of a talk fits");
const _: () = assert!(MAX_SLIDE_PARTS >= 100, "a slide of a talk fits");
const _: () = assert!(MAX_DIV_DEPTH >= 4, "a group in a column in a pinned wrapper fits");

#[test]
fn a_markdown_file_within_the_cap_is_read_whole() {
    assert_eq!(markdown_head(""), ("", None));
    assert_eq!(markdown_head("# a\n---\n# b\n"), ("# a\n---\n# b\n", None));
    let exact = "x".repeat(MAX_MARKDOWN_BYTES);
    assert_eq!(markdown_head(&exact).1, None);
}

#[test]
fn a_markdown_file_over_the_cap_is_cut_after_a_line_end_and_says_its_size() {
    let line = format!("{}\n", "x".repeat(99));
    let text = line.repeat(MAX_MARKDOWN_BYTES / 100 + 50);
    let (head, whole) = markdown_head(&text);
    assert_eq!(whole, Some(text.len()));
    assert!(head.len() <= MAX_MARKDOWN_BYTES);
    assert!(head.ends_with('\n'), "the cut leaves whole lines");
    assert!(head.len() + 100 > MAX_MARKDOWN_BYTES, "only the last line is lost");
}

#[test]
fn a_markdown_file_cut_inside_a_character_or_a_line_never_splits_a_character() {
    // one line of two-byte characters with no line end: the cut falls between characters
    let text = "\u{e4}".repeat(MAX_MARKDOWN_BYTES / 2 + 10);
    let (head, whole) = markdown_head(&text);
    assert_eq!(whole, Some(text.len()));
    assert!(head.len() <= MAX_MARKDOWN_BYTES);
    assert!(head.chars().all(|c| c == '\u{e4}'));
    // a four-byte character that straddles the cap
    let mut text = "a".repeat(MAX_MARKDOWN_BYTES - 2);
    text.push('\u{1f600}');
    text.push_str("tail");
    let (head, _) = markdown_head(&text);
    assert_eq!(head.len(), MAX_MARKDOWN_BYTES - 2);
}

const _: () = assert!(MAX_TEMPLATE_BYTES as u64 <= azul_appkit::docs::MAX_OPEN_BYTES, "the kit opens every file this app reads");
const _: () = assert!(MAX_TEMPLATE_PICTURE_BYTES * 2 <= MAX_TEMPLATE_BYTES, "a template holds more than one picture");
const _: () = assert!(MAX_TEMPLATE_FIXED >= 4 && MAX_TEMPLATE_SPECS >= 8, "a layout with a logo, a footer and a number fits");
const _: () = assert!(MIN_TEXT_SIZE >= 1.0 && MAX_TEXT_SIZE >= 200.0, "a title of a poster fits");
const _: () = assert!(MAX_MARKDOWN_PICTURES >= MAX_SLIDES, "a deck of one picture a slide fits");

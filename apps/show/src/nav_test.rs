//! The slide rows of the sidebar: their tags, how many are listed, what they say.

use azul_appkit::docs;

use super::*;

// the ranges of the tags do not meet, checked when the crate is built
const _: () = assert!(SLIDE_BASE > docs::NEW_TAG);
const _: () = assert!(SLIDE_BASE > docs::doc_tag(docs::MAX_OPEN_DOCS - 1), "above the last open deck");

#[test]
fn a_slide_rows_tag_is_its_index_in_a_range_of_its_own() {
    assert_eq!(slide_tag(0), SLIDE_BASE);
    assert_eq!(slide_tag(7), SLIDE_BASE + 7);
    for index in [0, 1, 99, MAX_SLIDE_ROWS - 1] {
        assert_eq!(slide_of_tag(slide_tag(index)), Some(index));
    }
}

#[test]
fn a_tag_outside_the_slide_range_names_no_slide() {
    assert_eq!(slide_of_tag(0), None, "tag 0 is no row");
    assert_eq!(slide_of_tag(SLIDE_BASE - 1), None);
    assert_eq!(slide_of_tag(SLIDE_BASE + MAX_SLIDE_ROWS), None, "the row after the last one");
    assert_eq!(slide_of_tag(usize::MAX), None);
}

#[test]
fn the_slide_rows_never_meet_the_open_decks_rows_or_the_new_row() {
    for index in [0, MAX_SLIDE_ROWS - 1] {
        assert_eq!(docs::doc_of_tag(slide_tag(index)), None);
    }
    assert_ne!(docs::NEW_TAG, slide_tag(0));
}

#[test]
fn a_short_deck_lists_every_slide_and_a_long_one_says_how_many_it_leaves_out() {
    assert_eq!(rows_for(0), (0, 0));
    assert_eq!(rows_for(4), (4, 0));
    assert_eq!(rows_for(MAX_SLIDE_ROWS), (MAX_SLIDE_ROWS, 0));
    assert_eq!(rows_for(MAX_SLIDE_ROWS + 1), (MAX_SLIDE_ROWS, 1));
    assert_eq!(rows_for(1_200), (MAX_SLIDE_ROWS, 700));
    let (shown, hidden) = rows_for(usize::MAX);
    assert_eq!(shown, MAX_SLIDE_ROWS);
    assert_eq!(shown + hidden, usize::MAX, "nothing is lost in the count");
}

#[test]
fn a_row_says_the_slides_number_and_its_title() {
    assert_eq!(row_label(1, "Title", "Untitled slide"), "1 Title");
    assert_eq!(row_label(12, "  Agenda  ", "Untitled slide"), "12 Agenda");
    assert_eq!(row_label(3, "Release\nsecond line", "Untitled slide"), "3 Release");
}

#[test]
fn a_slide_without_a_title_says_the_untitled_words_after_its_number() {
    assert_eq!(row_label(4, "", "Untitled slide"), "4 Untitled slide");
    assert_eq!(row_label(5, "   ", "Folie ohne Titel"), "5 Folie ohne Titel");
}

#[test]
fn a_long_title_is_cut_to_the_width_of_a_row() {
    let long = "w".repeat(docs::NAME_CHARS * 2);
    let said = row_label(2, &long, "Untitled slide");
    assert!(said.starts_with("2 "), "{said}");
    assert!(said.ends_with('\u{2026}'), "{said}");
    assert_eq!(said.chars().count(), 2 + docs::NAME_CHARS, "the number, a blank, the cut title");
}

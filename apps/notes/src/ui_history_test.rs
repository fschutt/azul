//! The rows of the history drawer.

use super::*;

#[test]
fn a_row_is_forty_px_tall_on_a_desktop_and_forty_eight_on_a_phone() {
    assert!(row_css(false, false).contains("height: 40px; min-height: 40px;"), "{}", row_css(false, false));
    assert!(row_css(true, false).contains("height: 48px; min-height: 48px;"), "{}", row_css(true, false));
}

#[test]
fn only_the_chosen_row_is_lit() {
    assert!(row_css(false, true).contains("background: system:selection-background-inactive;"));
    assert!(!row_css(false, false).contains("selection-background"));
}

#[test]
fn a_row_puts_its_date_at_the_left_and_its_words_at_the_right() {
    let css = row_css(false, false);
    assert!(css.contains("flex-direction: row;") && css.contains("justify-content: space-between;"), "{css}");
}

#[test]
fn a_version_says_its_words_and_one_that_was_not_counted_says_none() {
    let _words = crate::l10n::in_english();
    assert_eq!(words_text(Some(1)), "1 word");
    assert_eq!(words_text(Some(41)), "41 words");
    assert_eq!(words_text(None), "");
}

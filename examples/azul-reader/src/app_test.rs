//! What the app takes for the chapter to show.

use super::*;

#[test]
fn a_chapter_is_the_one_to_show_only_for_the_open_book_and_the_layout_on_screen() {
    let now = "411x721/36/15/serif/true/flora";
    assert!(is_fresh("book-a", now, "book-a", now));
    // another book
    assert!(!is_fresh("book-b", now, "book-a", now));
    // the same book laid out for another size (the text size changed, the strip opened, the window was resized): not to show
    assert!(!is_fresh("book-a", "411x721/23/15/serif/true/flora", "book-a", now));
    assert!(!is_fresh("book-a", "411x818/36/15/serif/true/flora", "book-a", now));
}

#[test]
fn with_no_book_open_there_is_no_chapter_to_show() {
    let st = AppState::new(
        RefAny::new(0u8),
        std::path::PathBuf::from("."),
        crate::settings::ReadingSettings::default(),
        false,
    );
    assert!(st.fresh_chapter().is_none());
}

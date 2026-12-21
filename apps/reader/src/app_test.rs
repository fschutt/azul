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

#[test]
fn a_library_that_was_read_while_a_book_came_and_one_went_is_put_right() {
    let entry = |id: &str| LibraryEntry {
        info: BookInfo {
            id: id.to_string(),
            title: id.to_string(),
            authors: Vec::new(),
            language: String::new(),
            format: crate::library::Format::Text,
            original_name: format!("{id}.txt"),
            added: 1,
            size: 1,
            has_cover: false,
        },
        state: BookState::default(),
    };
    let mut st = AppState::new(RefAny::new(0u8), PathBuf::from("."), ReadingSettings::default(), false);
    st.entries = vec![entry("old"), entry("new")];
    st.added.push("new".to_string());
    st.removed.push("gone".to_string());
    st.take_entries(vec![entry("gone"), entry("kept")]);
    let ids: Vec<&str> = st.entries.iter().map(|e| e.info.id.as_str()).collect();
    assert_eq!(ids, ["kept", "new"], "the book of another device that is gone goes, the one just added stays");
}

#[test]
fn a_newer_place_in_a_book_waits_for_the_write_of_the_older_one() {
    let mut st = AppState::new(RefAny::new(0u8), PathBuf::from("."), ReadingSettings::default(), false);
    assert_eq!(st.state_to_write("a", vec![1]), Some(vec![1]));
    assert_eq!(st.state_to_write("a", vec![2]), None, "the first is on its way");
    assert_eq!(st.state_to_write("a", vec![3]), None);
    assert_eq!(st.state_to_write("b", vec![9]), Some(vec![9]), "another book is another file");
    assert_eq!(st.state_written("a"), Some(vec![3]), "the newest is written, the one between is not");
    assert_eq!(st.state_written("a"), None);
    assert_eq!(st.state_to_write("a", vec![4]), Some(vec![4]));
}

//! The page's canvas options: the plain page, a phone's margins, the blank page's placeholder, no
//! keyboard on its own.

use azul_appkit::flow::FlowPaper;

use super::*;

#[test]
fn the_page_is_the_plain_flow_with_the_scrollers_id_and_never_takes_the_keyboard_by_itself() {
    let _words = crate::l10n::in_english();
    let note = Note::new("n", "Work", 1);
    for phone in [false, true] {
        let o = options(&note, phone);
        assert_eq!(o.dom_id, "__aznotes_note-scroll");
        assert_eq!(o.paper, FlowPaper::Plain);
        assert_eq!(o.phone, phone);
        assert!(!o.autofocus, "opening a page from the sidebar must not raise a phone's keyboard");
        assert_eq!(o.lift, 0.0, "the frame ends where the keyboard begins: the room is not counted twice");
    }
}

#[test]
fn only_a_blank_page_says_where_to_write() {
    let _words = crate::l10n::in_english();
    let blank = Note::new("n", "Work", 1);
    assert!(options(&blank, false).blank);
    let mut written = Note::new("w", "Work", 1);
    written.doc = azul::widgets::RichTextDoc::create_from_markdown("# Title\n\nSome words.\n");
    assert!(!options(&written, false).blank);
}

use super::*;
use crate::widgets::rich_text::doc::{RichBlock, RichBlockKind, RichFormats, RichRun, RichTextDoc};

fn state() -> RichTextEditorState {
    let bold = RichFormats { bold: true, ..RichFormats::create() };
    let runs = alloc::vec![RichRun::plain("Die "), RichRun { formats: bold, ..RichRun::plain("Hausstür") }, RichRun::plain(" ist neu")];
    RichTextEditorState::create(RichTextDoc::from_blocks(alloc::vec![RichBlock::new(RichBlockKind::Paragraph, runs), RichBlock::paragraph("zwei")]))
}

fn span(block: usize, start: usize, end: usize) -> RichTextSpan {
    RichTextSpan { block, start, end }
}

#[test]
fn another_word_takes_the_format_of_the_one_before_it() {
    let mut s = state();
    let text = s.doc.block(0).expect("a block").flat();
    let at = text.find("Hausstür").expect("the word");
    assert!(s.replace_in_doc(span(0, at, at + "Hausstür".len()), "Haustür"));
    let block = s.doc.block(0).expect("a block");
    assert_eq!(block.flat(), "Die Haustür ist neu");
    let runs: Vec<(&str, bool)> = block.runs.as_ref().iter().map(|r| (r.as_str(), r.formats.bold)).collect();
    assert_eq!(runs, [("Die ", false), ("Haustür", true), (" ist neu", false)]);
    assert_eq!((s.caret_block, s.caret_byte), (0, at + "Haustür".len()));
    assert_eq!(s.revision, 1);
    // one undo step
    assert!(s.can_undo());
}

#[test]
fn a_range_that_does_not_fit_does_no_harm() {
    let mut s = state();
    assert!(!s.replace_in_doc(span(9, 0, 1), "x"));
    // the same text is no change
    assert!(!s.replace_in_doc(span(1, 0, 4), "zwei"));
    assert!(!s.can_undo());
    // past the end, backwards, inside a letter (the u with dots has two bytes)
    assert!(s.replace_in_doc(span(1, 2, 99), "x"));
    assert_eq!(s.doc.block(1).expect("a block").flat(), "zwx");
    assert!(s.replace_in_doc(span(1, 3, 1), "y"));
    assert_eq!(s.doc.block(1).expect("a block").flat(), "zwxy");
    let u = s.doc.block(0).expect("a block").flat().find('ü').expect("the letter");
    assert!(s.replace_in_doc(span(0, u + 1, u + 2), "u"));
    assert!(s.doc.block(0).expect("a block").flat().contains("Hausstur"));
}

#[test]
fn a_page_shows_its_part_of_a_range() {
    let whole = PagePlace { first: 0, start_byte: 0, cut: None };
    assert_eq!(seen(&span(3, 4, 9), &whole), Some((4, 9)));
    assert_eq!(seen(&span(3, 9, 9), &whole), None);
    // a page from byte 6 of block 2 to byte 5 of block 4
    let page = PagePlace { first: 2, start_byte: 6, cut: Some((4, 5)) };
    assert_eq!(seen(&span(1, 0, 3), &page), None);
    assert_eq!(seen(&span(2, 0, 5), &page), None);
    assert_eq!(seen(&span(2, 4, 9), &page), Some((0, 3)));
    assert_eq!(seen(&span(3, 1, 2), &page), Some((1, 2)));
    assert_eq!(seen(&span(4, 3, 9), &page), Some((3, 5)));
    assert_eq!(seen(&span(4, 6, 9), &page), None);
}

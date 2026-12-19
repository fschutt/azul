//! The word count pane's counts.

use azul::widgets::RichTextDoc;

use super::*;

fn model(markdown: &str) -> DocumentModel {
    DocumentModel::from_doc(crate::model::new_document_id(), RichTextDoc::create_from_markdown(markdown), String::new())
}

#[test]
fn a_paragraph_is_a_block_with_text_and_a_document_has_one_page_at_least() {
    let doc = model("# Title\n\nOne two three.\n\nFour five.\n");
    let c = counts(&doc);
    assert_eq!(c.words, doc.word_count());
    assert_eq!(c.paragraphs, 3, "the heading and the two paragraphs");
    assert_eq!(c.characters, "Title".len() + "One two three.".len() + "Four five.".len());
    assert_eq!(c.pages, 1);
}

#[test]
fn an_empty_document_counts_nothing_on_its_one_page() {
    let c = counts(&model(""));
    assert_eq!((c.words, c.characters, c.paragraphs, c.pages), (0, 0, 0, 1));
}

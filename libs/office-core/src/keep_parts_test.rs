use super::*;
use crate::{docx::{Block, Document}, patch};

fn parts_of(bytes: &[u8]) -> Parts<'_> {
    Parts::of(bytes, patch::listing(bytes).expect("a package"), "word/document.xml")
}

#[test]
fn names_of_parts_are_found_from_their_folder() {
    assert_eq!(resolve("word/", "media/image1.png"), "word/media/image1.png");
    assert_eq!(resolve("word/", "../customXml/item1.xml"), "customXml/item1.xml");
    assert_eq!(resolve("word/", "/word/styles.xml"), "word/styles.xml");
    assert_eq!(resolve("", "../../x.xml"), "x.xml");
}

#[test]
fn a_link_is_one_relation_however_often_it_is_used() {
    let bytes = docx::write(&Document { blocks: vec![Block::paragraph("x")], ..Document::default() }).expect("a file");
    let mut parts = parts_of(&bytes);
    let a = parts.link("https://example.org/?a&b=\"c\"", "w:", "xmlns:r=");
    assert_eq!(a, parts.link("https://example.org/?a&b=\"c\"", "w:", "xmlns:r="));
    assert!(a.starts_with("r:id=\"rId"));
    assert_eq!(parts.link("#place", "w:", ""), "w:anchor=\"place\"");
    assert!(parts.link("https://example.org/2", "w:", "<w:document>").starts_with("xmlns:r="));
    assert!(roxmltree::Document::parse(&parts.rels.xml).is_ok(), "{}", parts.rels.xml);
}

#[test]
fn our_styles_and_lists_are_whole_elements() {
    for need in [Need::Heading(1), Need::Heading(6), Need::List, Need::Quote, Need::Code, Need::Link, Need::Table] {
        let own = docx::own_style(&need.names().1);
        assert!(own.starts_with("<w:style ") && own.ends_with("</w:style>") && own.matches("<w:style ").count() == 1, "{need:?}: {own}");
    }
    for n in 0..4 {
        let own = docx::own_list(n);
        assert!(own.starts_with("<w:abstractNum ") && own.ends_with("</w:abstractNum>") && own.matches("<w:lvl ").count() == 9);
    }
}

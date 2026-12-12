use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use super::*;
use crate::package::read_part;

const DOCUMENT: &str = "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>\
<w:p><w:pPr><w:pStyle w:val=\"Heading1\"/></w:pPr><w:r><w:t>Title</w:t></w:r></w:p>\
<w:p><w:r><w:t xml:space=\"preserve\">Hello </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>bold</w:t></w:r><w:r><w:t xml:space=\"preserve\"> world &amp; more</w:t></w:r></w:p>\
<w:p><w:r><w:t>Same</w:t></w:r></w:p>\
<w:p><w:r><w:t>Same</w:t></w:r></w:p>\
<w:p><w:r><w:t>Tab</w:t></w:r><w:r><w:tab/></w:r></w:p>\
<w:p><w:r><w:t>ab</w:t></w:r><w:r><w:t>cd</w:t></w:r></w:p>\
<w:sectPr/></w:body></w:document>";

fn docx() -> Vec<u8> {
    let picture: Vec<u8> = (0..3000u32).map(|i| (i % 251) as u8).collect();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in [
        ("[Content_Types].xml", b"<Types/>".to_vec()),
        ("word/document.xml", DOCUMENT.as_bytes().to_vec()),
        ("word/styles.xml", b"<w:styles/>".to_vec()),
        ("word/media/image1.png", picture),
    ] {
        zip.start_file(name, SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn main_part(file: &[u8]) -> String {
    String::from_utf8(read_part(file, "word/document.xml", 1 << 20).unwrap()).unwrap()
}

fn edit(paragraph: &str, run_start: usize, old: &str, new: &str) -> TextEdit {
    TextEdit { paragraph: paragraph.into(), nth: 0, of: 1, run_start, old: old.into(), new: new.into() }
}

fn well_formed(xml: &str) {
    roxmltree::Document::parse(xml).unwrap_or_else(|e| panic!("{e}: {xml}"));
}

#[test]
fn the_text_of_one_run_changes_and_everything_else_stays() {
    let file = docx();
    let result = patch(&file, &[edit("Hello bold world & more", 10, " world & more", " there & more")]).unwrap();
    let xml = main_part(&result);
    well_formed(&xml);
    assert_eq!(xml, DOCUMENT.replace(" world &amp; more", " there &amp; more"));
    let cmp = patch::compare(&file, &result).unwrap();
    assert_eq!(cmp.changed, vec!["word/document.xml".to_string()]);
    assert!(cmp.missing.is_empty() && cmp.new.is_empty());
}

#[test]
fn text_typed_at_the_start_of_a_run_goes_into_that_run() {
    let result = patch(&docx(), &[edit("Hello bold world & more", 0, "Hello ", "Oh, Hello ")]).unwrap();
    let xml = main_part(&result);
    well_formed(&xml);
    assert!(xml.contains("<w:t xml:space=\"preserve\">Oh, Hello </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>bold</w:t>"), "{xml}");
}

#[test]
fn text_typed_in_the_bold_run_stays_in_the_bold_run_and_a_space_is_kept() {
    let result = patch(&docx(), &[edit("Hello bold world & more", 6, "bold", "bold ")]).unwrap();
    let xml = main_part(&result);
    well_formed(&xml);
    assert!(xml.contains("<w:t xml:space=\"preserve\">bold </w:t>"), "the text node keeps its trailing space: {xml}");
}

#[test]
fn two_changes_in_one_paragraph_are_both_made() {
    let result = patch(&docx(), &[edit("Hello bold world & more", 0, "Hello ", "Hi "), edit("Hello bold world & more", 10, " world & more", " world")]).unwrap();
    let xml = main_part(&result);
    well_formed(&xml);
    assert!(xml.contains(">Hi </w:t>") && xml.contains("> world</w:t>") && !xml.contains("more"), "{xml}");
}

#[test]
fn a_change_across_two_nodes_of_one_run_is_made_in_both() {
    let result = patch(&docx(), &[edit("abcd", 0, "abcd", "abXd")]).unwrap();
    let xml = main_part(&result);
    well_formed(&xml);
    assert!(xml.contains("<w:t>ab</w:t></w:r><w:r><w:t>Xd</w:t>"), "{xml}");
}

#[test]
fn equal_paragraphs_are_told_apart_by_their_place() {
    let mut second = edit("Same", 0, "Same", "Other");
    second.nth = 1;
    second.of = 2;
    let result = patch(&docx(), &[second]).unwrap();
    let xml = main_part(&result);
    well_formed(&xml);
    assert!(xml.contains("<w:t>Same</w:t></w:r></w:p><w:p><w:r><w:t>Other</w:t>"), "{xml}");
    // the editor and the file disagree about how many there are
    assert!(matches!(patch(&docx(), &[edit("Same", 0, "Same", "Other")]), Err(Unpatchable::Ambiguous(_))));
}

#[test]
fn what_cannot_be_found_is_named_and_nothing_is_guessed() {
    assert!(matches!(patch(&docx(), &[edit("No such paragraph", 0, "No", "A")]), Err(Unpatchable::NotFound(_))));
    // a paragraph with a tab is not matched by its text
    assert!(matches!(patch(&docx(), &[edit("Tab", 0, "Tab", "Tap")]), Err(Unpatchable::NotFound(_))));
    // the run is not where the edit says
    assert!(matches!(patch(&docx(), &[edit("Title", 1, "Title", "Titel")]), Err(Unpatchable::Moved(_))));
    assert!(matches!(patch(b"not a zip", &[]), Err(Unpatchable::NoMain)));
    // no edit: the same file content
    assert_eq!(patch(&docx(), &[]).unwrap(), docx());
}

const SLIDE: &str = "<p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
<p:sp><p:txBody><a:bodyPr/><a:p><a:r><a:rPr lang=\"en-US\"/><a:t>Quarterly plan</a:t></a:r></a:p><a:p><a:r><a:t>Costs </a:t></a:r><a:r><a:rPr b=\"1\"/><a:t>fell</a:t></a:r><a:br/><a:r><a:t>again</a:t></a:r></a:p></p:txBody></p:sp>\
<p:sp><p:txBody><a:p><a:r><a:t>Thanks</a:t></a:r></a:p></p:txBody></p:sp>\
</p:spTree></p:cSld></p:sld>";

fn pptx() -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in [("[Content_Types].xml", b"<Types/>".to_vec()), ("ppt/slides/slide1.xml", SLIDE.as_bytes().to_vec()), ("ppt/slides/slide2.xml", b"<p:sld/>".to_vec())] {
        zip.start_file(name, SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn the_text_of_a_slide_changes_and_every_other_part_stays() {
    let file = pptx();
    assert_eq!(paragraph_texts(SLIDE).unwrap(), ["Quarterly plan", "Thanks"], "a paragraph with a line break is not offered");
    let result = patch_part(&file, "ppt/slides/slide1.xml", &[edit("Quarterly plan", 10, "plan", "plans")]).unwrap();
    let xml = String::from_utf8(read_part(&result, "ppt/slides/slide1.xml", 1 << 20).unwrap()).unwrap();
    well_formed(&xml);
    assert_eq!(xml, SLIDE.replace("Quarterly plan", "Quarterly plans"));
    let cmp = patch::compare(&file, &result).unwrap();
    assert_eq!(cmp.changed, vec!["ppt/slides/slide1.xml".to_string()]);
    // a paragraph with a line break cannot be found by its text, and a part that is not there is no part
    assert!(matches!(patch_part(&file, "ppt/slides/slide1.xml", &[edit("Costs fell\nagain", 0, "Costs ", "Costs, ")]), Err(Unpatchable::NotFound(_))));
    assert_eq!(patch_part(&file, "ppt/slides/slide9.xml", &[]), Err(Unpatchable::NoMain));
    // no change is the file itself
    assert_eq!(patch_part(&file, "ppt/slides/slide2.xml", &[]).unwrap(), file);
}

#[test]
fn the_slides_of_a_presentation_are_listed_in_its_own_order() {
    let presentation = "<p:presentation xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><p:sldIdLst><p:sldId id=\"257\" r:id=\"rId3\"/><p:sldId id=\"256\" r:id=\"rId2\"/></p:sldIdLst></p:presentation>";
    let rels = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slides/slide1.xml\"/><Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"/ppt/slides/slide2.xml\"/><Relationship Id=\"rId1\" Type=\"x/theme\" Target=\"theme/theme1.xml\"/></Relationships>";
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in [("ppt/presentation.xml", presentation), ("ppt/_rels/presentation.xml.rels", rels)] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    let file = zip.finish().unwrap().into_inner();
    assert_eq!(slide_parts(&file), ["ppt/slides/slide2.xml", "ppt/slides/slide1.xml"]);
    assert!(slide_parts(&docx()).is_empty());
    assert!(slide_parts(b"not a zip").is_empty());
}

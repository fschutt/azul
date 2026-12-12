use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use super::*;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

const TITLE: &str = "<w:p><w:pPr><w:pStyle w:val=\"Heading1\"/></w:pPr><w:r><w:t>Title</w:t></w:r></w:p>";
const FIRST: &str = "<w:p><w:pPr><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"3\"/></w:numPr></w:pPr><w:r><w:t>First item</w:t></w:r></w:p>";
const SECOND: &str = "<w:p><w:pPr><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"3\"/></w:numPr></w:pPr><w:r><w:t>Second item</w:t></w:r></w:p>";
const MIXED: &str = "<w:p w:rsidR=\"00A1\"><w:r><w:rPr><w:rFonts w:ascii=\"Calibri\"/><w:sz w:val=\"24\"/></w:rPr><w:t xml:space=\"preserve\">Plain then </w:t></w:r>\
<w:r><w:rPr><w:rFonts w:ascii=\"Calibri\"/><w:b/><w:sz w:val=\"24\"/></w:rPr><w:t>bold</w:t></w:r>\
<w:r><w:rPr><w:rFonts w:ascii=\"Calibri\"/><w:sz w:val=\"24\"/></w:rPr><w:t xml:space=\"preserve\"> end</w:t></w:r></w:p>";
const LOUD: &str = "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Loud</w:t></w:r></w:p>";
const LINK: &str = "<w:p><w:r><w:t xml:space=\"preserve\">Link </w:t></w:r><w:hyperlink r:id=\"rId9\"><w:r><w:t>here</w:t></w:r></w:hyperlink></w:p>";
const LAST: &str = "<w:p><w:r><w:t>Last</w:t></w:r></w:p>";

fn document(body: &[&str]) -> String {
    format!("<w:document xmlns:w=\"{W}\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><w:body>{}<w:sectPr/></w:body></w:document>", body.concat())
}

fn standard() -> String {
    document(&[TITLE, FIRST, SECOND, MIXED, LOUD, LINK, LAST])
}

fn anchor(text: &str) -> Anchor {
    Anchor { paragraph: text.to_string(), nth: 0, of: 1 }
}

fn plain(text: &str) -> Run {
    Run::plain(text)
}

fn calibri() -> Run {
    Run { family: Some("Calibri".into()), half_points: 24, ..Run::default() }
}

fn calibri_text(text: &str, bold: bool) -> Run {
    Run { text: text.to_string(), bold, ..calibri() }
}

/// The runs the editor has for the paragraph MIXED.
fn mixed_runs() -> Vec<Run> {
    vec![calibri_text("Plain then ", false), calibri_text("bold", true), calibri_text(" end", false)]
}

fn well_formed(xml: &str) {
    roxmltree::Document::parse(xml).unwrap_or_else(|e| panic!("{e}: {xml}"));
}

fn made(xml: &str, changes: &[Change]) -> String {
    let out = edit_xml(xml, changes).expect("the changes are made");
    well_formed(&out);
    out
}

/// The text of every paragraph, in order.
fn texts(xml: &str) -> Vec<String> {
    paragraphs(xml).unwrap().into_iter().filter(|p| p.has_text || p.closed).map(|p| p.text).collect()
}

#[test]
fn a_word_made_bold_splits_a_run_and_each_run_keeps_the_properties_of_the_run_it_looks_like() {
    let new = vec![calibri_text("Plain ", false), calibri_text("then bold", true), calibri_text(" end", false)];
    let out = made(&standard(), &[Change::Runs { at: anchor("Plain then bold end"), old: mixed_runs(), new }]);
    let plain_rpr = "<w:rPr><w:rFonts w:ascii=\"Calibri\"/><w:sz w:val=\"24\"/></w:rPr>";
    let bold_rpr = "<w:rPr><w:rFonts w:ascii=\"Calibri\"/><w:b/><w:sz w:val=\"24\"/></w:rPr>";
    let expected = format!(
        "<w:p w:rsidR=\"00A1\"><w:r>{plain_rpr}<w:t xml:space=\"preserve\">Plain </w:t></w:r><w:r>{bold_rpr}<w:t xml:space=\"preserve\">then bold</w:t></w:r><w:r>{plain_rpr}<w:t xml:space=\"preserve\"> end</w:t></w:r></w:p>"
    );
    assert_eq!(out, standard().replace(MIXED, &expected));
}

#[test]
fn a_format_no_run_has_is_made_from_the_run_it_is_applied_to() {
    let new = vec![Run { italic: true, ..calibri_text("Plain", false) }, calibri_text(" then ", false), calibri_text("bold", true), calibri_text(" end", false)];
    let out = made(&standard(), &[Change::Runs { at: anchor("Plain then bold end"), old: mixed_runs(), new }]);
    assert!(out.contains("<w:r><w:rPr><w:rFonts w:ascii=\"Calibri\"/><w:i/><w:iCs/><w:sz w:val=\"24\"/></w:rPr><w:t xml:space=\"preserve\">Plain</w:t></w:r>"), "{out}");
    // the other runs are as they were
    assert!(out.contains("<w:r><w:rPr><w:rFonts w:ascii=\"Calibri\"/><w:b/><w:sz w:val=\"24\"/></w:rPr><w:t xml:space=\"preserve\">bold</w:t></w:r>"), "{out}");
}

#[test]
fn a_colour_a_size_and_a_highlight_are_set_where_the_schema_puts_them_and_taken_away_again() {
    let coloured = Run { color: Some([255, 0, 0]), half_points: 32, highlight: Some([255, 255, 0]), underline: true, ..calibri_text("Plain then ", false) };
    let old = mixed_runs();
    let new = vec![coloured, old[1].clone(), old[2].clone()];
    let out = made(&standard(), &[Change::Runs { at: anchor("Plain then bold end"), old, new }]);
    let rpr = "<w:rPr><w:rFonts w:ascii=\"Calibri\"/><w:color w:val=\"FF0000\"/><w:sz w:val=\"32\"/><w:szCs w:val=\"32\"/><w:u w:val=\"single\"/><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"FFFF00\"/></w:rPr>";
    assert!(out.contains(&format!("<w:r>{rpr}<w:t xml:space=\"preserve\">Plain then </w:t></w:r>")), "{out}");
    // back to the look the file had: the size goes, and so do the colour and the highlight
    let again = made(&out, &[Change::Runs { at: anchor("Plain then bold end"), old: vec![Run { color: Some([255, 0, 0]), half_points: 32, highlight: Some([255, 255, 0]), underline: true, ..calibri_text("Plain then ", false) }, mixed_runs()[1].clone(), mixed_runs()[2].clone()], new: mixed_runs() }]);
    // a rewritten run says that its spaces count: `<w:t>bold</w:t>` becomes `<w:t xml:space="preserve">bold</w:t>`, and nothing else is different
    let same_but_for_that = MIXED.replace("<w:t>bold</w:t>", "<w:t xml:space=\"preserve\">bold</w:t>");
    assert_eq!(again, standard().replace(MIXED, &same_but_for_that), "the paragraph is as it was when the formats are as they were");
}

#[test]
fn a_run_made_plain_that_a_style_may_make_bold_says_so() {
    let new = vec![plain("Loud")];
    let old = vec![Run { bold: true, ..plain("Loud") }];
    let out = made(&standard(), &[Change::Runs { at: anchor("Loud"), old, new }]);
    assert!(out.contains("<w:p><w:r><w:rPr><w:b w:val=\"0\"/><w:bCs w:val=\"0\"/></w:rPr><w:t xml:space=\"preserve\">Loud</w:t></w:r></w:p>"), "{out}");
}

#[test]
fn a_tab_and_a_line_break_in_a_run_are_the_elements_word_has_for_them() {
    let old = vec![plain("Last")];
    let new = vec![plain("a\tb\nc")];
    let out = made(&standard(), &[Change::Runs { at: anchor("Last"), old, new }]);
    assert!(out.contains("<w:r><w:t xml:space=\"preserve\">a</w:t><w:tab/><w:t xml:space=\"preserve\">b</w:t><w:br/><w:t xml:space=\"preserve\">c</w:t></w:r>"), "{out}");
}

#[test]
fn a_link_is_not_written_here() {
    let new = vec![Run { link: Some("https://example.org".into()), ..plain("Last") }];
    let result = edit_xml(&standard(), &[Change::Runs { at: anchor("Last"), old: vec![plain("Last")], new }]);
    assert!(matches!(result, Err(Unpatchable::Malformed(_))), "{result:?}");
}

#[test]
fn a_new_paragraph_after_a_list_item_is_an_item_of_the_same_list() {
    let change = Change::Insert { place: Place::After(anchor("First item")), like: anchor("First item"), like_runs: vec![plain("First item")], runs: vec![plain("Between")] };
    let out = made(&standard(), &[change]);
    let item = "<w:p><w:pPr><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"3\"/></w:numPr></w:pPr><w:r><w:t xml:space=\"preserve\">Between</w:t></w:r></w:p>";
    assert_eq!(out, standard().replace(FIRST, &format!("{FIRST}{item}")));
    assert_eq!(texts(&out)[..4], ["Title", "First item", "Between", "Second item"]);
}

#[test]
fn a_new_paragraph_before_the_first_one_and_two_after_one_paragraph_keep_their_order() {
    let before = Change::Insert { place: Place::Before(anchor("Title")), like: anchor("Title"), like_runs: vec![plain("Title")], runs: vec![plain("Above")] };
    let one = Change::Insert { place: Place::After(anchor("Last")), like: anchor("Last"), like_runs: vec![plain("Last")], runs: vec![plain("One")] };
    let two = Change::Insert { place: Place::After(anchor("Last")), like: anchor("Last"), like_runs: vec![plain("Last")], runs: vec![plain("Two")] };
    let out = made(&standard(), &[two.clone(), before, one.clone()].map(|c| c));
    // the order of the changes is the order in the file: `two` was given first
    let list = texts(&out);
    assert_eq!(list[0], "Above");
    assert_eq!(list[1], "Title");
    assert_eq!(list[list.len() - 2..], ["Two", "One"], "{list:?}");
    assert!(out.contains("<w:pPr><w:pStyle w:val=\"Heading1\"/></w:pPr><w:r><w:t xml:space=\"preserve\">Above</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val=\"Heading1\"/></w:pPr><w:r><w:t>Title"));
}

#[test]
fn an_empty_new_paragraph_has_the_properties_and_no_run() {
    let change = Change::Insert { place: Place::After(anchor("Second item")), like: anchor("Second item"), like_runs: vec![plain("Second item")], runs: Vec::new() };
    let out = made(&standard(), &[change]);
    assert!(out.contains(&format!("{SECOND}<w:p><w:pPr><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"3\"/></w:numPr></w:pPr></w:p>")), "{out}");
}

#[test]
fn a_new_paragraph_takes_the_formats_of_the_run_that_looks_like_it() {
    let like_runs = mixed_runs();
    let runs = vec![calibri_text("bold again", true)];
    let change = Change::Insert { place: Place::After(anchor("Plain then bold end")), like: anchor("Plain then bold end"), like_runs, runs };
    let out = made(&standard(), &[change]);
    assert!(out.contains("</w:p><w:p><w:r><w:rPr><w:rFonts w:ascii=\"Calibri\"/><w:b/><w:sz w:val=\"24\"/></w:rPr><w:t xml:space=\"preserve\">bold again</w:t></w:r></w:p>"), "{out}");
}

#[test]
fn a_deleted_paragraph_is_gone_with_all_of_its_element() {
    let out = made(&standard(), &[Change::Delete { at: anchor("Second item") }]);
    assert_eq!(out, standard().replace(SECOND, ""));
}

#[test]
fn a_paragraph_replaced_is_deleted_and_the_new_one_stands_in_its_place() {
    let new = Change::Insert { place: Place::After(anchor("Second item")), like: anchor("Second item"), like_runs: vec![plain("Second item")], runs: vec![plain("Replacement")] };
    let out = made(&standard(), &[Change::Delete { at: anchor("Second item") }, new]);
    let list = texts(&out);
    assert_eq!(list[..4], ["Title", "First item", "Replacement", "Plain then bold end"], "{list:?}");
}

#[test]
fn a_paragraph_that_is_changed_and_deleted_is_a_change_that_cannot_be_made() {
    let runs = Change::Runs { at: anchor("Last"), old: vec![plain("Last")], new: vec![plain("Latest")] };
    let result = edit_xml(&standard(), &[runs, Change::Delete { at: anchor("Last") }]);
    assert!(matches!(result, Err(Unpatchable::Moved(_))), "{result:?}");
}

#[test]
fn a_paragraph_with_a_link_a_field_or_a_section_break_is_not_rewritten_or_deleted() {
    let linked = Change::Runs { at: anchor("Link here"), old: vec![plain("Link here")], new: vec![plain("Link there")] };
    assert!(matches!(edit_xml(&standard(), &[linked]), Err(Unpatchable::Moved(_))));
    let gone = Change::Delete { at: anchor("Link here") };
    assert!(matches!(edit_xml(&standard(), &[gone]), Err(Unpatchable::Moved(_))));
    let section = "<w:p><w:pPr><w:sectPr/></w:pPr><w:r><w:t>Section end</w:t></w:r></w:p>";
    let xml = document(&[LAST, section, TITLE]);
    assert!(matches!(edit_xml(&xml, &[Change::Delete { at: anchor("Section end") }]), Err(Unpatchable::Moved(_))));
    let model = Change::Insert { place: Place::After(anchor("Last")), like: anchor("Section end"), like_runs: vec![plain("Section end")], runs: vec![plain("x")] };
    assert!(matches!(edit_xml(&xml, &[model]), Err(Unpatchable::Moved(_))), "a section break is not copied");
}

#[test]
fn a_paragraph_the_file_has_more_or_fewer_of_than_the_editor_is_not_found_by_its_text() {
    let xml = document(&[LAST, LAST, TITLE]);
    let one = Change::Delete { at: Anchor { paragraph: "Last".into(), nth: 0, of: 1 } };
    assert!(matches!(edit_xml(&xml, &[one]), Err(Unpatchable::Ambiguous(_))));
    let second = Change::Delete { at: Anchor { paragraph: "Last".into(), nth: 1, of: 2 } };
    let out = made(&xml, &[second]);
    assert_eq!(out, document(&[LAST, TITLE]));
    assert!(matches!(edit_xml(&xml, &[Change::Delete { at: anchor("Nowhere") }]), Err(Unpatchable::NotFound(_))));
}

#[test]
fn the_text_of_the_editor_must_be_the_text_of_the_paragraph() {
    let change = Change::Runs { at: anchor("Last"), old: vec![plain("Lost")], new: vec![plain("Latest")] };
    assert!(matches!(edit_xml(&standard(), &[change]), Err(Unpatchable::Moved(_))));
}

#[test]
fn a_body_that_would_not_end_with_a_paragraph_is_not_written() {
    let xml = "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body><w:p><w:r><w:t>A</w:t></w:r></w:p><w:tbl><w:tr/></w:tbl><w:p><w:r><w:t>B</w:t></w:r></w:p><w:sectPr/></w:body></w:document>";
    let result = edit_xml(xml, &[Change::Delete { at: anchor("B") }]);
    assert!(matches!(result, Err(Unpatchable::Moved(_))), "{result:?}");
    assert!(edit_xml(xml, &[Change::Delete { at: anchor("A") }]).is_ok());
}

#[test]
fn a_new_paragraph_cannot_go_next_to_a_paragraph_of_a_table() {
    let xml = "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body><w:tbl><w:tr><w:tc><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>B</w:t></w:r></w:p></w:body></w:document>";
    let change = Change::Insert { place: Place::After(anchor("Cell")), like: anchor("B"), like_runs: vec![plain("B")], runs: vec![plain("x")] };
    assert!(matches!(edit_xml(xml, &[change]), Err(Unpatchable::Moved(_))));
}

fn docx() -> Vec<u8> {
    let picture: Vec<u8> = (0..3000u32).map(|i| (i % 251) as u8).collect();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in [
        ("[Content_Types].xml", b"<Types/>".to_vec()),
        ("word/document.xml", standard().into_bytes()),
        ("word/styles.xml", b"<w:styles/>".to_vec()),
        ("word/media/image1.png", picture),
    ] {
        zip.start_file(name, SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn the_file_gets_the_changes_and_every_other_part_stays_byte_for_byte() {
    let file = docx();
    let result = patch(&file, &[Change::Delete { at: anchor("Last") }]).expect("patches");
    let cmp = patch::compare(&file, &result).unwrap();
    assert_eq!(cmp.changed, vec!["word/document.xml".to_string()]);
    assert!(cmp.missing.is_empty() && cmp.new.is_empty());
    assert_eq!(patch(&file, &[]).unwrap(), file, "no change is the file as it was");
}

// ---- the plan ----

fn block(key: &str, text: &str) -> Block {
    Block { key: key.to_string(), text_block: true, runs: if text.is_empty() { Vec::new() } else { vec![plain(text)] } }
}

fn blocks(key: &str, texts: &[&str]) -> Vec<Block> {
    texts.iter().map(|t| block(key, t)).collect()
}

/// The changes applied to a document made of one paragraph for each text of `old`.
fn applied(old: &[Block], new: &[Block]) -> Vec<String> {
    let changes = plan(old, new).expect("a plan");
    let body: Vec<String> = old.iter().map(|b| format!("<w:p><w:pPr><w:pStyle w:val=\"{}\"/></w:pPr><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>", b.key, b.text())).collect();
    let xml = document(&body.iter().map(String::as_str).collect::<Vec<_>>());
    let out = made(&xml, &changes);
    texts(&out)
}

fn texts_of(blocks: &[Block]) -> Vec<String> {
    blocks.iter().map(Block::text).collect()
}

#[test]
fn nothing_changed_is_no_change() {
    let old = blocks("P", &["one", "two"]);
    assert_eq!(plan(&old, &old), Some(Vec::new()));
}

#[test]
fn typing_in_a_paragraph_is_a_change_of_its_runs() {
    let (old, new) = (blocks("P", &["one", "two", "three"]), blocks("P", &["one", "twoo", "three"]));
    let changes = plan(&old, &new).unwrap();
    assert_eq!(changes, vec![Change::Runs { at: anchor("two"), old: vec![plain("two")], new: vec![plain("twoo")] }]);
}

#[test]
fn enter_at_the_end_of_a_paragraph_is_a_new_paragraph_after_it() {
    let (old, new) = (blocks("P", &["one", "two"]), blocks("P", &["one", "two", "three"]));
    let changes = plan(&old, &new).unwrap();
    assert_eq!(changes, vec![Change::Insert { place: Place::After(anchor("two")), like: anchor("two"), like_runs: vec![plain("two")], runs: vec![plain("three")] }]);
    assert_eq!(applied(&old, &new), texts_of(&new));
}

#[test]
fn enter_in_the_middle_of_a_paragraph_makes_two() {
    let (old, new) = (blocks("P", &["first", "HelloWorld", "last"]), blocks("P", &["first", "Hello", "World", "last"]));
    assert_eq!(applied(&old, &new), texts_of(&new));
}

#[test]
fn backspace_at_the_start_of_a_paragraph_joins_two() {
    let (old, new) = (blocks("P", &["first", "Hello", "World", "last"]), blocks("P", &["first", "HelloWorld", "last"]));
    assert_eq!(applied(&old, &new), texts_of(&new));
}

#[test]
fn deleted_paragraphs_are_deleted_and_the_ones_around_them_stay() {
    let (old, new) = (blocks("P", &["a", "b", "c", "d", "e"]), blocks("P", &["a", "d", "e"]));
    assert_eq!(applied(&old, &new), texts_of(&new));
    assert_eq!(plan(&old, &new).unwrap().len(), 2);
}

#[test]
fn several_edits_far_apart_are_found_in_a_long_document() {
    let long: Vec<String> = (0..1500).map(|i| format!("paragraph number {i}")).collect();
    let old: Vec<Block> = long.iter().map(|t| block("P", t)).collect();
    let mut texts_new = long.clone();
    texts_new.insert(1400, "new late".into());
    texts_new.remove(700);
    texts_new[20] = "paragraph number twenty".into();
    texts_new.insert(0, "new first".into());
    let new: Vec<Block> = texts_new.iter().map(|t| block("P", t)).collect();
    assert_eq!(applied(&old, &new), texts_new);
}

#[test]
fn too_many_changes_at_once_are_no_plan() {
    let old = blocks("P", &(0..10).map(|i| ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"][i]).collect::<Vec<_>>());
    let many: Vec<String> = (0..1500).map(|i| format!("new {i}")).collect();
    let new: Vec<Block> = many.iter().map(|t| block("P", t)).collect();
    assert_eq!(plan(&old, &new), None);
}

#[test]
fn a_change_of_a_block_that_is_no_paragraph_is_no_plan() {
    let table = |key: &str| Block { key: key.to_string(), text_block: false, runs: Vec::new() };
    let old = vec![block("P", "a"), table("table 2x2"), block("P", "b")];
    let new = vec![block("P", "a"), table("table 2x3"), block("P", "b")];
    assert_eq!(plan(&old, &new), None);
    let same = vec![block("P", "a"), table("table 2x2"), block("P", "b changed")];
    let changes = plan(&old, &same).unwrap();
    assert_eq!(changes.len(), 1, "the table stays as it is and the paragraph after it changes");
}

#[test]
fn a_paragraph_without_text_cannot_be_found_and_is_no_plan() {
    let old = vec![block("P", "a"), block("P", ""), block("P", "b")];
    let new = vec![block("P", "a"), block("P", "b")];
    assert_eq!(plan(&old, &new), None);
    // an empty paragraph that stays is no obstacle
    let edited = vec![block("P", "a"), block("P", ""), block("P", "bb")];
    assert_eq!(plan(&old, &edited).unwrap().len(), 1);
}

#[test]
fn a_new_paragraph_of_a_kind_the_file_has_no_other_paragraph_of_is_no_plan() {
    let old = vec![block("Heading1", "Title")];
    let new = vec![block("P", "Title")];
    assert_eq!(plan(&old, &new), None);
    // with another paragraph of that kind to be made like, the heading becomes a deleted paragraph and a new one
    let old = vec![block("Heading1", "Title"), block("P", "body")];
    let new = vec![block("P", "Title"), block("P", "body")];
    assert_eq!(applied(&old, &new), ["Title", "body"]);
}

#[test]
fn formats_made_in_the_editor_are_a_change_of_the_runs_with_the_old_runs_to_tell_what_looked_how() {
    let old = vec![Block { key: "P".into(), text_block: true, runs: vec![plain("plain text")] }];
    let new = vec![Block { key: "P".into(), text_block: true, runs: vec![plain("plain "), Run { bold: true, ..plain("text") }] }];
    let changes = plan(&old, &new).unwrap();
    assert_eq!(changes, vec![Change::Runs { at: anchor("plain text"), old: vec![plain("plain text")], new: vec![plain("plain "), Run { bold: true, ..plain("text") }] }]);
}

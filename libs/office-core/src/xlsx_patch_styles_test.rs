//! A look patch on a workbook whose style sheet is minimal, or that has none.

use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use super::*;
use crate::package::read_part;

const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

const SHEET: &str = "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><dimension ref=\"A1:B2\"/><sheetData>\
<row r=\"1\"><c r=\"A1\"><v>1</v></c></row><row r=\"2\"><c r=\"A2\" s=\"1\"><v>2</v></c></row></sheetData></worksheet>";

const WORKBOOK: &str = "<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
<sheets><sheet name=\"Data\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>";

const TYPES: &str = "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Override PartName=\"/xl/workbook.xml\" ContentType=\"a\"/></Types>";

const SHEET_RELATIONSHIP: &str = "<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/>";
const STYLES_RELATIONSHIP_ENTRY: &str = "<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>";

fn rels(extra: &str) -> String {
    format!("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{SHEET_RELATIONSHIP}{extra}</Relationships>")
}

/// A workbook of one sheet. `styles` is the style sheet part (`None`: the file has none); `related` says whether the workbook names it.
fn workbook(styles: Option<&str>, related: bool, types: Option<&str>) -> Vec<u8> {
    // a file with no style sheet has no cell format for a cell to point at
    let sheet = if styles.is_some() { SHEET.to_string() } else { SHEET.replace(" s=\"1\"", "") };
    let relations = rels(if related { STYLES_RELATIONSHIP_ENTRY } else { "" });
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut parts: Vec<(&str, &str)> = vec![("xl/workbook.xml", WORKBOOK), ("xl/_rels/workbook.xml.rels", &relations), ("xl/worksheets/sheet1.xml", &sheet)];
    if let Some(types) = types {
        parts.insert(0, ("[Content_Types].xml", types));
    }
    if let Some(styles) = styles {
        parts.push(("xl/styles.xml", styles));
    }
    for (name, text) in parts {
        zip.start_file(name, SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn text_of(file: &[u8], part: &str) -> String {
    String::from_utf8(read_part(file, part, 1 << 24).unwrap_or_else(|| panic!("no part {part}"))).unwrap()
}

fn well_formed(xml: &str) -> roxmltree::Document<'_> {
    roxmltree::Document::parse(xml).unwrap_or_else(|e| panic!("{e}: {xml}"))
}

fn bold(row: u32, col: u32) -> Restyle {
    Restyle { sheet: "Data".into(), row, col, look: Look { bold: Some(true), ..Look::default() } }
}

/// The number of children of the collection `name` of a style sheet, and the value of its `count`.
fn collection(xml: &str, name: &str) -> (usize, Option<usize>) {
    let doc = well_formed(xml);
    let node = doc.descendants().find(|n| n.has_tag_name(name)).unwrap_or_else(|| panic!("no {name} in {xml}"));
    (node.children().filter(roxmltree::Node::is_element).count(), node.attribute("count").and_then(|c| c.parse().ok()))
}

/// The order of the collections the schema asks for.
fn in_schema_order(xml: &str) {
    let doc = well_formed(xml);
    let order = ["numFmts", "fonts", "fills", "borders", "cellStyleXfs", "cellXfs", "cellStyles", "dxfs", "tableStyles"];
    let found: Vec<usize> = doc.root_element().children().filter(roxmltree::Node::is_element).filter_map(|n| order.iter().position(|o| n.has_tag_name(*o))).collect();
    assert!(found.windows(2).all(|w| w[0] < w[1]), "the collections are in the order of the schema: {xml}");
}

fn changed_parts(original: &[u8], result: &[u8]) -> (Vec<String>, Vec<String>) {
    let cmp = patch::compare(original, result).unwrap();
    assert!(cmp.missing.is_empty(), "nothing is left out: {:?}", cmp.missing);
    (cmp.changed, cmp.new)
}

#[test]
fn a_style_sheet_with_only_cell_formats_gets_the_font_and_fills_a_look_needs() {
    let styles = format!("<styleSheet xmlns=\"{NS}\"><cellXfs count=\"2\"><xf numFmtId=\"0\"/><xf numFmtId=\"2\" applyNumberFormat=\"1\"/></cellXfs></styleSheet>");
    let file = workbook(Some(&styles), true, Some(TYPES));
    // A1 has no format (the first), A2 has the second one
    let result = patch_with(&file, &[], &[bold(1, 1), bold(2, 1)]).unwrap();
    let new_styles = text_of(&result, "xl/styles.xml");
    in_schema_order(&new_styles);
    // the default font stands at 0, so the cells that point at font 0 keep the look they had; the bold font is the second
    assert_eq!(collection(&new_styles, "fonts"), (2, Some(2)), "{new_styles}");
    assert_eq!(collection(&new_styles, "fills"), (2, Some(2)), "none and gray125, as Excel writes them: {new_styles}");
    assert_eq!(collection(&new_styles, "cellXfs"), (4, Some(4)), "{new_styles}");
    assert!(new_styles.contains("<xf numFmtId=\"2\" applyNumberFormat=\"1\"/>"), "the old formats stay as they were: {new_styles}");
    let sheet = text_of(&result, "xl/worksheets/sheet1.xml");
    well_formed(&sheet);
    assert!(sheet.contains("<c r=\"A1\" s=\"2\"><v>1</v></c>") && sheet.contains("<c r=\"A2\" s=\"3\"><v>2</v></c>"), "{sheet}");
    let doc = well_formed(&new_styles);
    let formats = doc.descendants().find(|n| n.has_tag_name("cellXfs")).unwrap();
    let bold_second = formats.children().filter(roxmltree::Node::is_element).nth(3).unwrap();
    assert_eq!(bold_second.attribute("fontId"), Some("1"), "the look of A2 points at the new bold font: {new_styles}");
    assert_eq!(bold_second.attribute("numFmtId"), Some("2"), "and keeps its number format: {new_styles}");
    let (changed, new) = changed_parts(&file, &result);
    assert_eq!(changed, vec!["xl/styles.xml".to_string(), "xl/worksheets/sheet1.xml".to_string()]);
    assert!(new.is_empty());
}

#[test]
fn a_style_sheet_that_is_one_empty_tag_is_filled_in() {
    let styles = format!("<styleSheet xmlns=\"{NS}\"/>");
    let file = workbook(Some(&styles), true, Some(TYPES));
    let result = patch_with(&file, &[], &[bold(1, 1)]).unwrap();
    let new_styles = text_of(&result, "xl/styles.xml");
    in_schema_order(&new_styles);
    assert_eq!(collection(&new_styles, "cellXfs"), (2, Some(2)), "{new_styles}");
    assert_eq!(collection(&new_styles, "fonts"), (2, Some(2)), "{new_styles}");
    assert!(text_of(&result, "xl/worksheets/sheet1.xml").contains("<c r=\"A1\" s=\"1\"><v>1</v></c>"));
}

#[test]
fn a_style_sheet_without_cell_formats_gets_the_first_one_and_the_formats_of_the_looks() {
    let styles = format!(
        "<styleSheet xmlns=\"{NS}\"><fonts count=\"1\"><font><sz val=\"10\"/><name val=\"Arial\"/></font></fonts>\
<fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills></styleSheet>"
    );
    let file = workbook(Some(&styles), true, Some(TYPES));
    // A2 has s="1", a format this file does not have: it is refused, not guessed
    assert!(matches!(patch_with(&file, &[], &[bold(2, 1)]), Err(Unpatchable::Malformed(_))));
    let result = patch_with(&file, &[], &[bold(1, 1)]).unwrap();
    let new_styles = text_of(&result, "xl/styles.xml");
    in_schema_order(&new_styles);
    assert!(new_styles.contains("<name val=\"Arial\"/>"), "the font of the file stays the first: {new_styles}");
    assert_eq!(collection(&new_styles, "fonts"), (2, Some(2)), "{new_styles}");
    assert_eq!(collection(&new_styles, "fills"), (2, Some(2)), "the file's own fills are not doubled: {new_styles}");
    assert_eq!(collection(&new_styles, "cellXfs"), (2, Some(2)), "{new_styles}");
}

#[test]
fn a_style_sheet_that_lacks_only_what_a_look_does_not_need_is_not_filled_in() {
    let styles = format!(
        "<styleSheet xmlns=\"{NS}\"><fonts count=\"1\"><font><sz val=\"11\"/></font></fonts><fills count=\"1\"><fill><patternFill patternType=\"none\"/></fill></fills>\
<cellXfs count=\"2\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\"/><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\"/></cellXfs></styleSheet>"
    );
    let file = workbook(Some(&styles), true, Some(TYPES));
    let result = patch_with(&file, &[], &[bold(1, 1)]).unwrap();
    let new_styles = text_of(&result, "xl/styles.xml");
    assert!(!new_styles.contains("<borders") && !new_styles.contains("<cellStyleXfs") && !new_styles.contains("<dxfs"), "what the file leaves out stays out: {new_styles}");
    assert_eq!(collection(&new_styles, "fills"), (1, Some(1)), "{new_styles}");
    assert_eq!(collection(&new_styles, "cellXfs"), (3, Some(3)), "{new_styles}");
}

#[test]
fn a_look_that_changes_nothing_leaves_a_minimal_style_sheet_as_it_is() {
    let styles = format!("<styleSheet xmlns=\"{NS}\"><cellXfs count=\"1\"><xf numFmtId=\"0\"/></cellXfs></styleSheet>");
    let file = workbook(Some(&styles), true, Some(TYPES));
    let edit = Edit { sheet: "Data".into(), row: 1, col: 1, cell: Some(Cell { value: Value::Number(5.0), formula: None, style: None }) };
    let result = patch_with(&file, &[edit], &[Restyle { sheet: "Data".into(), row: 1, col: 1, look: Look::default() }]).unwrap();
    assert_eq!(text_of(&result, "xl/styles.xml"), styles);
}

#[test]
fn a_workbook_without_a_style_sheet_gets_one_with_its_content_type_and_relationship() {
    let file = workbook(None, false, Some(TYPES));
    let result = patch_with(&file, &[], &[bold(1, 1)]).unwrap();
    let new_styles = text_of(&result, "xl/styles.xml");
    in_schema_order(&new_styles);
    assert_eq!(collection(&new_styles, "cellXfs"), (2, Some(2)), "{new_styles}");
    let types = text_of(&result, "[Content_Types].xml");
    well_formed(&types);
    assert!(types.contains("<Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>"), "{types}");
    assert!(types.starts_with(&TYPES[..TYPES.len() - "</Types>".len()]), "the old entries stay in front: {types}");
    let relations = text_of(&result, "xl/_rels/workbook.xml.rels");
    well_formed(&relations);
    assert!(relations.contains("Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\""), "{relations}");
    assert!(relations.contains("Id=\"rId1\""), "{relations}");
    let (changed, new) = changed_parts(&file, &result);
    assert_eq!(changed, vec!["[Content_Types].xml".to_string(), "xl/_rels/workbook.xml.rels".to_string(), "xl/worksheets/sheet1.xml".to_string()]);
    assert_eq!(new, vec!["xl/styles.xml".to_string()]);
    // a second save of the result needs no style sheet again
    let again = patch_with(&result, &[], &[bold(2, 1)]).unwrap();
    assert_eq!(text_of(&again, "[Content_Types].xml").matches("/xl/styles.xml").count(), 1);
    assert_eq!(text_of(&again, "xl/_rels/workbook.xml.rels").matches("/relationships/styles").count(), 1);
}

#[test]
fn a_relationship_to_a_style_sheet_that_is_not_in_the_file_is_kept_and_not_doubled() {
    let file = workbook(None, true, Some(TYPES));
    let result = patch_with(&file, &[], &[bold(1, 1)]).unwrap();
    assert!(read_part(&result, "xl/styles.xml", 1 << 20).is_some());
    let relations = text_of(&result, "xl/_rels/workbook.xml.rels");
    assert_eq!(relations.matches("/relationships/styles").count(), 1, "{relations}");
    assert_eq!(text_of(&result, "[Content_Types].xml").matches("/xl/styles.xml").count(), 1);
}

#[test]
fn a_workbook_without_content_types_that_needs_a_style_sheet_is_refused_with_a_reason() {
    let file = workbook(None, false, None);
    assert!(matches!(patch_with(&file, &[], &[bold(1, 1)]), Err(Unpatchable::Malformed(_))));
    // an edit that changes no look needs no style sheet, so the file is patched as it is
    let edit = Edit { sheet: "Data".into(), row: 1, col: 1, cell: Some(Cell { value: Value::Number(5.0), formula: None, style: None }) };
    let result = patch_with(&file, &[edit], &[]).unwrap();
    assert!(read_part(&result, "xl/styles.xml", 1 << 20).is_none());
}

#[test]
fn a_style_sheet_that_is_no_style_sheet_is_still_refused() {
    let file = workbook(Some("<other/>"), true, Some(TYPES));
    assert!(patch_with(&file, &[], &[bold(1, 1)]).is_err());
}

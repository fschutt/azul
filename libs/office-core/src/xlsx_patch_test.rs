use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use super::*;
use crate::package::read_part;

const SHEET: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><dimension ref=\"A1:C3\"/>\
<sheetData>\
<row r=\"1\" spans=\"1:3\"><c r=\"A1\" s=\"4\" t=\"inlineStr\"><is><t>Region</t></is></c><c r=\"C1\"><v>7</v></c></row>\
<row r=\"3\"><c r=\"A3\" s=\"2\"><v>1.5</v></c><c r=\"B3\"><f>A3*2</f><v>3</v></c></row>\
</sheetData><drawing r:id=\"rId1\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"/></worksheet>";

const WORKBOOK: &str = "<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>\
<sheet name=\"Q3 &amp; plans\" sheetId=\"1\" r:id=\"rId1\"/><sheet name=\"Other\" sheetId=\"2\" r:id=\"rId2\"/></sheets></workbook>";

const RELS: &str = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"x/worksheet\" Target=\"worksheets/sheet1.xml\"/>\
<Relationship Id=\"rId2\" Type=\"x/worksheet\" Target=\"/xl/worksheets/sheet2.xml\"/>\
<Relationship Id=\"rId3\" Type=\"x/calcChain\" Target=\"calcChain.xml\"/></Relationships>";

const TYPES: &str = "<Types><Override PartName=\"/xl/workbook.xml\" ContentType=\"a\"/><Override PartName=\"/xl/calcChain.xml\" ContentType=\"b\"/></Types>";

fn workbook_with(sheet1: &str, sheet2: &str) -> Vec<u8> {
    let chart: Vec<u8> = (0..4000u32).map(|i| b'a' + (i % 19) as u8).collect();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes, method) in [
        ("[Content_Types].xml", TYPES.as_bytes(), CompressionMethod::Deflated),
        ("xl/workbook.xml", WORKBOOK.as_bytes(), CompressionMethod::Deflated),
        ("xl/_rels/workbook.xml.rels", RELS.as_bytes(), CompressionMethod::Deflated),
        ("xl/worksheets/sheet1.xml", sheet1.as_bytes(), CompressionMethod::Deflated),
        ("xl/worksheets/sheet2.xml", sheet2.as_bytes(), CompressionMethod::Deflated),
        ("xl/calcChain.xml", b"<calcChain/>", CompressionMethod::Deflated),
        ("xl/charts/chart1.xml", &chart, CompressionMethod::Deflated),
        ("xl/media/image1.png", &chart[..900], CompressionMethod::Stored),
    ] {
        zip.start_file(name, SimpleFileOptions::default().compression_method(method)).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn workbook() -> Vec<u8> {
    workbook_with(SHEET, "<worksheet><sheetData/></worksheet>")
}

fn number(row: u32, col: u32, n: f64) -> Edit {
    Edit { sheet: "Q3 & plans".into(), row, col, cell: Some(Cell { value: Value::Number(n), formula: None, style: None }) }
}

fn text_of(file: &[u8], part: &str) -> String {
    String::from_utf8(read_part(file, part, 1 << 24).unwrap()).unwrap()
}

/// What changed between the original and the result: only the parts named.
fn changed(original: &[u8], result: &[u8]) -> (Vec<String>, Vec<String>, Vec<String>) {
    let cmp = patch::compare(original, result).unwrap();
    (cmp.changed, cmp.missing, cmp.new)
}

fn well_formed(xml: &str) {
    roxmltree::Document::parse(xml).unwrap_or_else(|e| panic!("{e}: {xml}"));
}

#[test]
fn an_edited_cell_keeps_its_style_and_nothing_else_of_the_workbook_changes() {
    let file = workbook();
    let result = patch(&file, &[number(3, 1, 9.25)]).unwrap();
    let sheet = text_of(&result, "xl/worksheets/sheet1.xml");
    well_formed(&sheet);
    assert!(sheet.contains("<c r=\"A3\" s=\"2\"><v>9.25</v></c>"), "{sheet}");
    assert!(sheet.contains("<c r=\"B3\"><f>A3*2</f><v>3</v></c>"), "the other cells are as they were");
    assert!(sheet.contains("<drawing r:id=\"rId1\""), "what follows the cells is as it was");
    let (changed, missing, new) = changed(&file, &result);
    assert_eq!(changed, vec!["xl/worksheets/sheet1.xml".to_string()]);
    assert!(missing.is_empty() && new.is_empty());
}

#[test]
fn a_new_cell_goes_in_column_order_and_a_new_row_in_row_order() {
    let file = workbook();
    let edits = [number(1, 2, 2.0), number(1, 5, 5.0), number(2, 1, 21.0), number(9, 3, 93.0)];
    let result = patch(&file, &edits).unwrap();
    let sheet = text_of(&result, "xl/worksheets/sheet1.xml");
    well_formed(&sheet);
    let at = |needle: &str| sheet.find(needle).unwrap_or_else(|| panic!("{needle} is missing in {sheet}"));
    assert!(at("r=\"A1\"") < at("r=\"B1\"") && at("r=\"B1\"") < at("r=\"C1\"") && at("r=\"C1\"") < at("r=\"E1\""), "{sheet}");
    assert!(at("<row r=\"2\">") > at("r=\"E1\"") && at("<row r=\"2\">") < at("<row r=\"3\">"), "{sheet}");
    assert!(at("<row r=\"9\">") > at("r=\"B3\""), "{sheet}");
    assert!(!sheet.contains("spans="), "the hint of the changed row is left out");
    assert!(sheet.contains("<dimension ref=\"A1:E9\"/>"), "the dimension holds the new cells: {sheet}");
}

#[test]
fn a_sheet_with_no_rows_gets_its_first_row() {
    let file = workbook();
    let edit = Edit { sheet: "Other".into(), row: 2, col: 2, cell: Some(Cell { value: Value::Text("hi & <bye>".into()), formula: None, style: Some(3) }) };
    let result = patch(&file, &[edit]).unwrap();
    let sheet = text_of(&result, "xl/worksheets/sheet2.xml");
    well_formed(&sheet);
    assert!(sheet.contains("<sheetData><row r=\"2\"><c r=\"B2\" s=\"3\" t=\"inlineStr\"><is><t>hi &amp; &lt;bye&gt;</t></is></c></row></sheetData>"), "{sheet}");
}

#[test]
fn text_bool_error_and_formula_cells_are_written_as_excel_writes_them() {
    let file = workbook();
    let cell = |value, formula: Option<&str>| Some(Cell { value, formula: formula.map(str::to_string), style: None });
    let edits = [
        Edit { sheet: "Q3 & plans".into(), row: 4, col: 1, cell: cell(Value::Text("  padded ".into()), None) },
        Edit { sheet: "Q3 & plans".into(), row: 4, col: 2, cell: cell(Value::Bool(true), None) },
        Edit { sheet: "Q3 & plans".into(), row: 4, col: 3, cell: cell(Value::Error("#DIV/0!".into()), Some("=1/0")) },
        Edit { sheet: "Q3 & plans".into(), row: 4, col: 4, cell: cell(Value::Text("ab".into()), Some("\"a\"&\"b\"")) },
        Edit { sheet: "Q3 & plans".into(), row: 4, col: 5, cell: cell(Value::Number(3.0), Some("SUM(A3:A3)+2")) },
    ];
    let result = patch(&file, &edits).unwrap();
    let sheet = text_of(&result, "xl/worksheets/sheet1.xml");
    well_formed(&sheet);
    for expected in [
        "<c r=\"A4\" t=\"inlineStr\"><is><t xml:space=\"preserve\">  padded </t></is></c>",
        "<c r=\"B4\" t=\"b\"><v>1</v></c>",
        "<c r=\"C4\" t=\"e\"><f>1/0</f><v>#DIV/0!</v></c>",
        "<c r=\"D4\" t=\"str\"><f>\"a\"&amp;\"b\"</f><v>ab</v></c>",
        "<c r=\"E4\"><f>SUM(A3:A3)+2</f><v>3</v></c>",
    ] {
        assert!(sheet.contains(expected), "{expected} is missing in {sheet}");
    }
}

#[test]
fn a_cleared_cell_leaves_the_row_and_a_changed_formula_drops_the_calculation_chain() {
    let file = workbook();
    let clear = Edit { sheet: "Q3 & plans".into(), row: 3, col: 2, cell: None };
    let result = patch(&file, &[clear]).unwrap();
    let sheet = text_of(&result, "xl/worksheets/sheet1.xml");
    well_formed(&sheet);
    assert!(!sheet.contains("r=\"B3\"") && sheet.contains("r=\"A3\""), "{sheet}");
    let (changed, missing, _) = changed(&file, &result);
    assert_eq!(missing, vec!["xl/calcChain.xml".to_string()], "the formula cell was removed");
    assert!(changed.contains(&"[Content_Types].xml".to_string()) && changed.contains(&"xl/_rels/workbook.xml.rels".to_string()));
    assert!(!text_of(&result, "[Content_Types].xml").contains("calcChain"));
    assert!(!text_of(&result, "xl/_rels/workbook.xml.rels").contains("calcChain"));
    assert!(text_of(&result, "xl/_rels/workbook.xml.rels").contains("rId2"), "the other relationships stay");
    // a plain value keeps the chain
    let plain = patch(&file, &[number(3, 1, 4.0)]).unwrap();
    assert!(changed_parts_have_calc_chain(&plain));
}

fn changed_parts_have_calc_chain(file: &[u8]) -> bool {
    read_part(file, "xl/calcChain.xml", 1 << 20).is_some()
}

#[test]
fn a_shared_or_array_formula_cannot_be_patched_and_says_so() {
    let sheet = "<worksheet><sheetData><row r=\"1\"><c r=\"A1\"><f t=\"shared\" ref=\"A1:A3\" si=\"0\">B1*2</f><v>2</v></c><c r=\"B1\"><v>1</v></c></row>\
<row r=\"2\"><c r=\"A2\"><f t=\"shared\" si=\"0\"/><v>4</v></c><c r=\"C2\"><f t=\"array\" ref=\"C2:D2\">A2:B2</f><v>1</v></c></row></sheetData></worksheet>";
    let file = workbook_with(sheet, "<worksheet><sheetData/></worksheet>");
    assert_eq!(patch(&file, &[number(1, 1, 1.0)]), Err(Unpatchable::SharedFormula { sheet: "Q3 & plans".into(), cell: "A1".into() }));
    assert_eq!(patch(&file, &[number(2, 3, 1.0)]), Err(Unpatchable::ArrayFormula { sheet: "Q3 & plans".into(), cell: "C2".into() }));
    // a cell that depends on the shared formula, and a cell beside them, are fine
    let result = patch(&file, &[number(2, 1, 8.0), number(1, 2, 3.0)]).unwrap();
    well_formed(&text_of(&result, "xl/worksheets/sheet1.xml"));
}

#[test]
fn what_cannot_be_written_is_refused_with_a_reason() {
    let file = workbook();
    assert_eq!(patch(&file, &[number(1, 1, f64::NAN)]), Err(Unpatchable::BadValue("NaN".into())));
    let bad = Edit { sheet: "Q3 & plans".into(), row: 1, col: 1, cell: Some(Cell { value: Value::Error("#NOPE".into()), formula: None, style: None }) };
    assert_eq!(patch(&file, &[bad]), Err(Unpatchable::BadValue("#NOPE".into())));
    let nowhere = Edit { sheet: "Missing".into(), row: 1, col: 1, cell: None };
    assert_eq!(patch(&file, &[nowhere]), Err(Unpatchable::NoSheet("Missing".into())));
    assert_eq!(patch(b"not a zip", &[number(1, 1, 1.0)]), Err(Unpatchable::NoWorkbook));
    let broken = workbook_with("<worksheet><sheetData><row r=\"1\"><c r=\"A1\"", "<worksheet><sheetData/></worksheet>");
    assert!(matches!(patch(&broken, &[number(1, 1, 1.0)]), Err(Unpatchable::Malformed(_))));
}

#[test]
fn a_row_written_as_one_empty_tag_and_prefixed_names_are_patched() {
    let sheet = "<x:worksheet xmlns:x=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><x:sheetData><x:row r=\"2\" ht=\"20\"/><x:row r=\"3\"><x:c r=\"A3\"><x:v>1</x:v></x:c></x:row></x:sheetData></x:worksheet>";
    let file = workbook_with(sheet, "<worksheet><sheetData/></worksheet>");
    let result = patch(&file, &[number(2, 2, 22.0), number(2, 1, 21.0), number(3, 1, 31.0)]).unwrap();
    let text = text_of(&result, "xl/worksheets/sheet1.xml");
    well_formed(&text);
    assert!(text.contains("<x:row r=\"2\" ht=\"20\"><x:c r=\"A2\"><x:v>21</x:v></x:c><x:c r=\"B2\"><x:v>22</x:v></x:c></x:row>"), "{text}");
    assert!(text.contains("<x:c r=\"A3\"><x:v>31</x:v></x:c>"), "{text}");
}

#[test]
fn references_and_attributes_are_read_as_excel_writes_them() {
    assert_eq!(parse_ref("B3"), Some((3, 2)));
    assert_eq!(parse_ref("AA10"), Some((10, 27)));
    assert_eq!(parse_ref("XFD1048576"), Some((1_048_576, 16_384)));
    assert_eq!(parse_ref("3B"), None);
    assert_eq!(parse_ref("B"), None);
    assert_eq!(reference(1_048_576, 16_384), "XFD1048576");
    let attrs = attributes(" name='a &amp; b' r:id=\"rId9\"  x = \"1\"");
    assert_eq!(attrs, vec![("name".to_string(), "a & b".to_string()), ("r:id".to_string(), "rId9".to_string()), ("x".to_string(), "1".to_string())]);
}

#[test]
fn a_comment_or_cdata_that_looks_like_a_tag_is_no_tag() {
    let sheet = "<worksheet><!-- <row r=\"1\"> --><sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t><![CDATA[<c r=\"B1\">]]></t></is></c></row></sheetData></worksheet>";
    let file = workbook_with(sheet, "<worksheet><sheetData/></worksheet>");
    let result = patch(&file, &[number(1, 2, 2.0)]).unwrap();
    let text = text_of(&result, "xl/worksheets/sheet1.xml");
    well_formed(&text);
    assert!(text.ends_with("<c r=\"B1\"><v>2</v></c></row></sheetData></worksheet>"), "{text}");
}

#[test]
fn flipped_and_cut_sheets_never_panic() {
    for cut in 0..SHEET.len() {
        let file = workbook_with(&SHEET[..cut], "<worksheet><sheetData/></worksheet>");
        let answer = patch(&file, &[number(2, 2, 1.0), number(3, 3, 1.0)]);
        if let Ok(bytes) = answer {
            assert!(read_part(&bytes, "xl/worksheets/sheet1.xml", 1 << 20).is_some());
        }
    }
    let bytes = SHEET.as_bytes();
    for at in (0..bytes.len()).step_by(3) {
        let mut flipped = bytes.to_vec();
        flipped[at] ^= 0x20;
        let Ok(text) = String::from_utf8(flipped) else { continue };
        let file = workbook_with(&text, "<worksheet><sheetData/></worksheet>");
        let _ = patch(&file, &[number(1, 1, 1.0), number(3, 2, 1.0), number(5, 5, 1.0)]);
    }
}

#[test]
fn a_dimension_written_as_an_open_and_a_close_tag_stays_well_formed() {
    let sheet = "<worksheet><dimension ref='A1:B2'></dimension><sheetData><row r=\"1\"><c r=\"A1\"><v>1</v></c></row></sheetData></worksheet>";
    let file = workbook_with(sheet, "<worksheet><sheetData/></worksheet>");
    let result = patch(&file, &[number(5, 4, 1.0)]).unwrap();
    let text = text_of(&result, "xl/worksheets/sheet1.xml");
    well_formed(&text);
    assert!(text.contains("<dimension ref=\"A1:D5\"></dimension>"), "{text}");
}

#[test]
fn several_new_rows_go_into_an_empty_sheet_in_row_order() {
    let file = workbook();
    let edits: Vec<Edit> = [(5, 2, 1.0), (2, 1, 2.0), (9, 1, 3.0)]
        .into_iter()
        .map(|(row, col, n)| Edit { sheet: "Other".into(), row, col, cell: Some(Cell { value: Value::Number(n), formula: None, style: None }) })
        .collect();
    let result = patch(&file, &edits).unwrap();
    let sheet = text_of(&result, "xl/worksheets/sheet2.xml");
    well_formed(&sheet);
    let at = |needle: &str| sheet.find(needle).unwrap_or_else(|| panic!("{needle} in {sheet}"));
    assert!(at("<row r=\"2\">") < at("<row r=\"5\">") && at("<row r=\"5\">") < at("<row r=\"9\">"), "{sheet}");
}

#[test]
fn a_text_with_a_control_character_is_written_without_it() {
    let file = workbook();
    let edit = Edit { sheet: "Q3 & plans".into(), row: 3, col: 1, cell: Some(Cell { value: Value::Text("a\u{1}b".into()), formula: None, style: None }) };
    let sheet = text_of(&patch(&file, &[edit]).unwrap(), "xl/worksheets/sheet1.xml");
    well_formed(&sheet);
    assert!(sheet.contains("<t>ab</t>"), "{sheet}");
}

const STYLES: &str = "<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
<fonts count=\"1\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts>\
<fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills>\
<borders count=\"1\"><border/></borders>\
<cellXfs count=\"3\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/><xf numFmtId=\"2\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellXfs>\
</styleSheet>";

fn workbook_with_styles() -> Vec<u8> {
    let plain = workbook();
    let info = patch::listing(&plain).unwrap();
    let mut extra = Patch::default();
    extra.set("xl/styles.xml", STYLES.as_bytes().to_vec(), &info);
    patch::apply(&plain, &extra).unwrap()
}

fn bold_at(row: u32, col: u32) -> Restyle {
    Restyle { sheet: "Q3 & plans".into(), row, col, look: Look { bold: Some(true), ..Look::default() } }
}

#[test]
fn a_cell_that_looks_another_way_gets_a_new_format_and_keeps_what_it_holds() {
    let file = workbook_with_styles();
    // A3 has the format 2 (two decimals) and holds 1.5; B1 holds nothing
    let result = patch_with(&file, &[], &[bold_at(3, 1), bold_at(1, 2)]).unwrap();
    let sheet = text_of(&result, "xl/worksheets/sheet1.xml");
    well_formed(&sheet);
    // the rows are done in order: B1 (row 1) gets the format 3, A3 (row 3) gets the format 4
    assert!(sheet.contains("<c r=\"B1\" s=\"3\"/>"), "{sheet}");
    assert!(sheet.contains("<c r=\"A3\" s=\"4\"><v>1.5</v></c>"), "the new format 4, the same value: {sheet}");
    assert!(sheet.find("r=\"A1\"").unwrap() < sheet.find("r=\"B1\"").unwrap() && sheet.find("r=\"B1\"").unwrap() < sheet.find("r=\"C1\"").unwrap(), "in column order: {sheet}");
    let styles = text_of(&result, "xl/styles.xml");
    well_formed(&styles);
    assert!(styles.contains("<cellXfs count=\"5\">") && styles.contains("<fonts count=\"2\">"), "{styles}");
    let (changed, missing, new) = changed(&file, &result);
    assert_eq!(changed, vec!["xl/styles.xml".to_string(), "xl/worksheets/sheet1.xml".to_string()]);
    assert!(missing.is_empty() && new.is_empty());
}

#[test]
fn a_cell_with_new_content_and_a_new_look_gets_both() {
    let file = workbook_with_styles();
    let result = patch_with(&file, &[number(3, 1, 9.5)], &[bold_at(3, 1)]).unwrap();
    let sheet = text_of(&result, "xl/worksheets/sheet1.xml");
    well_formed(&sheet);
    assert!(sheet.contains("<c r=\"A3\" s=\"3\"><v>9.5</v></c>"), "{sheet}");
}

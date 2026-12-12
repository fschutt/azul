use super::*;

const SHEET: &str = "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
<sheetData>\
<row r=\"1\" spans=\"1:3\"><c r=\"A1\"><v>1</v></c></row>\
<row r=\"2\" ht=\"20\" customHeight=\"1\" hidden=\"1\"><c r=\"A2\"><v>2</v></c></row>\
<row r=\"3\" hidden=\"true\"/>\
<row r=\"5\"><c r=\"A5\"><v>5</v></c></row>\
</sheetData></worksheet>";

fn layout() -> Layout {
    Layout { sheet: "Sheet1".to_string(), ..Layout::default() }
}

fn hide(rows: &[(u32, bool)]) -> Layout {
    Layout { hidden_rows: rows.iter().map(|&(row, hidden)| RowHidden { row, hidden }).collect(), ..layout() }
}

fn apply_ok(xml: &str, layout: &Layout) -> String {
    let out = apply(xml, layout).expect("applies");
    roxmltree::Document::parse(&out).unwrap_or_else(|e| panic!("{e}: {out}"));
    out
}

#[test]
fn a_row_that_is_hidden_now_gets_the_attribute_and_keeps_its_other_settings() {
    let out = apply_ok(SHEET, &hide(&[(1, true)]));
    assert!(out.contains("<row r=\"1\" spans=\"1:3\" hidden=\"1\"><c r=\"A1\">"), "{out}");
    assert!(out.contains("<row r=\"2\" ht=\"20\" customHeight=\"1\" hidden=\"1\">"), "the other rows are as they were: {out}");
}

#[test]
fn a_row_that_is_shown_again_loses_the_attribute_and_keeps_its_height() {
    let out = apply_ok(SHEET, &hide(&[(2, false), (3, false)]));
    assert!(out.contains("<row r=\"2\" ht=\"20\" customHeight=\"1\"><c r=\"A2\">"), "{out}");
    assert!(out.contains("<row r=\"3\"/>"), "the long form of true goes as well: {out}");
}

#[test]
fn a_state_the_file_already_has_changes_nothing() {
    assert_eq!(apply_ok(SHEET, &hide(&[(1, false), (2, true), (3, true), (4, false)])), SHEET);
}

#[test]
fn a_row_the_file_does_not_hold_is_added_in_its_place_when_it_is_hidden_and_left_out_when_it_is_shown() {
    let out = apply_ok(SHEET, &hide(&[(4, true), (6, true), (7, false)]));
    assert!(out.contains("<row r=\"3\" hidden=\"true\"/><row r=\"4\" hidden=\"1\"/><row r=\"5\">"), "row 4 goes between 3 and 5: {out}");
    assert!(out.contains("</row><row r=\"6\" hidden=\"1\"/></sheetData>"), "row 6 goes last: {out}");
    assert!(!out.contains("r=\"7\""), "a shown row needs no element: {out}");
}

#[test]
fn a_height_and_a_hidden_state_of_one_row_are_written_together() {
    let layout = Layout { rows: vec![RowSize { row: 1, height: 30.0 }, RowSize { row: 4, height: 12.0 }], ..hide(&[(1, true), (4, true)]) };
    let out = apply_ok(SHEET, &layout);
    assert!(out.contains("<row r=\"1\" spans=\"1:3\" ht=\"30\" customHeight=\"1\" hidden=\"1\">"), "{out}");
    assert!(out.contains("<row r=\"4\" ht=\"12\" customHeight=\"1\" hidden=\"1\"/>"), "{out}");
}

#[test]
fn a_sheet_without_rows_gets_the_hidden_ones() {
    let bare = "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData/></worksheet>";
    let out = apply_ok(bare, &hide(&[(2, true), (3, true), (4, false)]));
    assert_eq!(out, "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData><row r=\"2\" hidden=\"1\"/><row r=\"3\" hidden=\"1\"/></sheetData></worksheet>");
}

#[test]
fn a_hidden_state_without_any_row_to_write_leaves_the_part_byte_for_byte() {
    let bare = "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData/></worksheet>";
    assert_eq!(apply_ok(bare, &hide(&[(2, false)])), bare);
}

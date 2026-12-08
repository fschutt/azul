//! Rows shown or hidden by hand on a sheet that has a filter.

use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use super::*;
use crate::{
    package::read_part,
    xlsx_layout::{ColumnSize, RowHidden},
};

const WORKBOOK: &str = "<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
<sheets><sheet name=\"Data\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>";

const RELS: &str = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>";

const SHEET_RELS: &str = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/table\" Target=\"../tables/table1.xml\"/></Relationships>";

fn sheet(filter: &str) -> String {
    format!(
        "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheetData>\
<row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>kind</t></is></c></row>\
<row r=\"2\"><c r=\"A2\" t=\"inlineStr\"><is><t>a</t></is></c></row>\
<row r=\"3\"><c r=\"A3\" t=\"inlineStr\"><is><t>b</t></is></c></row></sheetData>{filter}</worksheet>"
    )
}

/// A workbook of one sheet; `table` is the part of a table the sheet has, if any.
fn workbook(sheet: &str, table: Option<&str>) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut parts: Vec<(&str, &str)> = vec![("[Content_Types].xml", "<Types/>"), ("xl/workbook.xml", WORKBOOK), ("xl/_rels/workbook.xml.rels", RELS), ("xl/worksheets/sheet1.xml", sheet)];
    if let Some(table) = table {
        parts.push(("xl/worksheets/_rels/sheet1.xml.rels", SHEET_RELS));
        parts.push(("xl/tables/table1.xml", table));
    }
    for (name, text) in parts {
        zip.start_file(name, SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn hide_row_3() -> Layout {
    Layout { sheet: "Data".to_string(), hidden_rows: vec![RowHidden { row: 3, hidden: true }], ..Layout::default() }
}

fn sheet_of(file: &[u8]) -> String {
    String::from_utf8(read_part(file, "xl/worksheets/sheet1.xml", 1 << 20).unwrap()).unwrap()
}

const CONDITIONS: &str = "<autoFilter ref=\"A1:A3\"><filterColumn colId=\"0\"><filters><filter val=\"a\"/></filters></filterColumn></autoFilter>";

#[test]
fn a_filter_with_buttons_only_leaves_its_element_and_the_row_is_hidden() {
    let file = workbook(&sheet("<autoFilter ref=\"A1:A3\"/>"), None);
    let out = patch_all(&file, &[], &[], &[hide_row_3()]).expect("patches");
    let text = sheet_of(&out);
    assert!(text.contains("<row r=\"3\" hidden=\"1\">") && text.contains("<autoFilter ref=\"A1:A3\"/>"), "{text}");
}

#[test]
fn a_sheet_with_the_conditions_of_a_filter_does_not_take_rows_shown_or_hidden_by_hand() {
    let file = workbook(&sheet(CONDITIONS), None);
    assert!(matches!(patch_all(&file, &[], &[], &[hide_row_3()]), Err(Unpatchable::FilterConditions(name)) if name == "Data"));
    let shown = Layout { hidden_rows: vec![RowHidden { row: 3, hidden: false }], ..hide_row_3() };
    assert!(matches!(patch_all(&file, &[], &[], &[shown]), Err(Unpatchable::FilterConditions(_))), "showing a row is no different");
}

#[test]
fn the_conditions_of_a_filter_do_not_stand_in_the_way_of_a_width() {
    let file = workbook(&sheet(CONDITIONS), None);
    let wide = Layout { sheet: "Data".to_string(), columns: vec![ColumnSize { col: 1, width: 20.0 }], ..Layout::default() };
    let out = patch_all(&file, &[], &[], &[wide]).expect("patches");
    assert!(sheet_of(&out).contains(CONDITIONS));
}

#[test]
fn the_conditions_of_a_filter_in_a_table_of_the_sheet_count_as_well() {
    let table = "<table xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" id=\"1\" name=\"T\" ref=\"A1:A3\"><autoFilter ref=\"A1:A3\"><filterColumn colId=\"0\"><filters><filter val=\"a\"/></filters></filterColumn></autoFilter></table>";
    let file = workbook(&sheet("<tableParts count=\"1\"><tablePart r:id=\"rId1\"/></tableParts>"), Some(table));
    assert!(matches!(patch_all(&file, &[], &[], &[hide_row_3()]), Err(Unpatchable::FilterConditions(_))));
}

#[test]
fn a_table_whose_filter_has_no_conditions_takes_a_hidden_row() {
    let table = "<table xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" id=\"1\" name=\"T\" ref=\"A1:A3\"><autoFilter ref=\"A1:A3\"/></table>";
    let file = workbook(&sheet("<tableParts count=\"1\"><tablePart r:id=\"rId1\"/></tableParts>"), Some(table));
    let out = patch_all(&file, &[], &[], &[hide_row_3()]).expect("patches");
    assert!(sheet_of(&out).contains("<row r=\"3\" hidden=\"1\">"));
    let cmp = patch::compare(&file, &out).unwrap();
    assert_eq!(cmp.changed, vec!["xl/worksheets/sheet1.xml".to_string()], "the table part stays as it was");
}

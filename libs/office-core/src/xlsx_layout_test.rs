use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use super::*;
use crate::{package::read_part, patch, xlsx_patch::patch_all};

const SHEET: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
<dimension ref=\"A1:C3\"/>\
<sheetViews><sheetView tabSelected=\"1\" workbookViewId=\"0\"><selection activeCell=\"B2\" sqref=\"B2\"/></sheetView></sheetViews>\
<sheetFormatPr defaultRowHeight=\"15\"/>\
<cols><col min=\"1\" max=\"3\" width=\"10\" style=\"2\" customWidth=\"1\"/><col min=\"5\" max=\"5\" width=\"20\" hidden=\"1\"/></cols>\
<sheetData>\
<row r=\"1\" spans=\"1:3\"><c r=\"A1\"><v>1</v></c></row>\
<row r=\"3\" ht=\"20\" customHeight=\"1\"><c r=\"A3\"><v>3</v></c></row>\
<row r=\"4\"/>\
</sheetData>\
<mergeCells count=\"1\"><mergeCell ref=\"A1:B1\"/></mergeCells>\
<pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/>\
<drawing r:id=\"rId1\"/></worksheet>";

fn well_formed(xml: &str) {
    roxmltree::Document::parse(xml).unwrap_or_else(|e| panic!("{e}: {xml}"));
}

fn layout() -> Layout {
    Layout { sheet: "Sheet1".to_string(), ..Layout::default() }
}

fn apply_ok(xml: &str, layout: &Layout) -> String {
    let out = apply(xml, layout).expect("applies");
    well_formed(&out);
    out
}

#[test]
fn a_layout_that_says_nothing_leaves_the_sheet_as_it_was() {
    assert_eq!(apply_ok(SHEET, &layout()), SHEET);
}

#[test]
fn a_width_splits_the_range_it_lies_in_and_keeps_the_other_settings_of_its_neighbours() {
    let out = apply_ok(SHEET, &Layout { columns: vec![ColumnSize { col: 2, width: 14.5 }], ..layout() });
    assert!(out.contains("<cols><col min=\"1\" max=\"1\" width=\"10\" style=\"2\" customWidth=\"1\"/><col min=\"2\" max=\"2\" style=\"2\" width=\"14.5\" customWidth=\"1\"/><col min=\"3\" max=\"3\" width=\"10\" style=\"2\" customWidth=\"1\"/>"), "{out}");
    assert!(out.contains("<col min=\"5\" max=\"5\" width=\"20\" hidden=\"1\"/></cols>"), "a hidden column stays hidden: {out}");
    assert!(out.contains("<sheetData>") && out.contains("<drawing r:id=\"rId1\"/>"), "the rest is as it was");
}

#[test]
fn neighbours_with_one_width_are_one_entry() {
    let sizes = (1..=3).map(|col| ColumnSize { col, width: 12.0 }).collect();
    let out = apply_ok(SHEET, &Layout { columns: sizes, ..layout() });
    assert!(out.contains("<cols><col min=\"1\" max=\"3\" style=\"2\" width=\"12\" customWidth=\"1\"/><col min=\"5\""), "{out}");
}

#[test]
fn a_column_nobody_described_gets_an_entry_in_its_place() {
    let out = apply_ok(SHEET, &Layout { columns: vec![ColumnSize { col: 4, width: 8.25 }], ..layout() });
    assert!(out.contains("<col min=\"1\" max=\"3\" width=\"10\" style=\"2\" customWidth=\"1\"/><col min=\"4\" max=\"4\" width=\"8.25\" customWidth=\"1\"/><col min=\"5\""), "{out}");
}

#[test]
fn a_sheet_without_columns_gets_them_before_its_data_and_after_its_views() {
    let bare = "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetViews><sheetView workbookViewId=\"0\"/></sheetViews><sheetData/></worksheet>";
    let out = apply_ok(bare, &Layout { columns: vec![ColumnSize { col: 1, width: 30.0 }], ..layout() });
    assert_eq!(
        out,
        "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetViews><sheetView workbookViewId=\"0\"/></sheetViews><cols><col min=\"1\" max=\"1\" width=\"30\" customWidth=\"1\"/></cols><sheetData/></worksheet>"
    );
}

#[test]
fn a_height_is_set_on_the_row_that_has_one_and_a_row_that_is_missing_is_added_in_its_place() {
    let rows = vec![RowSize { row: 1, height: 33.5 }, RowSize { row: 2, height: 18.0 }, RowSize { row: 3, height: 25.0 }, RowSize { row: 4, height: 9.0 }, RowSize { row: 9, height: 12.75 }];
    let out = apply_ok(SHEET, &Layout { rows, ..layout() });
    assert!(out.contains("<row r=\"1\" spans=\"1:3\" ht=\"33.5\" customHeight=\"1\">"), "{out}");
    assert!(out.contains("</row><row r=\"2\" ht=\"18\" customHeight=\"1\"/><row r=\"3\" ht=\"25\" customHeight=\"1\">"), "row 2 goes between 1 and 3: {out}");
    assert!(out.contains("<row r=\"4\" ht=\"9\" customHeight=\"1\"/>"), "a self-closing row keeps its form: {out}");
    assert!(out.contains("<row r=\"9\" ht=\"12.75\" customHeight=\"1\"/></sheetData>"), "{out}");
    assert!(out.contains("<c r=\"A3\"><v>3</v></c>"), "the cells are as they were");
}

#[test]
fn a_height_on_a_sheet_without_rows_makes_it_a_sheet_with_one() {
    let bare = "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData/></worksheet>";
    let out = apply_ok(bare, &Layout { rows: vec![RowSize { row: 2, height: 40.0 }], ..layout() });
    assert_eq!(out, "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData><row r=\"2\" ht=\"40\" customHeight=\"1\"/></sheetData></worksheet>");
}

#[test]
fn the_merged_areas_are_the_list_the_layout_has() {
    let merges = vec![Merge { row: 2, col: 1, last_row: 3, last_col: 2 }, Merge { row: 1, col: 3, last_row: 1, last_col: 5 }];
    let out = apply_ok(SHEET, &Layout { merges: Some(merges), ..layout() });
    assert!(out.contains("<mergeCells count=\"2\"><mergeCell ref=\"A2:B3\"/><mergeCell ref=\"C1:E1\"/></mergeCells><pageMargins"), "{out}");
    assert!(!out.contains("A1:B1"));
    // none left: the element goes
    let out = apply_ok(SHEET, &Layout { merges: Some(Vec::new()), ..layout() });
    assert!(!out.contains("mergeCell") && out.contains("</sheetData><pageMargins"), "{out}");
}

#[test]
fn a_sheet_without_merges_gets_them_where_the_standard_puts_them() {
    let sheet = "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData/><autoFilter ref=\"A1:B2\"/><conditionalFormatting sqref=\"A1\"/><pageMargins left=\"1\"/></worksheet>";
    let merges = Some(vec![Merge { row: 1, col: 1, last_row: 2, last_col: 2 }]);
    let out = apply_ok(sheet, &Layout { merges: merges.clone(), ..layout() });
    assert!(out.contains("<autoFilter ref=\"A1:B2\"/><mergeCells count=\"1\"><mergeCell ref=\"A1:B2\"/></mergeCells><conditionalFormatting"), "{out}");
    let ending = "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData/></worksheet>";
    let out = apply_ok(ending, &Layout { merges, ..layout() });
    assert!(out.ends_with("<sheetData/><mergeCells count=\"1\"><mergeCell ref=\"A1:B2\"/></mergeCells></worksheet>"), "{out}");
}

#[test]
fn frozen_rows_and_columns_are_a_pane_with_the_selections_excel_writes() {
    let out = apply_ok(SHEET, &Layout { frozen: Some((2, 1)), ..layout() });
    assert!(
        out.contains("<sheetView tabSelected=\"1\" workbookViewId=\"0\"><pane xSplit=\"1\" ySplit=\"2\" topLeftCell=\"B3\" activePane=\"bottomRight\" state=\"frozen\"/><selection pane=\"topRight\"/><selection pane=\"bottomLeft\"/><selection pane=\"bottomRight\" activeCell=\"B3\" sqref=\"B3\"/></sheetView>"),
        "{out}"
    );
    assert!(!out.contains("activeCell=\"B2\""), "the old selection goes with the old panes");
    let rows_only = apply_ok(SHEET, &Layout { frozen: Some((1, 0)), ..layout() });
    assert!(rows_only.contains("<pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/><selection pane=\"bottomLeft\" activeCell=\"A2\" sqref=\"A2\"/>"), "{rows_only}");
    let columns_only = apply_ok(SHEET, &Layout { frozen: Some((0, 2)), ..layout() });
    assert!(columns_only.contains("<pane xSplit=\"2\" topLeftCell=\"C1\" activePane=\"topRight\" state=\"frozen\"/><selection pane=\"topRight\" activeCell=\"C1\" sqref=\"C1\"/>"), "{columns_only}");
}

#[test]
fn nothing_frozen_takes_the_panes_away() {
    let frozen = apply_ok(SHEET, &Layout { frozen: Some((1, 1)), ..layout() });
    let out = apply_ok(&frozen, &Layout { frozen: Some((0, 0)), ..layout() });
    assert!(!out.contains("<pane") && !out.contains("<selection"), "{out}");
    assert!(out.contains("<sheetView tabSelected=\"1\" workbookViewId=\"0\"></sheetView>"), "{out}");
}

#[test]
fn a_sheet_view_that_is_one_tag_becomes_an_element_with_the_panes() {
    let sheet = "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetViews><sheetView workbookViewId=\"0\" topLeftCell=\"A9\"/></sheetViews><sheetData/></worksheet>";
    let out = apply_ok(sheet, &Layout { frozen: Some((1, 0)), ..layout() });
    assert!(out.contains("<sheetView workbookViewId=\"0\"><pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/><selection pane=\"bottomLeft\" activeCell=\"A2\" sqref=\"A2\"/></sheetView>"), "{out}");
}

#[test]
fn a_sheet_without_views_gets_them_before_everything_else_of_the_sheet() {
    let sheet = "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><dimension ref=\"A1\"/><sheetFormatPr defaultRowHeight=\"15\"/><sheetData/></worksheet>";
    let out = apply_ok(sheet, &Layout { frozen: Some((0, 1)), grid_lines: Some(false), ..layout() });
    assert!(out.contains("<dimension ref=\"A1\"/><sheetViews><sheetView showGridLines=\"0\" workbookViewId=\"0\"><pane xSplit=\"1\""), "{out}");
    assert!(out.contains("</sheetViews><sheetFormatPr"), "{out}");
}

#[test]
fn grid_lines_are_an_attribute_of_the_view_and_the_default_is_no_attribute() {
    let hidden = apply_ok(SHEET, &Layout { grid_lines: Some(false), ..layout() });
    assert!(hidden.contains("<sheetView tabSelected=\"1\" workbookViewId=\"0\" showGridLines=\"0\"><selection activeCell=\"B2\" sqref=\"B2\"/></sheetView>"), "the selection stays: {hidden}");
    let shown = apply_ok(&hidden, &Layout { grid_lines: Some(true), ..layout() });
    assert_eq!(shown, SHEET);
}

#[test]
fn a_sheet_whose_elements_have_a_prefix_gets_its_new_elements_with_it() {
    let sheet = "<x:worksheet xmlns:x=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><x:sheetData><x:row r=\"1\"><x:c r=\"A1\"><x:v>1</x:v></x:c></x:row></x:sheetData></x:worksheet>";
    let out = apply_ok(sheet, &Layout { columns: vec![ColumnSize { col: 2, width: 9.0 }], rows: vec![RowSize { row: 1, height: 30.0 }], merges: Some(vec![Merge { row: 1, col: 1, last_row: 1, last_col: 2 }]), frozen: Some((1, 0)), ..layout() });
    assert!(out.contains("<x:cols><x:col min=\"2\" max=\"2\" width=\"9\" customWidth=\"1\"/></x:cols><x:sheetData>"), "{out}");
    assert!(out.contains("<x:row r=\"1\" ht=\"30\" customHeight=\"1\">"), "{out}");
    assert!(out.contains("</x:sheetData><x:mergeCells count=\"1\"><x:mergeCell ref=\"A1:B1\"/></x:mergeCells></x:worksheet>"), "{out}");
    assert!(out.contains("<x:sheetViews><x:sheetView workbookViewId=\"0\"><x:pane ySplit=\"1\""), "{out}");
}

#[test]
fn a_part_that_is_no_sheet_is_refused() {
    assert!(matches!(apply("<worksheet><cols/></worksheet>", &Layout { columns: vec![ColumnSize { col: 1, width: 1.0 }], ..layout() }), Err(Unpatchable::Malformed(_))));
    assert!(matches!(apply("<worksheet><sheetData", &layout()), Err(Unpatchable::Malformed(_))));
}

/// A workbook of one sheet with a chart part next to it.
fn workbook(sheet: &str) -> Vec<u8> {
    let workbook = "<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>";
    let rels = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"x/worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>";
    let chart: Vec<u8> = (0..3000u32).map(|i| b'a' + (i % 17) as u8).collect();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in [
        ("[Content_Types].xml", "<Types/>".as_bytes()),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", rels.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
        ("xl/charts/chart1.xml", &chart),
    ] {
        zip.start_file(name, SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn a_layout_is_patched_into_the_workbook_and_every_other_part_stays_byte_for_byte() {
    let file = workbook(SHEET);
    let both = Layout {
        columns: vec![ColumnSize { col: 2, width: 15.0 }],
        rows: vec![RowSize { row: 1, height: 28.0 }],
        merges: Some(vec![Merge { row: 1, col: 1, last_row: 2, last_col: 1 }]),
        frozen: Some((1, 0)),
        grid_lines: Some(false),
        ..layout()
    };
    let result = patch_all(&file, &[], &[], &[both]).expect("patches");
    let cmp = patch::compare(&file, &result).unwrap();
    assert_eq!(cmp.changed, vec!["xl/worksheets/sheet1.xml".to_string()]);
    assert!(cmp.missing.is_empty() && cmp.new.is_empty());
    let sheet = String::from_utf8(read_part(&result, "xl/worksheets/sheet1.xml", 1 << 20).unwrap()).unwrap();
    well_formed(&sheet);
    assert!(sheet.contains("width=\"15\"") && sheet.contains("ht=\"28\"") && sheet.contains("A1:A2") && sheet.contains("state=\"frozen\"") && sheet.contains("showGridLines=\"0\""), "{sheet}");
}

#[test]
fn cells_and_a_layout_of_the_same_sheet_are_patched_together() {
    use crate::xlsx_patch::{Cell, Edit, Value};
    let file = workbook(SHEET);
    let edit = Edit { sheet: "Sheet1".into(), row: 3, col: 1, cell: Some(Cell { value: Value::Number(9.0), formula: None, style: None }) };
    let layout = Layout { rows: vec![RowSize { row: 3, height: 40.0 }], ..layout() };
    let result = patch_all(&file, &[edit], &[], &[layout]).expect("patches");
    let sheet = String::from_utf8(read_part(&result, "xl/worksheets/sheet1.xml", 1 << 20).unwrap()).unwrap();
    well_formed(&sheet);
    assert!(sheet.contains("<row r=\"3\" ht=\"40\" customHeight=\"1\"><c r=\"A3\"><v>9</v></c></row>"), "{sheet}");
}

#[test]
fn a_layout_of_a_sheet_the_workbook_does_not_have_is_refused() {
    let file = workbook(SHEET);
    let other = Layout { sheet: "Nowhere".into(), frozen: Some((1, 1)), ..Layout::default() };
    assert!(matches!(patch_all(&file, &[], &[], &[other]), Err(Unpatchable::NoSheet(name)) if name == "Nowhere"));
}

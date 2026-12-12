//! What stands in the way of inserting or deleting rows by writing cells.

use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use super::*;

const RELS: &str = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/>\
<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet2.xml\"/></Relationships>";

const TYPES: &str = "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Override PartName=\"/xl/workbook.xml\" ContentType=\"a\"/></Types>";

const PLAIN: &str = "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><dimension ref=\"A1:B2\"/><sheetViews><sheetView workbookViewId=\"0\"/></sheetViews>\
<sheetFormatPr defaultRowHeight=\"15\"/><cols><col min=\"1\" max=\"1\" width=\"20\" customWidth=\"1\"/></cols>\
<sheetData><row r=\"1\" spans=\"1:2\" x14ac:dyDescent=\"0.25\"><c r=\"A1\"><v>1</v></c></row><row r=\"2\"><c r=\"A2\"><f>Other!A1</f><v>1</v></c></row></sheetData>\
<mergeCells count=\"1\"><mergeCell ref=\"A1:B1\"/></mergeCells><pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/></worksheet>";

fn workbook_xml(names: &str) -> String {
    format!(
        "<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
<sheets><sheet name=\"Data\" sheetId=\"1\" r:id=\"rId1\"/><sheet name=\"Other\" sheetId=\"2\" r:id=\"rId2\"/></sheets>{names}</workbook>"
    )
}

fn file(sheet1: &str, sheet2: &str, names: &str, more: &[(&str, &str)]) -> Vec<u8> {
    let workbook = workbook_xml(names);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut parts: Vec<(&str, &str)> = vec![("[Content_Types].xml", TYPES), ("xl/workbook.xml", &workbook), ("xl/_rels/workbook.xml.rels", RELS), ("xl/worksheets/sheet1.xml", sheet1), ("xl/worksheets/sheet2.xml", sheet2)];
    parts.extend_from_slice(more);
    for (name, text) in parts {
        zip.start_file(name, SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn plan() -> Structure {
    Structure { original: vec!["Data".into(), "Other".into()], sheets: vec![SheetPlan { name: "Data".into(), from: Some(0) }, SheetPlan { name: "Other".into(), from: Some(1) }], set: Vec::new(), drop: Vec::new() }
}

fn sheet_with(extra: &str) -> String {
    PLAIN.replace("<pageMargins", &format!("{extra}<pageMargins"))
}

const OTHER: &str = "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData><row r=\"1\"><c r=\"A1\"><f>Data!A1+1</f><v>2</v></c></row></sheetData></worksheet>";

#[test]
fn a_sheet_of_cells_columns_and_merges_can_have_rows_inserted() {
    assert!(check_row_shift(&file(PLAIN, OTHER, "", &[]), &plan(), &["Data"]).is_ok());
    assert!(check_row_shift(&file(PLAIN, OTHER, "", &[]), &plan(), &[]).is_ok());
}

#[test]
fn a_formula_of_another_sheet_that_names_the_sheet_does_not_count_because_the_cells_are_written() {
    // sheet 2 has `Data!A1+1` in a cell; the engine has written the rows that moved, and its formulas with them
    assert!(check_row_shift(&file(PLAIN, OTHER, "", &[]), &plan(), &["Data"]).is_ok());
}

#[test]
fn a_row_with_a_height_a_style_a_level_or_a_hidden_state_stops_it() {
    for attribute in ["ht=\"30\" customHeight=\"1\"", "hidden=\"1\"", "outlineLevel=\"1\"", "s=\"3\" customFormat=\"1\""] {
        let sheet = PLAIN.replace("<row r=\"2\">", &format!("<row r=\"2\" {attribute}>"));
        let error = check_row_shift(&file(&sheet, OTHER, "", &[]), &plan(), &["Data"]).unwrap_err();
        assert!(error.to_string().contains("row"), "{error}");
    }
}

#[test]
fn what_holds_rows_of_its_own_stops_it() {
    for extra in [
        "<conditionalFormatting sqref=\"A1:A9\"><cfRule type=\"cellIs\" operator=\"equal\"><formula>1</formula></cfRule></conditionalFormatting>",
        "<dataValidations count=\"1\"><dataValidation sqref=\"A1\"/></dataValidations>",
        "<hyperlinks><hyperlink ref=\"A1\" location=\"B2\"/></hyperlinks>",
        "<drawing r:id=\"rId1\"/>",
        "<legacyDrawing r:id=\"rId2\"/>",
        "<tableParts count=\"1\"><tablePart r:id=\"rId3\"/></tableParts>",
        "<rowBreaks count=\"1\"><brk id=\"10\"/></rowBreaks>",
        "<extLst><ext uri=\"x\"/></extLst>",
    ] {
        let sheet = sheet_with(extra);
        assert!(check_row_shift(&file(&sheet, OTHER, "", &[]), &plan(), &["Data"]).is_err(), "{extra}");
        // another sheet of the file may have it: its rows do not move
        assert!(check_row_shift(&file(&sheet, OTHER, "", &[]), &plan(), &["Other"]).is_ok(), "{extra}");
    }
    let filter = PLAIN.replace("<mergeCells", "<autoFilter ref=\"A1:B2\"/><mergeCells");
    assert!(check_row_shift(&file(&filter, OTHER, "", &[]), &plan(), &["Data"]).is_err());
}

#[test]
fn a_chart_or_a_part_of_another_sheet_that_names_the_sheet_stops_it() {
    let chart = "<c:chartSpace><c:f>Data!$A$1:$A$5</c:f></c:chartSpace>";
    assert!(check_row_shift(&file(PLAIN, OTHER, "", &[("xl/charts/chart1.xml", chart)]), &plan(), &["Data"]).is_err());
    let other_chart = "<c:chartSpace><c:f>Other!$A$1:$A$5</c:f></c:chartSpace>";
    assert!(check_row_shift(&file(PLAIN, OTHER, "", &[("xl/charts/chart1.xml", other_chart)]), &plan(), &["Data"]).is_ok());
    let rule = "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData/><conditionalFormatting sqref=\"A1\"><cfRule type=\"expression\"><formula>Data!$A$1&gt;1</formula></cfRule></conditionalFormatting></worksheet>";
    assert!(check_row_shift(&file(PLAIN, rule, "", &[]), &plan(), &["Data"]).is_err());
}

#[test]
fn a_name_over_the_rows_stops_it_unless_it_is_given_its_new_formula_or_is_gone() {
    let names = "<definedNames><definedName name=\"_xlnm.Print_Area\" localSheetId=\"0\">Data!$A$1:$B$5</definedName><definedName name=\"Elsewhere\">Other!$A$1</definedName></definedNames>";
    let book = file(PLAIN, OTHER, names, &[]);
    assert!(check_row_shift(&book, &plan(), &["Data"]).is_err(), "the print area would stay where it was");
    let mut given = plan();
    given.set.push(NameSet { name: "_xlnm.print_area".into(), scope: Some(0), formula: "Data!$A$1:$B$6".into() });
    assert!(check_row_shift(&book, &given, &["Data"]).is_ok());
    let mut gone = plan();
    gone.drop.push(NameDrop { name: "_xlnm.Print_Area".into(), scope: Some(0) });
    assert!(check_row_shift(&book, &gone, &["Data"]).is_ok());
    assert!(check_row_shift(&book, &plan(), &["Other"]).is_err(), "a name of the other sheet");
    let only_other = "<definedNames><definedName name=\"Elsewhere\">Other!$A$1</definedName></definedNames>";
    assert!(check_row_shift(&file(PLAIN, OTHER, only_other, &[]), &plan(), &["Data"]).is_ok());
}

#[test]
fn a_sheet_the_file_does_not_have_is_refused() {
    assert!(check_row_shift(&file(PLAIN, OTHER, "", &[]), &plan(), &["Nowhere"]).is_err());
    assert!(check_row_shift(b"no zip", &plan(), &["Data"]).is_err());
}

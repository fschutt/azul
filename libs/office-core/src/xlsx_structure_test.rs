use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use super::*;
use crate::{
    package::read_part,
    xlsx_patch::{self, Cell, Edit, Value},
};

const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn workbook_xml(names: &str, view: &str) -> String {
    format!(
        "<workbook xmlns=\"{MAIN}\" xmlns:r=\"{REL_NS}\"><bookViews>{view}</bookViews><sheets>\
<sheet name=\"Data\" sheetId=\"1\" r:id=\"rId1\"/><sheet name=\"Other\" sheetId=\"2\" r:id=\"rId2\"/><sheet name=\"Third\" sheetId=\"5\" r:id=\"rId3\"/></sheets>{names}<calcPr calcId=\"1\"/></workbook>"
    )
}

const NAMES: &str = "<definedNames><definedName name=\"Rate\">Data!$B$1</definedName><definedName name=\"Local\" localSheetId=\"2\">Third!$A$1</definedName>\
<definedName name=\"Both\" localSheetId=\"1\">Other!$A$1:$A$3</definedName></definedNames>";

const VIEW: &str = "<workbookView activeTab=\"2\" firstSheet=\"1\"/>";

const RELS: &str = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/>\
<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet2.xml\"/>\
<Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet3.xml\"/>\
<Relationship Id=\"rId4\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>\
<Relationship Id=\"rId5\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/calcChain\" Target=\"calcChain.xml\"/></Relationships>";

const TYPES: &str = "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Override PartName=\"/xl/workbook.xml\" ContentType=\"a\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"w\"/>\
<Override PartName=\"/xl/worksheets/sheet2.xml\" ContentType=\"w\"/><Override PartName=\"/xl/worksheets/sheet3.xml\" ContentType=\"w\"/>\
<Override PartName=\"/xl/calcChain.xml\" ContentType=\"c\"/></Types>";

/// Sheet 1 has a formula in its cells that names `Other`: the engine rewrites it when the sheet is renamed, so it does not count.
const SHEET1: &str = "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><dimension ref=\"A1\"/><sheetData>\
<row r=\"1\"><c r=\"A1\"><f>Other!A1+'Other'!A2</f><v>3</v></c></row></sheetData></worksheet>";

const SHEET: &str = "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData/></worksheet>";

fn fixture(names: &str, view: &str, sheet1: &str, more: &[(&str, &str)]) -> Vec<u8> {
    let workbook = workbook_xml(names, view);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut parts: Vec<(&str, &str)> = vec![
        ("[Content_Types].xml", TYPES),
        ("xl/workbook.xml", &workbook),
        ("xl/_rels/workbook.xml.rels", RELS),
        ("xl/worksheets/sheet1.xml", sheet1),
        ("xl/worksheets/sheet2.xml", SHEET),
        ("xl/worksheets/sheet3.xml", SHEET),
        ("xl/styles.xml", "<styleSheet/>"),
        ("xl/calcChain.xml", "<calcChain/>"),
    ];
    parts.extend_from_slice(more);
    for (name, text) in parts {
        zip.start_file(name, SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn file() -> Vec<u8> {
    fixture(NAMES, VIEW, SHEET1, &[])
}

fn text_of(file: &[u8], part: &str) -> String {
    String::from_utf8(read_part(file, part, 1 << 24).unwrap_or_else(|| panic!("no part {part}"))).unwrap()
}

fn has(file: &[u8], part: &str) -> bool {
    read_part(file, part, 1 << 24).is_some()
}

fn well_formed(xml: &str) {
    roxmltree::Document::parse(xml).unwrap_or_else(|e| panic!("{e}: {xml}"));
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(ToString::to_string).collect()
}

fn kept(name: &str, from: usize) -> SheetPlan {
    SheetPlan { name: name.to_string(), from: Some(from) }
}

fn fresh(name: &str) -> SheetPlan {
    SheetPlan { name: name.to_string(), from: None }
}

fn plan(sheets: Vec<SheetPlan>) -> Structure {
    Structure { original: names(&["Data", "Other", "Third"]), sheets, set: Vec::new(), drop: Vec::new() }
}

fn same_sheets() -> Vec<SheetPlan> {
    vec![kept("Data", 0), kept("Other", 1), kept("Third", 2)]
}

fn changed(original: &[u8], result: &[u8]) -> (Vec<String>, Vec<String>, Vec<String>) {
    let cmp = patch::compare(original, result).unwrap();
    (cmp.changed, cmp.missing, cmp.new)
}

fn sheet_elements(workbook: &str) -> Vec<String> {
    let doc = roxmltree::Document::parse(workbook).unwrap();
    doc.descendants().filter(|n| n.has_tag_name("sheet")).map(|n| n.attribute("name").unwrap().to_string()).collect()
}

fn defined(workbook: &str) -> Vec<(String, Option<String>, String)> {
    let doc = roxmltree::Document::parse(workbook).unwrap();
    doc.descendants()
        .filter(|n| n.has_tag_name("definedName"))
        .map(|n| (n.attribute("name").unwrap().to_string(), n.attribute("localSheetId").map(ToString::to_string), n.text().unwrap_or_default().to_string()))
        .collect()
}

#[test]
fn a_plan_that_changes_nothing_gives_the_file_back_as_it_is() {
    let file = file();
    assert_eq!(apply(&file, &plan(same_sheets())).unwrap(), file);
}

#[test]
fn a_new_sheet_is_a_part_with_its_content_type_and_relationship_and_nothing_else_changes() {
    let file = file();
    let mut sheets = same_sheets();
    sheets.push(fresh("Sheet4"));
    let result = apply(&file, &plan(sheets)).unwrap();
    let workbook = text_of(&result, "xl/workbook.xml");
    well_formed(&workbook);
    assert_eq!(sheet_elements(&workbook), ["Data", "Other", "Third", "Sheet4"]);
    // the ids that are free: sheetId after the highest (5), the relationship id after the used ones, the part after the sheets there are
    assert!(workbook.contains("<sheet name=\"Sheet4\" sheetId=\"6\" r:id=\"rId6\"/>"), "{workbook}");
    assert!(text_of(&result, "xl/_rels/workbook.xml.rels").contains("<Relationship Id=\"rId6\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet4.xml\"/>"));
    let types = text_of(&result, "[Content_Types].xml");
    well_formed(&types);
    assert!(types.contains("<Override PartName=\"/xl/worksheets/sheet4.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"), "{types}");
    well_formed(&text_of(&result, "xl/worksheets/sheet4.xml"));
    let (changed, missing, new) = changed(&file, &result);
    assert_eq!(changed, ["[Content_Types].xml", "xl/_rels/workbook.xml.rels", "xl/workbook.xml"]);
    assert!(missing.is_empty());
    assert_eq!(new, ["xl/worksheets/sheet4.xml"]);
    // the names of the workbook and the active tab stay as they were
    assert!(workbook.contains("activeTab=\"2\"") && workbook.contains("localSheetId=\"2\""), "{workbook}");
}

#[test]
fn a_new_sheet_takes_the_cells_a_patch_writes_into_it() {
    let file = file();
    let mut sheets = same_sheets();
    sheets.push(fresh("Sheet4"));
    let result = apply(&file, &plan(sheets)).unwrap();
    let edit = Edit { sheet: "Sheet4".into(), row: 2, col: 3, cell: Some(Cell { value: Value::Number(7.0), formula: None, style: None }) };
    let patched = xlsx_patch::patch(&result, &[edit]).unwrap();
    let sheet = text_of(&patched, "xl/worksheets/sheet4.xml");
    well_formed(&sheet);
    assert!(sheet.contains("<c r=\"C2\"><v>7</v></c>") && sheet.contains("<dimension ref=\"A1:C2\"/>"), "{sheet}");
}

#[test]
fn a_renamed_sheet_changes_its_element_and_the_names_that_were_given_a_new_formula() {
    let file = file();
    let mut p = plan(vec![kept("Data", 0), kept("Q&A \"2\"", 1), kept("Third", 2)]);
    // the name `Both` points at the sheet: it stays pointing at the old name unless the caller gives it the formula the engine has now
    assert!(apply(&file, &p).is_err(), "a name that is not rewritten still names the old sheet");
    p.set.push(NameSet { name: "both".into(), scope: Some(1), formula: "'Q&A \"2\"'!$A$1:$A$3".into() });
    let result = apply(&file, &p).unwrap();
    let workbook = text_of(&result, "xl/workbook.xml");
    well_formed(&workbook);
    assert_eq!(sheet_elements(&workbook), ["Data", "Q&A \"2\"", "Third"]);
    let list = defined(&workbook);
    assert_eq!(list.len(), 3, "{workbook}");
    assert!(list.contains(&("Both".to_string(), Some("1".to_string()), "'Q&A \"2\"'!$A$1:$A$3".to_string())), "{list:?}");
    // the formula of a cell that names the old sheet is not looked at: the cells are written from the engine
    assert_eq!(changed(&file, &result).0, ["xl/workbook.xml"]);
}

#[test]
fn a_rename_is_refused_when_another_part_still_names_the_sheet() {
    let rename = || plan(vec![kept("Data", 0), kept("Renamed", 1), kept("Third", 2)]);
    let with_rule = "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData/><conditionalFormatting sqref=\"A1\"><cfRule type=\"expression\"><formula>OTHER!$A$1&gt;1</formula></cfRule></conditionalFormatting></worksheet>";
    let mut p = rename();
    p.set.push(NameSet { name: "Both".into(), scope: Some(1), formula: "Renamed!$A$1:$A$3".into() });
    assert!(apply(&fixture(NAMES, VIEW, with_rule, &[]), &p).is_err(), "a conditional format names the sheet, in any case");
    let chart = "<c:chartSpace><c:f>'Other'!$A$1:$A$3</c:f></c:chartSpace>";
    assert!(apply(&fixture(NAMES, VIEW, SHEET1, &[("xl/charts/chart1.xml", chart)]), &p).is_err(), "a chart names the sheet");
    // a name that only ends like the sheet is another sheet's name
    let other = "<c:chartSpace><c:f>AnotherOther!$A$1</c:f></c:chartSpace>";
    assert!(apply(&fixture(NAMES, VIEW, SHEET1, &[("xl/charts/chart1.xml", other)]), &p).is_ok());
}

#[test]
fn a_deleted_sheet_goes_with_its_part_relationship_content_type_names_and_calculation_chain() {
    let file = file();
    let p = plan(vec![kept("Data", 0), kept("Third", 2)]);
    let result = apply(&file, &p).unwrap();
    let workbook = text_of(&result, "xl/workbook.xml");
    well_formed(&workbook);
    assert_eq!(sheet_elements(&workbook), ["Data", "Third"]);
    // `Both` belonged to the deleted sheet, `Local` to the sheet that is now the second
    let list = defined(&workbook);
    assert_eq!(list, [("Rate".to_string(), None, "Data!$B$1".to_string()), ("Local".to_string(), Some("1".to_string()), "Third!$A$1".to_string())]);
    // the active tab was the third sheet, the first shown was the deleted one
    assert!(workbook.contains("activeTab=\"1\"") && workbook.contains("firstSheet=\"0\""), "{workbook}");
    assert!(!has(&result, "xl/worksheets/sheet2.xml") && !has(&result, "xl/calcChain.xml"));
    let rels = text_of(&result, "xl/_rels/workbook.xml.rels");
    well_formed(&rels);
    assert!(!rels.contains("rId2") && !rels.contains("calcChain"), "{rels}");
    let types = text_of(&result, "[Content_Types].xml");
    well_formed(&types);
    assert!(!types.contains("sheet2.xml") && !types.contains("calcChain") && types.contains("sheet1.xml") && types.contains("sheet3.xml"), "{types}");
}

#[test]
fn the_last_sheet_cannot_go_and_a_sheet_with_parts_of_its_own_is_refused() {
    let file = file();
    assert!(apply(&file, &plan(Vec::new())).is_err());
    let own = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"x/drawing\" Target=\"../drawings/drawing1.xml\"/></Relationships>";
    let with_drawing = fixture(NAMES, VIEW, SHEET1, &[("xl/worksheets/_rels/sheet2.xml.rels", own), ("xl/drawings/drawing1.xml", "<d/>")]);
    assert!(apply(&with_drawing, &plan(vec![kept("Data", 0), kept("Third", 2)])).is_err(), "a drawing would stay behind with nothing that points at it");
    // a link out of the file is no part: it goes with the sheet
    let links = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"x/hyperlink\" Target=\"https://example.org\" TargetMode=\"External\"/></Relationships>";
    let with_link = fixture(NAMES, VIEW, SHEET1, &[("xl/worksheets/_rels/sheet2.xml.rels", links)]);
    let result = apply(&with_link, &plan(vec![kept("Data", 0), kept("Third", 2)])).unwrap();
    assert!(!has(&result, "xl/worksheets/_rels/sheet2.xml.rels") && !has(&result, "xl/worksheets/sheet2.xml"));
}

#[test]
fn a_moved_sheet_renumbers_the_local_names_and_the_active_tab() {
    let file = file();
    let p = plan(vec![kept("Third", 2), kept("Data", 0), kept("Other", 1)]);
    let result = apply(&file, &p).unwrap();
    let workbook = text_of(&result, "xl/workbook.xml");
    well_formed(&workbook);
    assert_eq!(sheet_elements(&workbook), ["Third", "Data", "Other"]);
    let list = defined(&workbook);
    assert!(list.contains(&("Local".to_string(), Some("0".to_string()), "Third!$A$1".to_string())), "{list:?}");
    assert!(list.contains(&("Both".to_string(), Some("2".to_string()), "Other!$A$1:$A$3".to_string())), "{list:?}");
    assert!(workbook.contains("activeTab=\"0\"") && workbook.contains("firstSheet=\"2\""), "{workbook}");
    assert_eq!(changed(&file, &result).0, ["xl/workbook.xml"], "no part of any sheet is touched");
}

#[test]
fn names_are_changed_added_and_dropped() {
    let file = file();
    let mut p = plan(same_sheets());
    p.set.push(NameSet { name: "RATE".into(), scope: None, formula: "Data!$B$2*2".into() });
    p.set.push(NameSet { name: "Total & more".into(), scope: Some(0), formula: "SUM(Data!A1:A3)".into() });
    p.drop.push(NameDrop { name: "Both".into(), scope: Some(1) });
    let result = apply(&file, &p).unwrap();
    let workbook = text_of(&result, "xl/workbook.xml");
    well_formed(&workbook);
    let list = defined(&workbook);
    assert_eq!(
        list,
        [
            ("Rate".to_string(), None, "Data!$B$2*2".to_string()),
            ("Local".to_string(), Some("2".to_string()), "Third!$A$1".to_string()),
            ("Total & more".to_string(), Some("0".to_string()), "SUM(Data!A1:A3)".to_string()),
        ]
    );
}

#[test]
fn a_workbook_without_names_gets_the_element_before_the_calculation_settings_and_loses_it_with_its_last_name() {
    let plain = fixture("", VIEW, SHEET1, &[]);
    let mut p = plan(same_sheets());
    p.set.push(NameSet { name: "Rate".into(), scope: None, formula: "Data!$B$1".into() });
    let result = apply(&plain, &p).unwrap();
    let workbook = text_of(&result, "xl/workbook.xml");
    well_formed(&workbook);
    assert!(workbook.find("</sheets><definedNames>").is_some() && workbook.find("</definedNames><calcPr").is_some(), "{workbook}");
    // all the names go: the element goes, as the standard wants a name in it
    let mut p = plan(same_sheets());
    for (name, scope) in [("Rate", None), ("Local", Some(2)), ("Both", Some(1))] {
        p.drop.push(NameDrop { name: name.into(), scope });
    }
    let result = apply(&file(), &p).unwrap();
    let workbook = text_of(&result, "xl/workbook.xml");
    well_formed(&workbook);
    assert!(!workbook.contains("definedNames"), "{workbook}");
}

#[test]
fn a_file_that_is_not_the_one_the_plan_was_made_from_is_refused() {
    let file = file();
    let mut p = plan(same_sheets());
    p.original = names(&["Data", "Other"]);
    assert!(apply(&file, &p).is_err());
    let mut twice = plan(vec![kept("Data", 0), kept("Data", 0), kept("Third", 2)]);
    twice.sheets[1].name = "Copy".into();
    assert!(apply(&file, &twice).is_err(), "a sheet of the file cannot be two sheets");
    assert!(apply(&file, &plan(vec![kept("Data", 0), kept("Other", 7)])).is_err());
    assert!(apply(b"no zip", &plan(vec![fresh("Sheet4")])).is_err());
}

#[test]
fn a_workbook_with_a_chart_sheet_is_refused() {
    let workbook = workbook_xml(NAMES, VIEW);
    let rels = RELS.replace("worksheet\" Target=\"worksheets/sheet3.xml\"", "chartsheet\" Target=\"chartsheets/sheet1.xml\"");
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in [("[Content_Types].xml", TYPES), ("xl/workbook.xml", workbook.as_str()), ("xl/_rels/workbook.xml.rels", rels.as_str()), ("xl/worksheets/sheet1.xml", SHEET1)] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    let file = zip.finish().unwrap().into_inner();
    let mut sheets = same_sheets();
    sheets.push(fresh("Sheet4"));
    assert!(apply(&file, &plan(sheets)).is_err());
}

#[test]
fn a_renamed_sheet_is_found_by_the_patch_of_its_cells() {
    let file = file();
    let mut p = plan(vec![kept("Main", 0), kept("Other", 1), kept("Third", 2)]);
    p.set.push(NameSet { name: "Rate".into(), scope: None, formula: "Main!$B$1".into() });
    let result = apply(&file, &p).unwrap();
    let edit = Edit { sheet: "Main".into(), row: 1, col: 2, cell: Some(Cell { value: Value::Number(1.0), formula: None, style: None }) };
    let patched = xlsx_patch::patch(&result, &[edit]).unwrap();
    assert!(text_of(&patched, "xl/worksheets/sheet1.xml").contains("<c r=\"B1\"><v>1</v></c>"));
}

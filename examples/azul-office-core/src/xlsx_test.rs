use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, ZipWriter};

use super::*;
use crate::package::{open, read_part, STANDARD};

fn zip_of(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in parts {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

const HEAD: &str = "<?xml version=\"1.0\"?><styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">";
const FONTS: &str = "<fonts count=\"1\"><font><sz val=\"10\"/></font></fonts>";
const FILLS: &str = "<fills count=\"1\"><fill><patternFill patternType=\"none\"/></fill></fills>";
const BORDERS: &str = "<borders count=\"1\"><border/></borders>";
const CELL_XFS: &str = "<cellXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellXfs>";

fn text(file: &[u8], name: &str) -> String {
    String::from_utf8(read_part(file, name, 1 << 20).unwrap()).unwrap()
}

#[test]
fn a_style_sheet_that_leaves_collections_out_gets_them_in_the_schema_order() {
    // a writer that leaves cellStyleXfs, cellStyles and dxfs out, and puts the colors after the xfs
    let styles = format!("{HEAD}{FONTS}{FILLS}{BORDERS}{CELL_XFS}<colors><indexedColors/></colors></styleSheet>");
    let file = zip_of(&[("xl/workbook.xml", "<workbook/>"), ("xl/styles.xml", &styles), ("xl/worksheets/sheet1.xml", "<worksheet/>")]);
    let fixed = repair(&file).expect("a repair");
    let xml = text(&fixed, "xl/styles.xml");
    roxmltree::Document::parse(&xml).unwrap();
    let at = |name: &str| xml.find(&format!("<{name}")).unwrap_or_else(|| panic!("{name} is missing in {xml}"));
    let order = ["fonts", "fills", "borders", "cellStyleXfs", "cellXfs", "cellStyles", "dxfs", "tableStyles", "colors"];
    let positions: Vec<usize> = order.iter().map(|n| at(n)).collect();
    let mut sorted = positions.clone();
    sorted.sort_unstable();
    assert_eq!(positions, sorted, "in the order of the schema: {xml}");
    // what the file had is the file's own, and the other parts are as they were
    assert!(xml.contains(FONTS) && xml.contains(CELL_XFS));
    assert_eq!(text(&fixed, "xl/workbook.xml"), "<workbook/>");
    assert_eq!(text(&fixed, "xl/worksheets/sheet1.xml"), "<worksheet/>");
    assert!(open(&fixed, &STANDARD).is_ok());
}

#[test]
fn a_style_sheet_that_is_whole_is_left_alone() {
    let mut styles = String::from(HEAD);
    for (name, _) in COLLECTIONS.iter() {
        styles.push_str(&format!("<{name} count=\"0\"/>"));
    }
    styles.push_str("</styleSheet>");
    assert!(repair(&zip_of(&[("xl/styles.xml", &styles)])).is_none());
}

#[test]
fn files_the_repair_does_not_understand_come_back_as_none() {
    assert!(repair(b"not a zip").is_none());
    assert!(repair(&zip_of(&[("xl/workbook.xml", "<workbook/>")])).is_none(), "no style sheet: the importer says so itself");
    assert!(repair(&zip_of(&[("xl/styles.xml", "<styleSheet>")])).is_none(), "an unfinished root has no place for anything");
    assert!(repair(&zip_of(&[("xl/styles.xml", "just text")])).is_none(), "no style sheet at all");
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("xl/styles.xml", SimpleFileOptions::default()).unwrap();
    zip.write_all(&[0xFF, 0xFE, 0x00]).unwrap();
    assert!(repair(&zip.finish().unwrap().into_inner()).is_none(), "no UTF-8");
}

#[test]
fn an_element_is_found_by_its_whole_name() {
    assert_eq!(find_element("<cellStyleXfs count=\"1\"/>", "cellStyles"), None);
    assert_eq!(find_element("<cellStyles count=\"1\"/>", "cellStyles"), Some(0));
    assert_eq!(find_element("<a><cellXfs>", "cellXfs"), Some(3));
}

#[test]
fn a_sheet_that_names_a_missing_part_is_refused_before_the_importer_panics() {
    let workbook = "<workbook><sheets><sheet name=\"A\" sheetId=\"1\" r:id=\"rId1\"/><sheet name=\"B\" sheetId=\"2\" r:id=\"rId2\"/></sheets></workbook>";
    let rels = |ids: &[&str]| {
        let items: String = ids.iter().map(|id| format!("<Relationship Id=\"{id}\" Target=\"worksheets/{id}.xml\"/>")).collect();
        format!("<Relationships>{items}</Relationships>")
    };
    let whole = zip_of(&[("xl/workbook.xml", workbook), ("xl/_rels/workbook.xml.rels", &rels(&["rId1", "rId2"]))]);
    assert_eq!(check_sheets(&whole), Ok(()));
    let broken = zip_of(&[("xl/workbook.xml", workbook), ("xl/_rels/workbook.xml.rels", &rels(&["rId1"]))]);
    assert_eq!(check_sheets(&broken), Err(Refusal::SheetMissing));
    assert_eq!(check_sheets(&zip_of(&[("xl/workbook.xml", workbook)])), Err(Refusal::SheetMissing), "no relationships at all");
    assert_eq!(check_sheets(b"not a zip"), Ok(()), "the importer says what is wrong with it");
    assert_eq!(attribute("<sheet name=\"A\" r:id=\"rId9\"/>", "r:id"), Some("rId9"));
    assert_eq!(attribute("<sheet name=\"A\"/>", "r:id"), None);
}

#[test]
fn a_style_sheet_that_is_one_empty_tag_gets_all_its_collections() {
    // Apache POI's bug 47889: the whole style sheet is `<styleSheet .../>`
    let styles = "<?xml version=\"1.0\"?>\n<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xml:space=\"preserve\"/>";
    let file = zip_of(&[("xl/workbook.xml", "<workbook/>"), ("xl/styles.xml", styles)]);
    let xml = text(&repair(&file).expect("a repair"), "xl/styles.xml");
    roxmltree::Document::parse(&xml).unwrap();
    for (name, _) in COLLECTIONS.iter() {
        assert!(xml.contains(&format!("<{name}")), "{name} is missing in {xml}");
    }
    assert!(xml.contains("xml:space=\"preserve\""), "the root keeps its attributes");
    let bare = text(&repair(&zip_of(&[("xl/styles.xml", "<styleSheet/>")])).expect("a repair"), "xl/styles.xml");
    assert!(bare.starts_with("<styleSheet><fonts"), "{bare}");
}

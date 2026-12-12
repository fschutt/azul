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
    let bare = text(&repair(&zip_of(&[("xl/workbook.xml", "<workbook/>"), ("xl/styles.xml", "<styleSheet/>")])).expect("a repair"), "xl/styles.xml");
    assert!(bare.starts_with("<styleSheet><fonts"), "{bare}");
}

const STRICT_ROOT: &str = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>";
const STRICT_BOOK: &str = "<workbook xmlns=\"http://purl.oclc.org/ooxml/spreadsheetml/main\" xmlns:r=\"http://purl.oclc.org/ooxml/officeDocument/relationships\"><sheets><sheet name=\"A\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>";
const STRICT_RELS: &str = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://purl.oclc.org/ooxml/officeDocument/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>";

#[test]
fn a_strict_workbook_is_read_through_a_copy_with_the_names_of_the_usual_variant() {
    let file = zip_of(&[
        ("_rels/.rels", STRICT_ROOT),
        ("xl/workbook.xml", STRICT_BOOK),
        ("xl/_rels/workbook.xml.rels", STRICT_RELS),
        ("xl/worksheets/sheet1.xml", "<worksheet xmlns=\"http://purl.oclc.org/ooxml/spreadsheetml/main\"/>"),
        ("xl/media/image1.png", "http://purl.oclc.org/ooxml/ is only text here"),
    ]);
    let copy = repair(&file).expect("a copy");
    let book = text(&copy, "xl/workbook.xml");
    assert!(book.contains("http://schemas.openxmlformats.org/spreadsheetml/2006/main"), "{book}");
    assert!(book.contains("xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\""), "{book}");
    assert!(!book.contains("purl.oclc.org"));
    assert!(text(&copy, "xl/_rels/workbook.xml.rels").contains("http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet"));
    assert!(text(&copy, "_rels/.rels").contains("officeDocument/2006/relationships/officeDocument"));
    // only names in XML parts change: a picture and the original file stay as they are
    assert_eq!(text(&copy, "xl/media/image1.png"), "http://purl.oclc.org/ooxml/ is only text here");
    assert!(text(&file, "xl/workbook.xml").contains("purl.oclc.org"));
    assert!(open(&copy, &STANDARD).is_ok());
    // a file of the usual variant needs nothing
    let usual = zip_of(&[("_rels/.rels", "<Relationships/>"), ("xl/workbook.xml", "<workbook/>"), ("xl/styles.xml", &default_styles())]);
    assert!(repair(&usual).is_none());
}

#[test]
fn a_workbook_without_a_style_sheet_gets_the_plain_one() {
    let file = zip_of(&[("xl/workbook.xml", "<workbook/>"), ("xl/worksheets/sheet1.xml", "<worksheet/>")]);
    let fixed = repair(&file).expect("a repair");
    let xml = text(&fixed, "xl/styles.xml");
    roxmltree::Document::parse(&xml).unwrap();
    for (name, _) in COLLECTIONS.iter() {
        assert!(xml.contains(&format!("<{name}")), "{name} in {xml}");
    }
    assert_eq!(text(&fixed, "xl/workbook.xml"), "<workbook/>");
    assert!(open(&fixed, &STANDARD).is_ok());
}

#[test]
fn the_fallback_of_alternate_content_stands_where_the_style_sheet_has_it() {
    let styles = "<x:styleSheet xmlns:x=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><x:fonts count=\"2\">\
        <x:font><x:sz val=\"11\"/></x:font>\
        <mc:AlternateContent xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\"><mc:Choice xmlns:hs=\"urn:hs\" Requires=\"hs\"><x:font hs:extension=\"1\"><x:sz val=\"9\"/><hs:size val=\"100\"/></x:font></mc:Choice><mc:Fallback><x:font><x:sz val=\"9\"/></x:font></mc:Fallback></mc:AlternateContent>\
        </x:fonts></x:styleSheet>";
    let fixed = without_alternate_content(styles).expect("the choice is made");
    roxmltree::Document::parse(&fixed).unwrap();
    assert!(!fixed.contains("Choice") && !fixed.contains("hs:") && !fixed.contains("AlternateContent"), "{fixed}");
    assert_eq!(fixed.matches("<x:font>").count(), 2);
    assert!(without_alternate_content("<styleSheet><fonts/></styleSheet>").is_none());
    // a choice with no fallback leaves nothing
    let none = "<a><mc:AlternateContent><mc:Choice Requires=\"x\"><b/></mc:Choice></mc:AlternateContent></a>";
    assert_eq!(without_alternate_content(none).unwrap(), "<a></a>");
}

#[test]
fn a_table_with_only_a_display_name_gets_a_name() {
    let table = "<table xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" id=\"1\" displayName=\"Sales &amp; costs\" ref=\"A1:B2\"/>";
    let fixed = named_table(table, 1).expect("a name is added");
    assert!(fixed.contains(" name=\"Sales &amp; costs\""), "{fixed}");
    roxmltree::Document::parse(&fixed).unwrap();
    assert!(named_table(&fixed, 1).is_none(), "now it has one");
    assert!(named_table("<table name=\"T\" displayName=\"T\"/>", 1).is_none());
    assert!(named_table("<table id=\"1\"/>", 7).unwrap().contains("name=\"Table7\""));
    assert!(named_table("<notatable/>", 1).is_none());
}

#[test]
fn rows_and_cells_without_references_follow_the_ones_before_them() {
    let sheet = "<worksheet><sheetData><row><c t=\"s\"><v>0</v></c><c><v>1</v></c></row><row r=\"5\"><c><v>2</v></c><c r=\"C5\"/></row><row><c/></row></sheetData></worksheet>";
    let fixed = numbered(sheet).expect("references are added");
    assert_eq!(
        fixed,
        "<worksheet><sheetData><row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"B1\"><v>1</v></c></row><row r=\"5\"><c r=\"A5\"><v>2</v></c><c r=\"C5\"/></row><row r=\"6\"><c r=\"A6\"/></row></sheetData></worksheet>"
    );
    assert!(numbered(&fixed).is_none(), "every one has its reference now");
    assert!(tags_lack_reference(sheet));
    assert!(!tags_lack_reference(&fixed));
    // text that is cut in the middle of a tag is read as far as it goes
    assert!(!tags_lack_reference("<worksheet><sheetData><row r=\"1\"><c r=\"A1\"/><c r=\"B"));
    assert!(tags_lack_reference("<worksheet><sheetData><row r=\"1\"><c/><c r=\"B"));
}

#[test]
fn a_cell_without_a_reference_far_into_a_big_sheet_is_found_and_a_reference_that_means_nothing_is_left_alone() {
    let mut sheet = String::from("<worksheet><sheetData>");
    for row in 1..=4000 {
        sheet.push_str(&format!("<row r=\"{row}\"><c r=\"A{row}\"><v>1</v></c><c r=\"B{row}\"><v>2</v></c></row>"));
    }
    assert!(sheet.len() > 3 * PIECE_BYTES);
    let whole = zip_of(&[("xl/worksheets/sheet1.xml", &format!("{sheet}</sheetData></worksheet>"))]);
    assert!(!lacks_references(&whole, "xl/worksheets/sheet1.xml"));
    let late = zip_of(&[("xl/worksheets/sheet1.xml", &format!("{sheet}<row r=\"4001\"><c/></row></sheetData></worksheet>"))]);
    assert!(lacks_references(&late, "xl/worksheets/sheet1.xml"));
    assert!(!lacks_references(&late, "xl/worksheets/missing.xml"));
    // `B` is a reference that is there and wrong: no second `r` is put beside it
    assert!(numbered("<worksheet><sheetData><row r=\"1\"><c r=\"B\"/></row></sheetData></worksheet>").is_none());
    assert_eq!(numbered("<row r=\"1\"><c r=\"B\"/><c/></row>").unwrap(), "<row r=\"1\"><c r=\"B\"/><c r=\"A1\"/></row>");
}

#[test]
fn a_cell_style_without_a_name_gets_one() {
    let styles = "<cellStyles count=\"2\"><cellStyle xfId=\"0\" builtinId=\"0\"/><x:cellStyle xmlns:x=\"urn:x\" xfId=\"1\"/><cellStyle name=\"Good\" xfId=\"2\"/></cellStyles>";
    let fixed = named_cell_styles(styles).expect("names are added");
    assert!(fixed.contains("<cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/>"), "{fixed}");
    assert!(fixed.contains("<x:cellStyle name=\"Style 2\" xmlns:x=\"urn:x\" xfId=\"1\"/>"), "{fixed}");
    assert!(fixed.contains("<cellStyle name=\"Good\" xfId=\"2\"/>"));
    assert!(named_cell_styles(&fixed).is_none());
    assert!(named_cell_styles("<styleSheet/>").is_none());
}

#[test]
fn a_workbook_whose_sheet_has_no_references_is_repaired_as_a_whole() {
    let rels = "<Relationships><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>";
    let sheet = "<worksheet><sheetData><row><c><v>1</v></c></row></sheetData></worksheet>";
    let file = zip_of(&[("xl/workbook.xml", "<workbook/>"), ("xl/_rels/workbook.xml.rels", rels), ("xl/styles.xml", &format!("{HEAD}{FONTS}{FILLS}{BORDERS}<cellStyleXfs count=\"1\"><xf/></cellStyleXfs>{CELL_XFS}<cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\"/></cellStyles><dxfs count=\"0\"/><tableStyles count=\"0\"/></styleSheet>")), ("xl/worksheets/sheet1.xml", sheet)]);
    let fixed = repair(&file).expect("a repair");
    assert_eq!(text(&fixed, "xl/worksheets/sheet1.xml"), "<worksheet><sheetData><row r=\"1\"><c r=\"A1\"><v>1</v></c></row></sheetData></worksheet>");
    assert_eq!(text(&fixed, "xl/workbook.xml"), "<workbook/>");
}

const SHEET_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet";
const TABLE_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/table";

fn rels_of(items: &[(&str, &str, &str)]) -> String {
    let body: String = items.iter().map(|(id, kind, target)| format!("<Relationship Id=\"{id}\" Type=\"{kind}\" Target=\"{target}\"/>")).collect();
    format!("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{body}</Relationships>")
}

#[test]
fn sheets_that_lie_outside_the_folder_of_sheets_move_into_it_with_their_relationships() {
    // calamine's own files: a sheet at the top of the package (an absolute target), one in `xl/`, tables in other places
    let workbook_rels = rels_of(&[("rId1", SHEET_REL, "/sheet1.xml"), ("rId2", SHEET_REL, "sheet2.xml"), ("rId3", "http://x/styles", "styles.xml")]);
    let first_rels = rels_of(&[("rId1", TABLE_REL, "tables/table1.xml")]);
    let second_rels = rels_of(&[("rId1", TABLE_REL, "../tables/table2.xml"), ("rId2", "http://x/comments", "../outside.xml")]);
    let file = zip_of(&[
        ("xl/workbook.xml", "<workbook/>"),
        ("xl/_rels/workbook.xml.rels", &workbook_rels),
        ("xl/styles.xml", &default_styles()),
        ("sheet1.xml", "<worksheet><sheetData><row r=\"1\"><c r=\"A1\"/></row></sheetData></worksheet>"),
        ("_rels/sheet1.xml.rels", &first_rels),
        ("tables/table1.xml", "<table name=\"T1\"/>"),
        ("xl/sheet2.xml", "<worksheet><sheetData><row r=\"1\"><c r=\"A1\"/></row></sheetData></worksheet>"),
        ("xl/_rels/sheet2.xml.rels", &second_rels),
        ("tables/table2.xml", "<table name=\"T2\"/>"),
    ]);
    assert!(check_sheets(&file).is_ok());
    let fixed = repair(&file).expect("a repair");
    let info = patch::listing(&fixed).unwrap();
    for name in ["xl/worksheets/sheet1.xml", "xl/worksheets/sheet2.xml", "xl/worksheets/_rels/sheet1.xml.rels", "xl/worksheets/_rels/sheet2.xml.rels", "tables/table1.xml"] {
        assert!(info.has(name), "{name} is missing");
    }
    for name in ["sheet1.xml", "xl/sheet2.xml", "_rels/sheet1.xml.rels", "xl/_rels/sheet2.xml.rels"] {
        assert!(!info.has(name), "{name} is still there");
    }
    let book = text(&fixed, "xl/_rels/workbook.xml.rels");
    roxmltree::Document::parse(&book).unwrap();
    assert!(book.contains("Target=\"worksheets/sheet1.xml\"") && book.contains("Target=\"worksheets/sheet2.xml\""), "{book}");
    assert!(book.contains("Target=\"styles.xml\""), "the other relationships stay: {book}");
    let first = text(&fixed, "xl/worksheets/_rels/sheet1.xml.rels");
    assert!(first.contains("Target=\"/tables/table1.xml\""), "{first}");
    let second = text(&fixed, "xl/worksheets/_rels/sheet2.xml.rels");
    assert!(second.contains("Target=\"/tables/table2.xml\""), "{second}");
    assert!(!second.contains("comments"), "a note outside xl/ cannot be named the way the importer reads it: {second}");
    // a file that has its sheets in the folder is not touched for this
    let usual = zip_of(&[("xl/workbook.xml", "<workbook/>"), ("xl/_rels/workbook.xml.rels", &rels_of(&[("rId1", SHEET_REL, "worksheets/sheet1.xml")])), ("xl/styles.xml", &default_styles()), ("xl/worksheets/sheet1.xml", "<worksheet><sheetData><row r=\"1\"/></sheetData></worksheet>")]);
    assert!(repair(&usual).is_none());
}

#[test]
fn a_sheet_that_the_file_does_not_have_is_refused_before_the_importer_cuts_its_address() {
    let rels = rels_of(&[("rId1", SHEET_REL, "sheet1.xml")]);
    let book = "<workbook xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"A\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>";
    let file = zip_of(&[("xl/workbook.xml", book), ("xl/_rels/workbook.xml.rels", &rels)]);
    assert!(matches!(check_sheets(&file), Err(Refusal::SheetMissing)));
}

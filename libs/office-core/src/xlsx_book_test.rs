use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, ZipWriter};

use super::*;

fn zip_of(parts: &[(&str, &str)]) -> ZipArchive<Cursor<Vec<u8>>> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in parts {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    ZipArchive::new(Cursor::new(zip.finish().unwrap().into_inner())).unwrap()
}

const WORKBOOK: &str = r#"<?xml version="1.0"?><workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
<workbookPr date1904="1"/><bookViews><workbookView activeTab="2"/></bookViews>
<sheets><sheet name="Data &amp; Notes" sheetId="1" r:id="rId1"/><sheet name="Hidden" sheetId="2" state="hidden" r:id="rId2"/><sheet name="Totals" sheetId="3" r:id="rId3"/></sheets></workbook>"#;

const RELS: &str = r#"<Relationships>
<Relationship Id="rId1" Type="x/worksheet" Target="worksheets/sheet1.xml"/>
<Relationship Id="rId2" Type="x/worksheet" Target="/xl/worksheets/sheet2.xml"/>
<Relationship Id="rId3" Type="x/worksheet" Target="../xl/worksheets/sheet3.xml"/>
</Relationships>"#;

#[test]
fn the_sheets_come_in_tab_order_with_their_parts() {
    let mut zip = zip_of(&[("xl/workbook.xml", WORKBOOK), ("xl/_rels/workbook.xml.rels", RELS)]);
    let info = book_info(&mut zip).unwrap();
    let names: Vec<&str> = info.sheets.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["Data & Notes", "Hidden", "Totals"]);
    let parts: Vec<&str> = info.sheets.iter().map(|s| s.part.as_str()).collect();
    assert_eq!(parts, vec!["xl/worksheets/sheet1.xml", "xl/worksheets/sheet2.xml", "xl/worksheets/sheet3.xml"]);
    assert_eq!(info.sheets.iter().map(|s| s.hidden).collect::<Vec<_>>(), vec![false, true, false]);
    assert!(info.date1904);
    assert_eq!(info.active, 2);
    assert_eq!(info.first_shown(), 2);
}

#[test]
fn a_saved_tab_that_is_hidden_or_missing_falls_back_to_the_first_shown_sheet() {
    let hidden_tab = WORKBOOK.replace("activeTab=\"2\"", "activeTab=\"1\"");
    let mut zip = zip_of(&[("xl/workbook.xml", &hidden_tab), ("xl/_rels/workbook.xml.rels", RELS)]);
    let info = book_info(&mut zip).unwrap();
    assert_eq!((info.active, info.first_shown()), (1, 0));
    let past_the_end = WORKBOOK.replace("activeTab=\"2\"", "activeTab=\"9\"");
    let mut zip = zip_of(&[("xl/workbook.xml", &past_the_end)]);
    let info = book_info(&mut zip).unwrap();
    assert_eq!((info.active, info.first_shown()), (0, 0));
    assert!(info.sheets.iter().all(|s| s.part.is_empty()), "no relationships, no parts");
}

#[test]
fn a_package_without_a_workbook_is_unreadable() {
    let mut zip = zip_of(&[("word/document.xml", "<x/>")]);
    assert!(matches!(book_info(&mut zip), Err(Refusal::Unreadable(_))));
}

#[test]
fn a_part_is_read_up_to_its_cap() {
    let mut zip = zip_of(&[("a.xml", "0123456789")]);
    assert_eq!(part_text(&mut zip, "a.xml", 4).as_deref(), Some("0123"));
    assert_eq!(part_text(&mut zip, "a.xml", 100).as_deref(), Some("0123456789"));
    assert_eq!(part_text(&mut zip, "b.xml", 100), None);
}

#[test]
fn targets_are_resolved_from_the_workbook_folder() {
    assert_eq!(resolve("xl", "worksheets/sheet1.xml"), "xl/worksheets/sheet1.xml");
    assert_eq!(resolve("xl", "/xl/worksheets/sheet1.xml"), "xl/worksheets/sheet1.xml");
    assert_eq!(resolve("xl", "../xl/./worksheets/sheet1.xml"), "xl/worksheets/sheet1.xml");
    assert_eq!(resolve("xl", "../../../x.xml"), "x.xml");
}

#[test]
fn a_part_cut_inside_a_character_is_repaired_and_not_lost() {
    let mut zip = zip_of(&[("a.xml", "a\u{e9}b")]);
    assert_eq!(part_text(&mut zip, "a.xml", 2).as_deref(), Some("a\u{fffd}"));
    assert_eq!(part_text(&mut zip, "a.xml", 3).as_deref(), Some("a\u{e9}"));
}

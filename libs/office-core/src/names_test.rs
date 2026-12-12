use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, ZipWriter};

use super::*;
use crate::{
    open::{open, Family, Origin},
    package::STANDARD,
};

fn zip_of(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in parts {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn names_of(bytes: &[u8]) -> Vec<String> {
    crate::patch::listing(bytes).unwrap().entries.iter().map(|e| e.name.clone()).collect()
}

const MAIN_TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";

fn types(main: &str) -> String {
    format!("<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Override PartName=\"{main}\" ContentType=\"{MAIN_TYPE}\"/></Types>")
}

fn root_rels(target: &str) -> String {
    format!("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"{target}\"/></Relationships>")
}

#[test]
fn backslashes_and_other_case_are_written_the_standard_way() {
    let file = zip_of(&[
        ("[content_types].xml", &types("/xl/workbook.xml")),
        ("_rels\\.rels", &root_rels("/xl/workbook.xml")),
        ("xl\\workbook.xml", "<workbook/>"),
        ("xl\\sharedstrings.xml", "<sst/>"),
        ("xl\\worksheets\\sheet1.xml", "<worksheet/>"),
    ]);
    let fixed = fixed(&file).expect("the names change");
    assert_eq!(names_of(&fixed), ["[Content_Types].xml", "_rels/.rels", "xl/workbook.xml", "xl/sharedStrings.xml", "xl/worksheets/sheet1.xml"]);
    // the parts themselves are the same bytes
    assert_eq!(crate::package::read_part(&fixed, "xl/workbook.xml", 1 << 10).unwrap(), b"<workbook/>");
    // and the file now opens as an Excel file, marked as one whose names were fixed
    let opened = open(&file, &STANDARD, None).unwrap();
    assert_eq!((opened.family, opened.origin), (Family::Excel, Origin::Renamed));
}

#[test]
fn a_workbook_at_the_top_of_the_package_moves_into_its_folder() {
    let file = zip_of(&[
        ("[Content_Types].xml", &types("/workbook.xml")),
        ("_rels/.rels", &root_rels("workbook.xml")),
        ("_rels/workbook.xml.rels", "<Relationships/>"),
        ("workbook.xml", "<workbook/>"),
        ("sheet1.xml", "<worksheet/>"),
        ("docProps/core.xml", "<core/>"),
    ]);
    let fixed = fixed(&file).expect("the parts move");
    let mut names = names_of(&fixed);
    names.sort();
    assert_eq!(names, ["[Content_Types].xml", "_rels/.rels", "docProps/core.xml", "xl/_rels/workbook.xml.rels", "xl/sheet1.xml", "xl/workbook.xml"]);
}

#[test]
fn a_workbook_with_another_name_in_its_folder_gets_the_usual_one() {
    let file = zip_of(&[
        ("[Content_Types].xml", &types("/xl/workbook2.xml")),
        ("_rels/.rels", &root_rels("xl/workbook2.xml")),
        ("xl/_rels/workbook2.xml.rels", "<Relationships/>"),
        ("xl/workbook2.xml", "<workbook/>"),
        ("xl/sheet1.xml", "<worksheet/>"),
    ]);
    let fixed = fixed(&file).expect("the main part is renamed");
    let mut names = names_of(&fixed);
    names.sort();
    assert_eq!(names, ["[Content_Types].xml", "_rels/.rels", "xl/_rels/workbook.xml.rels", "xl/sheet1.xml", "xl/workbook.xml"]);
}

#[test]
fn a_package_with_the_standard_names_and_no_zip_are_left_alone() {
    let file = zip_of(&[("[Content_Types].xml", &types("/xl/workbook.xml")), ("_rels/.rels", &root_rels("xl/workbook.xml")), ("xl/workbook.xml", "<workbook/>")]);
    assert!(fixed(&file).is_none());
    assert!(fixed(b"not a zip").is_none());
    assert!(fixed(b"").is_none());
}

#[test]
fn two_parts_that_would_get_one_name_are_left_alone() {
    let file = zip_of(&[("xl\\workbook.xml", "<a/>"), ("xl/workbook.xml", "<b/>")]);
    assert!(fixed(&file).is_none());
}

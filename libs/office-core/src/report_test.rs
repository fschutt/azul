use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, ZipWriter};

use super::*;
use crate::package::{open, STANDARD};

fn zip_of(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in parts {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn a_word_file_reports_what_the_editor_does_not_keep() {
    let body = b"<w:document><w:p><w:r><w:footnoteReference w:id=\"2\"/></w:r></w:p><w:ins w:id=\"1\"><w:r/></w:ins><w:ins w:id=\"2\"><w:r/></w:ins><w:del w:id=\"3\"/><w:p><w:r><w:fldChar w:fldCharType=\"begin\"/></w:r></w:p></w:document>";
    let file = zip_of(&[
        ("word/document.xml", body),
        ("word/header1.xml", b"<w:hdr/>"),
        ("word/footer1.xml", b"<w:ftr/>"),
        ("word/charts/chart1.xml", b"<c:chartSpace/>"),
        ("word/vbaProject.bin", b"x"),
    ]);
    let package = open(&file, &STANDARD).unwrap();
    let report = docx(&file, &package, &[]);
    assert_eq!(report.count(Feature::Notes), 1);
    assert_eq!(report.count(Feature::TrackedChanges), 3);
    assert_eq!(report.count(Feature::HeadersFooters), 2);
    assert_eq!(report.count(Feature::Charts), 1);
    assert_eq!(report.count(Feature::Macros), 1);
    assert_eq!(report.count(Feature::Fields), 1);
    assert_eq!(report.count(Feature::Comments), 0);
    let order: Vec<Feature> = report.dropped.iter().map(|d| d.feature).collect();
    let mut sorted = order.clone();
    sorted.sort();
    assert_eq!(order, sorted, "in the order of the enum");
}

#[test]
fn what_is_in_the_text_is_counted_whatever_the_prefix_and_once() {
    let body = b"<x:document><mc:AlternateContent><mc:Choice><wps:txbx><x:txbxContent/></wps:txbx></mc:Choice><mc:Fallback><x:txbxContent/></mc:Fallback></mc:AlternateContent><x:commentReference x:id=\"1\"/><m:oMathPara><m:oMath/></m:oMathPara></x:document>";
    let file = zip_of(&[("word/document.xml", body)]);
    let report = docx(&file, &open(&file, &STANDARD).unwrap(), &[]);
    assert_eq!((report.count(Feature::TextBoxes), report.count(Feature::Comments), report.count(Feature::Equations)), (1, 1, 1));
}

#[test]
fn what_the_app_keeps_is_not_reported() {
    let file = zip_of(&[("word/document.xml", b"<w:document><w:ins w:id=\"1\"/></w:document>"), ("word/header1.xml", b"<w:hdr/>")]);
    let package = open(&file, &STANDARD).unwrap();
    let report = docx(&file, &package, &[Feature::TrackedChanges]);
    assert_eq!(report.count(Feature::TrackedChanges), 0);
    assert_eq!(report.count(Feature::HeadersFooters), 1);
    assert!(!report.is_empty());
    assert!(docx(b"", &open(&zip_of(&[("word/document.xml", b"<w:document/>")]), &STANDARD).unwrap(), &[]).is_empty());
}

#[test]
fn a_workbook_and_a_deck_report_their_parts() {
    let sheet = zip_of(&[
        ("xl/workbook.xml", b"<workbook/>"),
        ("xl/charts/chart1.xml", b"<c/>"),
        ("xl/charts/chart2.xml", b"<c/>"),
        ("xl/pivotTables/pivotTable1.xml", b"<p/>"),
        ("xl/comments1.xml", b"<c/>"),
        ("xl/media/image1.png", b"x"),
    ]);
    let r = xlsx(&sheet, &open(&sheet, &STANDARD).unwrap(), &[]);
    assert_eq!((r.count(Feature::Charts), r.count(Feature::PivotTables), r.count(Feature::CellNotes), r.count(Feature::Drawings)), (2, 1, 1, 1));
    let sheet = zip_of(&[
        ("xl/workbook.xml", b"<workbook/>"),
        ("xl/worksheets/sheet1.xml", b"<worksheet><autoFilter ref=\"A1:C9\"/><dataValidations count=\"2\"><dataValidation type=\"list\"/><dataValidation type=\"whole\"/></dataValidations></worksheet>"),
        ("xl/worksheets/sheet2.xml", b"<worksheet/>"),
        ("xl/tables/table1.xml", b"<table/>"),
    ]);
    let r = xlsx(&sheet, &open(&sheet, &STANDARD).unwrap(), &[]);
    assert_eq!((r.count(Feature::Tables), r.count(Feature::DataValidation), r.count(Feature::Filters)), (1, 2, 1));
    let deck = zip_of(&[
        ("ppt/presentation.xml", b"<p/>"),
        ("ppt/slides/slide1.xml", b"<p:sld><p:transition><p:cover/></p:transition><p:timing/></p:sld>"),
        ("ppt/slides/slide2.xml", b"<p:sld><p:transition><p:fade/></p:transition></p:sld>"),
        ("ppt/slides/slide3.xml", b"<p:sld/>"),
        ("ppt/media/media1.mp4", b"x"),
        ("ppt/media/image1.png", b"x"),
    ]);
    let r = pptx(&deck, &open(&deck, &STANDARD).unwrap(), &[]);
    assert_eq!((r.count(Feature::Animations), r.count(Feature::Transitions), r.count(Feature::Media)), (1, 1, 1));
}

#[test]
fn every_feature_has_its_own_sentence_key() {
    let mut keys: Vec<&str> = Feature::ALL.iter().map(|f| f.key()).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), Feature::ALL.len());
    assert!(keys.iter().all(|k| k.starts_with("kit-office-lost-")));
    let mut sorted = Feature::ALL;
    sorted.sort();
    assert_eq!(sorted, Feature::ALL, "ALL is in the order of the enum");
}

#[test]
fn the_markers_of_a_numbered_main_part_are_counted() {
    let file = zip_of(&[("word/document2.xml", b"<w:document><w:footnoteReference w:id=\"2\"/></w:document>")]);
    let package = open(&file, &STANDARD).unwrap();
    assert_eq!(docx(&file, &package, &[]).count(Feature::Notes), 1);
}

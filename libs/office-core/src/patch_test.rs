use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

use super::*;
use crate::package::{open, STANDARD};

fn zip_of(parts: &[(&str, &[u8], CompressionMethod)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes, method) in parts {
        zip.start_file(*name, SimpleFileOptions::default().compression_method(*method)).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn original() -> Vec<u8> {
    let big: Vec<u8> = (0..20_000u32).map(|i| b'a' + (i % 23) as u8).collect();
    zip_of(&[
        ("[Content_Types].xml", b"<Types/>", CompressionMethod::Deflated),
        ("xl/workbook.xml", b"<workbook/>", CompressionMethod::Deflated),
        ("xl/worksheets/sheet1.xml", b"<worksheet><sheetData/></worksheet>", CompressionMethod::Deflated),
        ("xl/charts/chart1.xml", &big, CompressionMethod::Deflated),
        ("xl/media/image1.png", &big[..5000], CompressionMethod::Stored),
        ("xl/calcChain.xml", b"<calcChain/>", CompressionMethod::Deflated),
    ])
}

/// The stored (compressed) bytes of a part, as they lie in the zip.
fn raw(bytes: &[u8], name: &str) -> Vec<u8> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    for i in 0..zip.len() {
        let file = zip.by_index_raw(i).unwrap();
        if file.name().unwrap() == name {
            let (start, len) = (file.data_start().expect("a start") as usize, file.compressed_size() as usize);
            return bytes[start..start + len].to_vec();
        }
    }
    panic!("no part {name}")
}

fn names(bytes: &[u8]) -> Vec<String> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..zip.len()).map(|i| zip.by_index_raw(i).unwrap().name().unwrap().to_string()).collect()
}

#[test]
fn a_patch_that_changes_nothing_keeps_every_part_as_it_was() {
    let file = original();
    let result = apply(&file, &Patch::default()).unwrap();
    let cmp = compare(&file, &result).unwrap();
    assert_eq!(cmp.same.len(), 6);
    assert!(cmp.changed.is_empty() && cmp.missing.is_empty() && cmp.new.is_empty());
    assert_eq!(names(&file), names(&result), "the order stays");
    assert!(open(&result, &STANDARD).is_ok());
}

#[test]
fn only_the_named_parts_change_and_the_others_are_copied_byte_for_byte() {
    let file = original();
    let package = open(&file, &STANDARD).unwrap();
    let mut patch = Patch::default();
    patch.set("xl/worksheets/sheet1.xml", b"<worksheet><sheetData><row r=\"1\"/></sheetData></worksheet>".to_vec(), &package);
    patch.set("xl/sharedStrings.xml", b"<sst/>".to_vec(), &package);
    patch.remove("xl/calcChain.xml");
    let result = apply(&file, &patch).unwrap();
    let cmp = compare(&file, &result).unwrap();
    assert_eq!(cmp.changed, vec!["xl/worksheets/sheet1.xml".to_string()]);
    assert_eq!(cmp.missing, vec!["xl/calcChain.xml".to_string()]);
    assert_eq!(cmp.new, vec!["xl/sharedStrings.xml".to_string()]);
    assert_eq!(cmp.same.len(), 4);
    // the compressed bytes of what was not touched are the same ones, stored and deflated alike
    for name in ["[Content_Types].xml", "xl/workbook.xml", "xl/charts/chart1.xml", "xl/media/image1.png"] {
        assert_eq!(raw(&file, name), raw(&result, name), "{name}");
    }
    assert_eq!(names(&result), ["[Content_Types].xml", "xl/workbook.xml", "xl/worksheets/sheet1.xml", "xl/charts/chart1.xml", "xl/media/image1.png", "xl/sharedStrings.xml"]);
    assert!(open(&result, &STANDARD).is_ok());
}

#[test]
fn a_part_set_twice_is_written_once_and_a_removed_part_stays_out() {
    let file = original();
    let package = open(&file, &STANDARD).unwrap();
    let mut patch = Patch::default();
    patch.set("xl/new.xml", b"one".to_vec(), &package);
    patch.set("xl/new.xml", b"two".to_vec(), &package);
    patch.remove("xl/new.xml");
    patch.set("xl/new2.xml", b"a".to_vec(), &package);
    patch.set("xl/new2.xml", b"b".to_vec(), &package);
    patch.remove("xl/calcChain.xml");
    patch.set("xl/calcChain.xml", b"<calcChain n=\"2\"/>".to_vec(), &package);
    assert!(!patch.removed.contains("xl/calcChain.xml"), "setting a part takes it out of the removed ones");
    let result = apply(&file, &patch).unwrap();
    let list = names(&result);
    assert_eq!(list.iter().filter(|n| n.as_str() == "xl/new2.xml").count(), 1);
    assert!(!list.contains(&"xl/new.xml".to_string()));
    let cmp = compare(&file, &result).unwrap();
    assert_eq!(cmp.changed, vec!["xl/calcChain.xml".to_string()]);
}

#[test]
fn a_file_that_is_no_zip_is_a_sentence_not_a_panic() {
    assert!(apply(b"not a zip", &Patch::default()).is_err());
    assert!(compare(b"not a zip", &original()).is_err());
    assert!(Patch::default().is_empty());
}

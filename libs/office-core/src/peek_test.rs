use super::*;
use crate::package::{self, STANDARD};

fn zip_of(parts: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in parts {
        zip.start_file(*name, SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn a_file_that_is_no_zip_is_refused_before_anything_is_listed() {
    assert_eq!(open(b"", &STANDARD).err(), Some(Refusal::Empty));
    assert_eq!(open(b"plain text", &STANDARD).err(), Some(Refusal::NotAZip));
    let mut ole = OLE_MAGIC.to_vec();
    ole.extend_from_slice(&[0; 64]);
    assert_eq!(open(&ole, &STANDARD).err(), Some(Refusal::OleContainer));
    let file = zip_of(&[("a.txt", b"one".to_vec()), ("b.txt", b"two".to_vec())]);
    let few = Limits { max_entries: 1, ..STANDARD };
    assert_eq!(open(&file, &few).err(), Some(Refusal::TooManyEntries { entries: 2, max: 1 }));
    let small = Limits { max_file_bytes: 10, ..STANDARD };
    assert!(matches!(open(&file, &small).err(), Some(Refusal::FileTooLarge { max: 10, .. })));
}

#[test]
fn the_entries_are_listed_with_their_sizes_and_found_by_name() {
    let file = zip_of(&[("word/document.xml", vec![b'x'; 5000]), ("word/styles.xml", b"<s/>".to_vec())]);
    let source = open(&file, &STANDARD).unwrap();
    assert_eq!(source.items.len(), 2);
    assert_eq!(source.items[0].name, "word/document.xml");
    assert_eq!(source.items[0].size, 5000);
    assert!(source.items[0].packed < 5000, "the zip holds the part deflated");
    assert!(!source.items[0].dir);
    assert_eq!(source.index_of("word/styles.xml"), Some(1));
    assert_eq!(source.index_of("word/missing.xml"), None);
    let package = source.package();
    assert!(package.has("word/document.xml"));
    assert_eq!(package.docx_main(), Some("word/document.xml"));
}

#[test]
fn parts_are_copied_as_they_are_stored_and_put_by_hand() {
    let file = zip_of(&[("keep.xml", b"<keep/>".to_vec()), ("skip.bin", vec![7; 100]), ("also.xml", b"<also/>".to_vec())]);
    let mut source = open(&file, &STANDARD).unwrap();
    let mut out = Writer::empty();
    out.put("new.xml", b"<new/>").unwrap();
    out.copy(&mut source.zip, 0, "keep.xml").unwrap();
    out.copy(&mut source.zip, 2, "also.xml").unwrap();
    // a name written twice is written once
    out.copy(&mut source.zip, 0, "keep.xml").unwrap();
    out.put("new.xml", b"<other/>").unwrap();
    let made = out.finish().unwrap();
    let package = package::open(&made, &STANDARD).unwrap();
    let names: Vec<&str> = package.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, vec!["new.xml", "keep.xml", "also.xml"]);
    assert_eq!(package::read_part(&made, "new.xml", 100).unwrap(), b"<new/>");
    assert_eq!(package::read_part(&made, "keep.xml", 100).unwrap(), b"<keep/>");
    assert_eq!(package::read_part(&made, "also.xml", 100).unwrap(), b"<also/>");
}

#[test]
fn the_name_of_an_element_loses_its_prefix() {
    assert_eq!(local_name("w:p"), "p");
    assert_eq!(local_name("p"), "p");
    assert_eq!(local_name("a:b:c"), "c");
    assert_eq!(local_name(""), "");
}

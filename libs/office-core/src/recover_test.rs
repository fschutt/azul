use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use super::*;
use crate::{
    open::{open, Family, Origin},
    package::{Limits, Refusal, STANDARD},
};

fn zip_of(parts: &[(&str, &[u8])], method: CompressionMethod) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in parts {
        zip.start_file(*name, SimpleFileOptions::default().compression_method(method)).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// Where the list of parts starts, from the record that ends the file.
fn list_start(file: &[u8]) -> usize {
    let end = file.len() - 22;
    assert_eq!(&file[end..end + 4], &END);
    u32::from_le_bytes([file[end + 16], file[end + 17], file[end + 18], file[end + 19]]) as usize
}

fn names(file: &[u8]) -> Vec<String> {
    let opened = open(file, &STANDARD, None).expect("opens");
    opened.info.entries.iter().map(|e| e.name.clone()).collect()
}

static PARTS: [(&str, &[u8]); 3] = [
    ("[Content_Types].xml", b"<Types/>"),
    ("word/document.xml", b"<w:document>the first words of a document that was being downloaded</w:document>"),
    ("word/styles.xml", b"<w:styles>and the styles, which come last</w:styles>"),
];

#[test]
fn a_file_without_the_list_of_its_parts_opens_with_every_part_it_has() {
    for method in [CompressionMethod::Stored, CompressionMethod::Deflated] {
        let file = zip_of(&PARTS, method);
        // a copy that stopped after the last part, and one that stopped in the list
        for cut in [list_start(&file), list_start(&file) + 10, file.len() - 5] {
            let opened = open(&file[..cut], &STANDARD, None).expect("a file with its end missing opens");
            assert_eq!((opened.family, opened.origin), (Family::Word, Origin::Recovered));
            assert_eq!(names(&opened.package), ["[Content_Types].xml", "word/document.xml", "word/styles.xml"], "{method:?} cut at {cut}");
        }
    }
}

#[test]
fn a_part_that_is_cut_off_is_left_out_and_the_others_stay() {
    let file = zip_of(&PARTS, CompressionMethod::Stored);
    let last = file.windows(10).position(|w| w == b"<w:styles>").expect("the last part is in the file");
    let opened = open(&file[..last + 8], &STANDARD, None).expect("the whole parts open");
    assert_eq!(opened.origin, Origin::Recovered);
    assert_eq!(names(&opened.package), ["[Content_Types].xml", "word/document.xml"]);
    // the part that is whole is the one that was written
    assert_eq!(crate::package::read_part(&opened.package, "word/document.xml", 1 << 10).as_deref(), Some(PARTS[1].1));
}

#[test]
fn a_damaged_list_of_parts_is_made_again_from_the_parts() {
    let mut file = zip_of(&PARTS, CompressionMethod::Deflated);
    let start = list_start(&file);
    // every entry of the list says something else
    for byte in &mut file[start..start + 4] {
        *byte = 0;
    }
    let opened = open(&file, &STANDARD, None).expect("opens");
    assert_eq!(opened.origin, Origin::Recovered);
    assert_eq!(names(&opened.package).len(), 3);
}

/// The crc of `bytes`, bit by bit (a test needs it for a file that the zip writer does not make).
fn crc(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// A zip with no list, whose parts say their sizes behind them (Java's writers do), `signature`: the record has its signature.
fn with_sizes_behind(parts: &[(&str, &[u8])], signature: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, bytes) in parts {
        out.extend_from_slice(&LOCAL);
        // version, flags (the sizes are behind, UTF-8 names), stored, time, date, crc and sizes not known yet
        out.extend_from_slice(&[10, 0, 8, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        out.extend_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(bytes);
        if signature {
            out.extend_from_slice(&DESCRIPTOR);
        }
        out.extend_from_slice(&crc(bytes).to_le_bytes());
        out.extend_from_slice(&u32::try_from(bytes.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&u32::try_from(bytes.len()).unwrap().to_le_bytes());
    }
    out
}

#[test]
fn parts_that_say_their_sizes_behind_them_are_found_by_the_record_there() {
    // the stored parts are read from their sizes, which the record behind each one holds
    let file = with_sizes_behind(&PARTS, true);
    let opened = open(&file, &STANDARD, None).expect("opens");
    assert_eq!(opened.origin, Origin::Recovered);
    assert_eq!(names(&opened.package).len(), 3);
    assert_eq!(crate::package::read_part(&opened.package, "word/styles.xml", 1 << 10).as_deref(), Some(PARTS[2].1));
    // the last record cut in two: that part is left out
    let cut = open(&file[..file.len() - 6], &STANDARD, None).expect("opens");
    assert_eq!(names(&cut.package).len(), 2);
}

#[test]
fn a_part_whose_record_of_sizes_lies_about_the_distance_is_not_taken() {
    let mut file = with_sizes_behind(&PARTS[..1], true);
    // the size in the record is not the number of bytes before it
    let len = file.len();
    file[len - 8] ^= 1;
    assert_eq!(rebuild(&file, 100), None);
}

#[test]
fn what_has_no_whole_part_is_no_zip() {
    assert_eq!(rebuild(b"", 100), None);
    assert_eq!(rebuild(b"plain words", 100), None);
    // a part that is cut in its header, and one cut in its first bytes
    let file = zip_of(&PARTS, CompressionMethod::Stored);
    assert_eq!(rebuild(&file[..20], 100), None);
    assert_eq!(rebuild(&file[..45], 100), None);
    // more parts than the caller allows
    assert_eq!(rebuild(&file[..list_start(&file)], 2), None);
    assert!(rebuild(&file[..list_start(&file)], 3).is_some());
    // a part with a password has nothing to read
    let mut protected = file.clone();
    protected[6] |= 1;
    assert_eq!(rebuild(&protected[..list_start(&protected)], 100), None);
}

#[test]
fn a_file_that_has_the_parts_of_no_office_file_keeps_its_plain_reason() {
    let file = zip_of(&[("hello.txt", b"hi there")], CompressionMethod::Stored);
    let cut = &file[..list_start(&file)];
    assert!(matches!(open(cut, &STANDARD, None), Err(Refusal::Unreadable(why)) if why.contains("end of the file is missing")));
}

#[test]
fn a_rebuilt_file_is_held_to_the_limits_of_any_other() {
    let file = zip_of(&[("word/document.xml", &[b'a'; 5000])], CompressionMethod::Stored);
    let cut = &file[..list_start(&file)];
    let limits = Limits { max_xml_bytes: 1000, ..STANDARD };
    assert!(matches!(open(cut, &limits, None), Err(Refusal::PartTooLarge { .. })));
    assert!(open(cut, &STANDARD, None).is_ok());
}

#[test]
fn a_file_cut_anywhere_or_bent_anywhere_is_a_package_or_a_refusal_never_a_panic() {
    let file = zip_of(&PARTS, CompressionMethod::Deflated);
    for cut in 0..file.len() {
        let _ = open(&file[..cut], &STANDARD, None);
    }
    for at in 0..file.len() {
        for flip in [0x01u8, 0x80, 0xFF] {
            let mut bent = file.clone();
            bent[at] ^= flip;
            let _ = open(&bent, &STANDARD, None);
            let _ = rebuild(&bent[..list_start(&file).min(bent.len())], 100);
        }
    }
}

use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use super::*;

/// A zip of `parts` (name, bytes), deflated.
fn zip_of(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in parts {
        zip.start_file(*name, SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn docx_of(body: &[u8]) -> Vec<u8> {
    zip_of(&[("[Content_Types].xml", b"<Types/>"), ("word/document.xml", body)])
}

#[test]
fn a_small_package_opens_and_its_kind_is_found() {
    let file = docx_of(b"<w:document/>");
    let package = open(&file, &STANDARD).unwrap();
    assert_eq!(package.kind(), Kind::Docx);
    assert!(package.has("word/document.xml"));
    assert_eq!(package.entries.iter().find(|e| e.name == "word/document.xml").unwrap().bytes, 13);
    assert!(package.damaged.is_empty());
    assert_eq!(open(&file, &STANDARD).unwrap().expect(Kind::Xlsx).unwrap_err(), Refusal::WrongKind { found: Kind::Docx });
}

#[test]
fn files_that_are_no_package_are_refused_with_their_own_reason() {
    assert_eq!(open(b"", &STANDARD).unwrap_err(), Refusal::Empty);
    assert_eq!(open(b"just some text, no zip", &STANDARD).unwrap_err(), Refusal::NotAZip);
    let mut ole = OLE_MAGIC.to_vec();
    ole.extend_from_slice(&[0; 512]);
    assert_eq!(open(&ole, &STANDARD).unwrap_err(), Refusal::OleContainer);
    // a zip cut in the middle has no central directory
    let file = docx_of(&[b'x'; 5000]);
    assert!(matches!(open(&file[..file.len() / 2], &STANDARD).unwrap_err(), Refusal::NotAZip | Refusal::Unreadable(_)));
}

#[test]
fn a_file_over_the_size_limit_is_refused_before_it_is_read() {
    let limits = Limits { max_file_bytes: 100, ..STANDARD };
    let file = docx_of(&[b'x'; 5000]);
    assert!(file.len() > 100);
    assert_eq!(open(&file, &limits).unwrap_err(), Refusal::FileTooLarge { bytes: file.len() as u64, max: 100 });
}

#[test]
fn a_part_over_the_limit_is_refused_though_it_is_small_in_the_file() {
    let limits = Limits { max_part_bytes: 10_000, ..STANDARD };
    let file = docx_of(&vec![b' '; 50_000]);
    assert!(file.len() < 1000, "a few hundred bytes stored");
    assert_eq!(open(&file, &limits).unwrap_err(), Refusal::PartTooLarge { name: "word/document.xml".to_string(), max: 10_000 });
}

#[test]
fn an_xml_part_has_a_lower_limit_than_a_picture() {
    let limits = Limits { max_xml_bytes: 10_000, max_part_bytes: 100_000, ..STANDARD };
    let xml = docx_of(&vec![b' '; 50_000]);
    assert_eq!(open(&xml, &limits).unwrap_err(), Refusal::PartTooLarge { name: "word/document.xml".to_string(), max: 10_000 });
    let picture = zip_of(&[("word/media/image1.png", &vec![0u8; 50_000])]);
    assert!(open(&picture, &limits).is_ok(), "the same size as a picture is fine");
}

#[test]
fn a_bomb_is_refused_by_how_many_times_it_inflates() {
    let limits = Limits { ratio_from_bytes: 1 << 10, max_ratio: 50, ..STANDARD };
    let bomb = docx_of(&vec![0u8; 4 << 20]);
    assert_eq!(open(&bomb, &limits).unwrap_err(), Refusal::Bomb { name: "word/document.xml".to_string() });
    // real text of the same size is far below the ratio
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let text: Vec<u8> = (0..(1 << 20))
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            b'a' + u8::try_from((state >> 33) % 26).unwrap_or(0)
        })
        .collect();
    assert!(open(&docx_of(&text), &limits).is_ok());
}

#[test]
fn all_parts_together_are_held_to_one_total() {
    let limits = Limits { max_total_bytes: 5_000, ..STANDARD };
    let file = zip_of(&[("word/document.xml", &[b'a'; 3000]), ("word/styles.xml", &[b'b'; 3000])]);
    assert_eq!(open(&file, &limits).unwrap_err(), Refusal::TotalTooLarge { max: 5_000 });
}

#[test]
fn a_package_with_too_many_entries_is_refused() {
    let limits = Limits { max_entries: 3, ..STANDARD };
    let names: Vec<String> = (0..10).map(|i| format!("word/media/{i}.bin")).collect();
    let parts: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b""[..])).collect();
    assert_eq!(open(&zip_of(&parts), &limits).unwrap_err(), Refusal::TooManyEntries { entries: 10, max: 3 });
}

#[test]
fn a_refusal_names_its_sentence_and_the_numbers_in_it() {
    let r = Refusal::FileTooLarge { bytes: 90 << 20, max: 64 << 20 };
    assert_eq!(r.key(), "kit-office-refuse-file-large");
    assert_eq!(r.args(), vec![("size", "90".to_string()), ("max", "64".to_string())]);
    assert_eq!(Refusal::Empty.args(), Vec::<(&str, String)>::new());
}

#[test]
fn a_part_is_read_up_to_a_cap_and_a_missing_part_is_none() {
    let file = docx_of(b"0123456789");
    assert_eq!(read_part(&file, "word/document.xml", 100).unwrap(), b"0123456789");
    assert_eq!(read_part(&file, "word/document.xml", 4).unwrap(), b"0123");
    assert!(read_part(&file, "word/nothing.xml", 100).is_none());
    assert!(read_part(b"not a zip", "word/document.xml", 100).is_none());
}

#[test]
fn markers_are_counted_without_overlap() {
    assert_eq!(count_marker(b"<w:ins a><w:ins b><w:del >", b"<w:ins "), 2);
    assert_eq!(count_marker(b"aaaa", b"aa"), 2);
    assert_eq!(count_marker(b"abc", b"abcd"), 0);
    assert_eq!(count_marker(b"abc", b""), 0);
    assert_eq!(count_marker(b"", b"a"), 0);
}

#[test]
fn a_word_file_from_word_online_has_its_main_part_numbered() {
    let file = zip_of(&[("[Content_Types].xml", b"<Types/>"), ("word/document2.xml", b"<w:document/>"), ("word/styles.xml", b"<w:styles/>")]);
    let package = open(&file, &STANDARD).unwrap();
    assert_eq!(package.kind(), Kind::Docx);
    assert_eq!(package.docx_main(), Some("word/document2.xml"));
    // a part that only looks like it is no main part
    let other = zip_of(&[("word/documentation.xml", b"<x/>"), ("word/document3.xml.rels", b"<x/>")]);
    assert_eq!(open(&other, &STANDARD).unwrap().kind(), Kind::Other);
}

use std::{
    io::{SeekFrom, Write as _},
    sync::Mutex,
};

use super::*;
use crate::docx::{write, Block, Document as Written};

fn word_file(text: &str) -> Vec<u8> {
    write(&Written { blocks: vec![Block::paragraph(text)], ..Written::default() }).expect("a Word file")
}

/// The Word file at `bytes` with the office file `part` as a piece of its text (`w:altChunk`).
fn with_a_file_inside(bytes: &[u8], part: &[u8]) -> Vec<u8> {
    let chunk = r#"<w:altChunk xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:id="rIdChunk"/>"#;
    let names = r#"<Relationship Id="rIdChunk" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="chunk.docx"/>"#;
    let kind = r#"<Default Extension="docx" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document"/>"#;
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut add = |name: &str, bytes: &[u8]| {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).expect("a part");
        zip.write_all(bytes).expect("its bytes");
    };
    for entry in package::open(bytes, &Limits::default()).expect("a package").entries {
        let xml = package::read_part(bytes, &entry.name, u64::MAX).expect("a part");
        let (before, more) = match entry.name.as_str() {
            "word/document.xml" => ("<w:p", chunk),
            "word/_rels/document.xml.rels" => ("</Relationships>", names),
            "[Content_Types].xml" => ("</Types>", kind),
            _ => ("", ""),
        };
        let xml = match String::from_utf8(xml) {
            Ok(text) if !more.is_empty() => {
                assert!(text.contains(before), "{}: {text}", entry.name);
                text.replacen(before, &format!("{more}{before}"), 1).into_bytes()
            }
            Ok(text) => text.into_bytes(),
            Err(other) => other.into_bytes(),
        };
        add(&entry.name, &xml);
    }
    add("word/chunk.docx", part);
    zip.finish().expect("a zip").into_inner()
}

fn text_of(bytes: &[u8]) -> String {
    let package = package::open(bytes, &Limits::default()).expect("a package");
    read(bytes, DocumentFormat::Docx, Some(&package), |document| document.plain_text()).expect("no panic").expect("a document")
}

fn inside(bytes: &[u8], levels: usize, mut left: usize) -> Inside {
    try_inside(bytes, &package::open(bytes, &Limits::default()).expect("a package"), levels, &mut left)
}

/// A file that writes down on which thread it was read.
struct Watched {
    file: Cursor<Vec<u8>>,
    seen: Arc<Mutex<Vec<Option<String>>>>,
}

impl Read for Watched {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.seen.lock().expect("the list").push(std::thread::current().name().map(str::to_string));
        self.file.read(buf)
    }
}

impl Seek for Watched {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.file.seek(to)
    }
}

/// The parser reads on a thread without a name, and in a shipped program a panic there is the end of it. `examples/hostile_office.rs` has
/// the panic itself: here the build unwinds, and the parser catches it.
#[test]
fn a_file_is_read_behind_the_wall_before_the_parser_takes_it_to_a_thread_of_its_own() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (list, file) = (Arc::clone(&seen), word_file("some text"));
    let text = word_text_from(move || Watched { file: Cursor::new(file.clone()), seen: Arc::clone(&list) }).expect("no panic").expect("a document");
    assert!(text.contains("some text"), "{text}");
    let seen = seen.lock().expect("the list").clone();
    let contained = Some(azlin_contain::THREAD_NAME.to_string());
    let parser = seen.iter().position(|name| *name != contained).expect("the parser reads the file too");
    assert!(parser > 0, "the parser was the first to read it");
}

#[test]
fn an_office_file_inside_a_word_file_is_still_part_of_its_text() {
    let file = with_a_file_inside(&word_file("the letter"), &word_file("the clause"));
    assert_eq!(inside(&file, 3, 256), Inside::Read);
    let text = text_of(&file);
    assert!(text.contains("the letter") && text.contains("the clause"), "{text}");
}

#[test]
fn a_word_file_opens_without_an_office_file_inside_that_cannot_be_tried() {
    let file = with_a_file_inside(&word_file("the letter"), b"no package");
    assert_eq!(inside(&file, 3, 256), Inside::LeftOut);
    assert!(text_of(&file).contains("the letter"));
}

#[test]
fn files_inside_files_are_tried_as_deep_and_as_many_as_the_parser_opens() {
    let bad = with_a_file_inside(&word_file("second"), b"no package");
    let file = with_a_file_inside(&word_file("first"), &bad);
    assert_eq!(inside(&file, 2, 256), Inside::LeftOut);
    assert_eq!(inside(&file, 1, 256), Inside::Read, "the parser does not go there");
    let fine = with_a_file_inside(&word_file("first"), &word_file("second"));
    assert_eq!(inside(&fine, 3, 1), Inside::Read);
    assert_eq!(inside(&fine, 3, 0), Inside::LeftOut);
}

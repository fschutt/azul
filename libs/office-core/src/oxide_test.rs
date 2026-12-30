use std::{
    io::{SeekFrom, Write as _},
    sync::Mutex,
};

use super::*;
use crate::{
    docx::{write, Block, Document as Written},
    package::{self, Limits},
};

fn word_file(text: &str) -> Vec<u8> {
    write(&Written { blocks: vec![Block::paragraph(text)], ..Written::default() }).expect("a Word file")
}

/// The Word file at `bytes` with the Word file `part` inside, as Word writes an object that was put in (`o:OLEObject`).
fn with_a_file_inside(bytes: &[u8], part: &[u8]) -> Vec<u8> {
    let object = r#"<w:p><w:r><w:object><o:OLEObject xmlns:o="urn:schemas-microsoft-com:office:office" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" Type="Embed" ProgID="Word.Document.12" r:id="rIdInside"/></w:object></w:r></w:p>"#;
    let names = r#"<Relationship Id="rIdInside" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/package" Target="embeddings/inside.docx"/>"#;
    let kind = r#"<Default Extension="docx" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document"/>"#;
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut add = |name: &str, bytes: &[u8]| {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).expect("a part");
        zip.write_all(bytes).expect("its bytes");
    };
    for entry in package::open(bytes, &Limits::default()).expect("a package").entries {
        let mut part = package::read_part(bytes, &entry.name, u64::MAX).expect("a part");
        let change = match entry.name.as_str() {
            "word/document.xml" => Some(("<w:p>", object)),
            "word/_rels/document.xml.rels" => Some(("</Relationships>", names)),
            "[Content_Types].xml" => Some(("</Types>", kind)),
            _ => None,
        };
        if let Some((before, more)) = change {
            let xml = String::from_utf8(part).expect("text");
            assert!(xml.contains(before), "{}: {xml}", entry.name);
            part = xml.replacen(before, &format!("{more}{before}"), 1).into_bytes();
        }
        add(&entry.name, &part);
    }
    add("word/embeddings/inside.docx", part);
    zip.finish().expect("a zip").into_inner()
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

/// The parser opened it on one more thread, where nobody had read it before: what is wrong in it ended the program. The person is told that
/// the document has something inside that is not shown.
#[test]
fn a_file_inside_a_word_file_stays_closed_and_is_counted() {
    let file = with_a_file_inside(&word_file("the letter"), &word_file("the clause"));
    // twice: the first file of the program and all others are read the same way
    for _ in 0..2 {
        let text = read(&file, DocumentFormat::Docx, |document| document.plain_text()).expect("no panic").expect("a document");
        assert!(text.contains("the letter") && !text.contains("the clause"), "{text}");
    }
    let report = crate::docx_read::read(&file, &Limits::default()).expect("a document").report;
    assert!(report.count(crate::report::Feature::EmbeddedObjects) > 0, "{report:?}");
}

use std::io::Cursor;

use super::*;
use crate::{
    docx::{write, Image as DocxImage, ImageFormat},
    package::STANDARD,
};

fn tiny_png() -> Vec<u8> {
    let mut b = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
    b.extend_from_slice(&2u32.to_be_bytes());
    b.extend_from_slice(&1u32.to_be_bytes());
    b.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    b
}

fn run(text: &str) -> Run {
    Run::plain(text)
}

/// What our writer makes, read by someone else's reader: the model of the Word writer comes back.
fn written() -> Document {
    Document {
        title: "Quarterly review".into(),
        images: vec![DocxImage { bytes: tiny_png(), format: ImageFormat::Png }],
        blocks: vec![
            Block::new(Kind::Heading(1), vec![run("Quarterly review")]),
            Block::new(
                Kind::Paragraph,
                vec![
                    run("Some "),
                    Run { bold: true, ..run("bold") },
                    run(", "),
                    Run { italic: true, underline: true, ..run("loud") },
                    run(", "),
                    Run { link: Some("https://example.org/wiki".into()), ..run("the wiki") },
                    run(" and "),
                    Run { color: Some([204, 0, 0]), ..run("red") },
                ],
            ),
            Block { align: Align::Center, ..Block::new(Kind::Heading(2), vec![run("Centered")]) },
            Block::new(Kind::Bullet(0), vec![run("first")]),
            Block::new(Kind::Bullet(1), vec![run("nested")]),
            Block::new(Kind::Numbered(0), vec![run("one")]),
            Block::new(Kind::Numbered(0), vec![run("two")]),
            Block::paragraph("between"),
            Block::new(Kind::Numbered(0), vec![run("again one")]),
            Block::new(Kind::Rule, vec![]),
            Block::new(Kind::Image { index: 0, alt: "a tiny picture".into(), width_px: 2, height_px: 1 }, vec![]),
            Block::new(Kind::PageBreak, vec![]),
            Block::new(Kind::Table(Table { rows: vec![vec!["Region".into(), "Sales".into()], vec!["North".into(), "10".into()]], header: true }), vec![]),
            Block::paragraph("The end."),
        ],
        modified_unix: 0,
    }
}

fn texts(doc: &Document) -> Vec<String> {
    doc.blocks.iter().map(Block::text).collect()
}

#[test]
fn what_the_writer_makes_the_reader_reads_back() {
    let file = write(&written()).unwrap();
    let read = read(&file, &STANDARD).unwrap();
    let doc = &read.document;
    assert_eq!(doc.title, "Quarterly review");
    let kinds: Vec<&Kind> = doc.blocks.iter().map(|b| &b.kind).collect();
    assert_eq!(kinds[0], &Kind::Heading(1));
    assert_eq!(doc.blocks[0].text(), "Quarterly review");
    assert_eq!(doc.blocks[1].text(), "Some bold, loud, the wiki and red");
    assert!(doc.blocks[1].runs.iter().any(|r| r.bold && r.text == "bold"));
    assert!(doc.blocks[1].runs.iter().any(|r| r.italic && r.underline && r.text == "loud"));
    assert!(doc.blocks[1].runs.iter().any(|r| r.link.as_deref() == Some("https://example.org/wiki") && r.text == "the wiki"));
    assert!(doc.blocks[1].runs.iter().any(|r| r.color == Some([204, 0, 0]) && r.text == "red"));
    assert_eq!(doc.blocks[2].kind, Kind::Heading(2));
    assert_eq!(doc.blocks[2].align, Align::Center);
    let list: Vec<(&Kind, String)> = doc.blocks[3..9].iter().map(|b| (&b.kind, b.text())).collect();
    assert_eq!(
        list,
        vec![
            (&Kind::Bullet(0), "first".to_string()),
            (&Kind::Bullet(1), "nested".to_string()),
            (&Kind::Numbered(0), "one".to_string()),
            (&Kind::Numbered(0), "two".to_string()),
            (&Kind::Paragraph, "between".to_string()),
            (&Kind::Numbered(0), "again one".to_string()),
        ]
    );
    assert!(doc.blocks.iter().any(|b| matches!(&b.kind, Kind::Image { alt, .. } if alt == "a tiny picture")));
    assert_eq!(doc.images.len(), 1);
    assert!(doc.blocks.iter().any(|b| b.kind == Kind::PageBreak));
    assert!(doc.blocks.iter().any(|b| b.kind == Kind::Rule));
    let table = doc.blocks.iter().find_map(|b| if let Kind::Table(t) = &b.kind { Some(t) } else { None }).expect("the table");
    assert_eq!(table.rows, vec![vec!["Region", "Sales"], vec!["North", "10"]]);
    assert_eq!(texts(doc).last().map(String::as_str), Some("The end."));
}

#[test]
fn a_file_that_is_no_word_package_is_refused_with_a_reason() {
    assert_eq!(read(b"", &STANDARD).unwrap_err(), Refusal::Empty);
    assert_eq!(read(b"plain text", &STANDARD).unwrap_err(), Refusal::NotAZip);
    let sheet = {
        use std::io::Write as _;
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("xl/workbook.xml", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(b"<workbook/>").unwrap();
        zip.finish().unwrap().into_inner()
    };
    assert_eq!(read(&sheet, &STANDARD).unwrap_err(), Refusal::WrongKind { found: PackageKind::Xlsx });
}

#[test]
fn the_report_counts_what_the_model_does_not_hold() {
    let file = write(&written()).unwrap();
    let read = read(&file, &STANDARD).unwrap();
    assert_eq!(read.report.count(report::Feature::Pictures), 1, "the picture is counted until the app says it keeps pictures");
    assert!(read.report.dropped.iter().all(|d| d.feature == report::Feature::Pictures));
}

#[test]
fn the_font_and_size_of_the_body_are_not_repeated_in_every_run() {
    let mut doc = written();
    doc.blocks.push(Block::new(Kind::Paragraph, vec![Run { half_points: 40, family: Some("Georgia".into()), ..run("large and serif") }]));
    let file = write(&doc).unwrap();
    let doc = read(&file, &STANDARD).unwrap().document;
    let plain = &doc.blocks[1].runs[0];
    assert_eq!((plain.family.as_deref(), plain.half_points), (None, 0), "the body is the editor's own");
    let last = doc.blocks.last().unwrap();
    assert_eq!((last.runs[0].family.as_deref(), last.runs[0].half_points), (Some("Georgia"), 40));
}

/// A deterministic stream of numbers (xorshift): the same flips on every run.
fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

#[test]
fn flipped_and_cut_files_never_panic() {
    let file = write(&written()).unwrap();
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let (mut read_ok, mut refused) = (0, 0);
    for round in 0..400_usize {
        let mut bytes = file.clone();
        for _ in 0..=(round % 5) {
            let at = usize::try_from(next(&mut seed) % bytes.len() as u64).unwrap_or(0);
            bytes[at] ^= 1 << (next(&mut seed) % 8);
        }
        if round % 7 == 0 {
            let to = usize::try_from(next(&mut seed) % bytes.len() as u64).unwrap_or(0);
            bytes.truncate(to);
        }
        // `read` turns a panic of the reader into this refusal where the build unwinds: here it is a failure
        match read(&bytes, &STANDARD) {
            Ok(_) => read_ok += 1,
            Err(Refusal::Unreadable(why)) if why.contains("stopped on this file") => panic!("the reader panicked on round {round}"),
            Err(_) => refused += 1,
        }
    }
    assert!(read_ok > 0 && refused > 0, "some flips are harmless and some are refused: {read_ok} read, {refused} refused");
}

#[test]
fn a_file_with_more_blocks_than_fit_is_cut_and_says_how_many() {
    let blocks: Vec<Block> = (0..MAX_BLOCKS + 25).map(|i| Block::new(Kind::Paragraph, vec![run(&format!("paragraph {i}"))])).collect();
    let bytes = write(&Document { blocks, ..Document::default() }).unwrap();
    let read = read(&bytes, &STANDARD).unwrap();
    assert_eq!(read.document.blocks.len(), MAX_BLOCKS);
    assert_eq!(read.blocks_cut, 25);
    assert_eq!(read.document.blocks.last().unwrap().text(), format!("paragraph {}", MAX_BLOCKS - 1));
}

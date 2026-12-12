use std::io::Cursor;

use super::*;
use crate::{
    docx::{write, Block, Document, Image, ImageFormat, Run, Table},
    package::{self, Kind as PackageKind, STANDARD},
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

fn paragraph(i: usize) -> Block {
    if i % 7 == 3 {
        let runs = vec![run("Some "), Run { bold: true, ..run("bold") }, run(" and "), Run { italic: true, ..run("italic") }, run(&format!(" words in paragraph {i}."))];
        return Block::new(Kind::Paragraph, runs);
    }
    Block::paragraph(&format!("Paragraph {i}: the quick brown fox jumps over the lazy dog. It rests under a tree. Then it runs again."))
}

/// A document of `count` paragraphs with a heading of level 1 before every 200th and one of level 2 before every other 50th.
fn long(count: usize) -> Document {
    let mut blocks = Vec::new();
    for i in 0..count {
        if i.is_multiple_of(200) {
            blocks.push(Block::new(Kind::Heading(1), vec![run(&format!("Chapter {}", i / 200 + 1))]));
        } else if i.is_multiple_of(50) {
            blocks.push(Block::new(Kind::Heading(2), vec![run(&format!("Section {i}"))]));
        }
        blocks.push(paragraph(i));
    }
    Document { title: "A long file".into(), blocks, ..Document::default() }
}

fn plain_paragraphs(count: usize) -> Document {
    Document { blocks: (0..count).map(|i| Block::paragraph(&format!("Paragraph {i}"))).collect(), ..Document::default() }
}

fn part_size(file: &[u8], name: &str) -> u64 {
    package::open(file, &STANDARD).unwrap().entries.iter().find(|e| e.name == name).map(|e| e.bytes).unwrap()
}

#[test]
fn the_first_page_of_a_big_file_is_read_without_the_rest() {
    let file = write(&long(5_000)).unwrap();
    let full = docx_read::read(&file, &STANDARD).unwrap();
    let peek = first_page(&file, &STANDARD, 60).unwrap();
    assert!(peek.more);
    let blocks = &peek.read.document.blocks;
    assert_eq!(blocks.len(), 60);
    assert_eq!(blocks.as_slice(), &full.document.blocks[..60]);
    assert_eq!(peek.read.document.title, full.document.title);
    let inflated = part_size(&file, "word/document.xml");
    assert!(peek.bytes_read >= 1_000, "something was read: {}", peek.bytes_read);
    assert!(peek.bytes_read <= 128 << 10, "{} bytes read for 60 blocks", peek.bytes_read);
    assert!(peek.bytes_read * 5 < inflated, "{} of {inflated} bytes read", peek.bytes_read);
}

#[test]
fn every_wish_gives_the_first_blocks_of_the_full_read() {
    let file = write(&long(300)).unwrap();
    let full = docx_read::read(&file, &STANDARD).unwrap();
    for want in [1, 2, 3, 10, 49, 50, 51, 52, 100, 201, 202] {
        let peek = first_page(&file, &STANDARD, want).unwrap();
        let blocks = &peek.read.document.blocks;
        assert_eq!(blocks.len(), want, "the blocks of a wish of {want}");
        assert_eq!(blocks.as_slice(), &full.document.blocks[..want], "the wish of {want}");
        assert!(peek.more);
    }
    // a wish of nothing is a wish of one block
    assert_eq!(first_page(&file, &STANDARD, 0).unwrap().read.document.blocks.len(), 1);
}

#[test]
fn a_file_with_fewer_blocks_than_wished_is_read_whole() {
    let doc = long(10);
    let file = write(&doc).unwrap();
    let full = docx_read::read(&file, &STANDARD).unwrap();
    let peek = first_page(&file, &STANDARD, 60).unwrap();
    assert!(!peek.more);
    assert_eq!(peek.read.document, full.document);
    assert_eq!(peek.read.blocks_cut, 0);
    assert!(peek.bytes_read > 0);
}

#[test]
fn a_file_with_exactly_the_wished_blocks_has_no_more() {
    let file = write(&plain_paragraphs(60)).unwrap();
    let full = docx_read::read(&file, &STANDARD).unwrap();
    let exact = first_page(&file, &STANDARD, 60).unwrap();
    assert!(!exact.more);
    assert_eq!(exact.read.document.blocks, full.document.blocks);
    let one_less = first_page(&file, &STANDARD, 59).unwrap();
    assert!(one_less.more);
    assert_eq!(one_less.read.document.blocks.len(), 59);
}

#[test]
fn a_table_is_never_cut_in_half() {
    let table = Table { rows: (0..6).map(|r| vec![format!("row {r} a"), format!("row {r} b"), format!("row {r} c")]).collect(), header: true };
    let mut blocks: Vec<Block> = (0..40).map(|i| Block::paragraph(&format!("before {i}"))).collect();
    blocks.push(Block::new(Kind::Table(table), Vec::new()));
    blocks.extend((0..40).map(|i| Block::paragraph(&format!("after {i}"))));
    let file = write(&Document { blocks, ..Document::default() }).unwrap();
    let full = docx_read::read(&file, &STANDARD).unwrap();
    let Kind::Table(whole) = &full.document.blocks[40].kind else {
        panic!("the table is block 41 of the full read");
    };
    assert_eq!(whole.rows.len(), 6);
    for want in 38..=44 {
        let peek = first_page(&file, &STANDARD, want).unwrap();
        let read = &peek.read.document.blocks;
        assert_eq!(read.len(), want);
        assert_eq!(read.as_slice(), &full.document.blocks[..want], "the wish of {want}");
        let seen: Vec<&Table> = read.iter().filter_map(|b| if let Kind::Table(t) = &b.kind { Some(t) } else { None }).collect();
        if want > 40 {
            assert_eq!(seen, vec![whole], "the table is whole in a wish of {want}");
        } else {
            assert!(seen.is_empty(), "no table before block 41, wish {want}");
        }
    }
}

#[test]
fn headings_come_out_as_an_outline() {
    let file = write(&long(5_000)).unwrap();
    let full = docx_read::read(&file, &STANDARD).unwrap();
    let peek = first_page(&file, &STANDARD, 260).unwrap();
    let found = outline(&peek.read);
    let expected: Vec<(u8, String)> = vec![
        (1, "Chapter 1".into()),
        (2, "Section 50".into()),
        (2, "Section 100".into()),
        (2, "Section 150".into()),
        (1, "Chapter 2".into()),
    ];
    assert_eq!(&found[..expected.len()], expected.as_slice());
    let all = outline(&full);
    assert!(all.len() > found.len());
    assert_eq!(&all[..found.len()], found.as_slice());
}

#[test]
fn pictures_and_big_parts_are_left_out_of_the_package_but_the_text_stays() {
    let doc = Document {
        images: vec![Image { bytes: tiny_png(), format: ImageFormat::Png }],
        blocks: vec![
            Block::paragraph("before"),
            Block::new(Kind::Image { index: 0, alt: "a tiny picture".into(), width_px: 2, height_px: 1 }, Vec::new()),
            Block::paragraph("after"),
        ],
        ..Document::default()
    };
    let file = write(&doc).unwrap();
    assert!(package::open(&file, &STANDARD).unwrap().has("word/media/image1.png"));
    let cut = cut_package(&file, &STANDARD, 10, EASY_PART_BYTES).unwrap();
    let package = package::open(&cut.zip, &STANDARD).unwrap();
    assert_eq!(package.kind(), PackageKind::Docx);
    for kept in ["[Content_Types].xml", "_rels/.rels", "word/document.xml", "word/_rels/document.xml.rels", "word/styles.xml", "word/numbering.xml", "word/settings.xml"] {
        assert!(package.has(kept), "{kept}");
    }
    assert!(!package.has("word/media/image1.png"));
    let peek = first_page(&file, &STANDARD, 10).unwrap();
    let texts: Vec<String> = peek.read.document.blocks.iter().filter(|b| b.kind == Kind::Paragraph).map(Block::text).collect();
    assert_eq!(texts, vec!["before".to_string(), "after".to_string()]);
    assert!(!peek.more);
}

#[test]
fn the_package_of_a_cut_is_well_formed_and_closed() {
    let file = write(&long(400)).unwrap();
    let cut = cut_package(&file, &STANDARD, 25, EASY_PART_BYTES).unwrap();
    assert!(cut.more);
    let text = String::from_utf8(package::read_part(&cut.zip, "word/document.xml", 1 << 24).unwrap()).unwrap();
    assert!(text.ends_with("</w:p></w:body></w:document>"), "{}", &text[text.len().saturating_sub(80)..]);
    assert!(!text.contains("sectPr"), "the section of the end is not in the first page");
    let doc = roxmltree::Document::parse(&text).unwrap();
    let body = doc.root_element().children().find(|n| n.has_tag_name("body")).unwrap();
    assert_eq!(body.children().filter(roxmltree::Node::is_element).count(), 25);
    // everything that is small is there, and in the file it came from
    let original = package::open(&file, &STANDARD).unwrap();
    let kept = package::open(&cut.zip, &STANDARD).unwrap();
    assert_eq!(kept.entries.len(), original.entries.len());
}

#[test]
fn a_cap_that_holds_no_block_is_a_refusal_and_one_that_holds_some_is_a_cut() {
    let big = Table { rows: (0..300).map(|r| vec![format!("row {r}"), "cell".to_string(), "cell".to_string()]).collect(), header: false };
    let doc = Document { blocks: vec![Block::new(Kind::Table(big), Vec::new()), Block::paragraph("after")], ..Document::default() };
    let file = write(&doc).unwrap();
    let refused = cut_package(&file, &STANDARD, 5, 4096).err();
    assert_eq!(refused, Some(Refusal::PartTooLarge { name: "word/document.xml".into(), max: 4096 }));

    let file = write(&long(400)).unwrap();
    let cut = cut_package(&file, &STANDARD, 1_000, 8192).unwrap();
    assert!(cut.more, "the cap ended the read before the end of the part");
    assert_eq!(cut.bytes_read, 8192);
    let read = docx_read::read(&cut.zip, &STANDARD).unwrap();
    assert!(read.document.blocks.len() > 10, "{} blocks", read.document.blocks.len());
}

#[test]
fn files_that_are_no_word_files_are_refused_with_a_reason() {
    assert_eq!(first_page(b"", &STANDARD, 10).unwrap_err(), Refusal::Empty);
    assert_eq!(first_page(b"plain text", &STANDARD, 10).unwrap_err(), Refusal::NotAZip);
    let file = write(&plain_paragraphs(3)).unwrap();
    let tight = Limits { max_file_bytes: 100, ..STANDARD };
    assert!(matches!(first_page(&file, &tight, 10).unwrap_err(), Refusal::FileTooLarge { max: 100, .. }));
    let sheet = {
        use std::io::Write as _;
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("xl/workbook.xml", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(b"<workbook/>").unwrap();
        zip.finish().unwrap().into_inner()
    };
    assert_eq!(first_page(&sheet, &STANDARD, 10).unwrap_err(), Refusal::WrongKind { found: PackageKind::Xlsx });
}

/// The scan of a hand-written body: a content control that holds blocks, an empty paragraph, a table and a paragraph after.
const NESTED: &str = "<?xml version=\"1.0\"?><w:document xmlns:w=\"urn:w\"><w:body><w:sdt><w:sdtPr><w:alias w:val=\"x\"/></w:sdtPr><w:sdtContent>\
    <w:p><w:r><w:t>one caf\u{e9}</w:t></w:r></w:p><w:p/><w:tbl><w:tr><w:tc><w:p>cell</w:p></w:tc></w:tr></w:tbl></w:sdtContent></w:sdt>\
    <w:p>four</w:p><w:sectPr><w:pgSz w:w=\"1\"/></w:sectPr></w:body></w:document>";

fn scanned(text: &str, want: usize) -> Scan {
    let mut scan = Scan::new(want);
    scan.advance(text.as_bytes()).unwrap();
    scan
}

#[test]
fn blocks_in_a_content_control_count_and_the_cut_closes_the_control() {
    let scan = scanned(NESTED, 3);
    assert_eq!(scan.blocks, 3, "a paragraph, an empty paragraph and a table, all in the control");
    assert_eq!(scan.more, Some(true), "a paragraph follows the control");
    assert_eq!(scan.closers, "</w:sdtContent></w:sdt></w:body></w:document>");
    let cut = String::from_utf8(scan.cut_text(NESTED.as_bytes())).unwrap();
    let doc = roxmltree::Document::parse(&cut).unwrap();
    assert_eq!(doc.descendants().filter(|n| n.has_tag_name("tbl")).count(), 1);
    assert!(!cut.contains("four") && !cut.contains("sectPr"));

    let two = scanned(NESTED, 2);
    assert_eq!(two.blocks, 2);
    let cut = String::from_utf8(two.cut_text(NESTED.as_bytes())).unwrap();
    assert!(roxmltree::Document::parse(&cut).is_ok());
    assert!(!cut.contains("tbl"));
}

#[test]
fn the_end_of_the_body_says_there_is_nothing_more() {
    let all = scanned(NESTED, 4);
    assert_eq!((all.blocks, all.more), (4, Some(false)));
    let short = scanned(NESTED, 10);
    assert_eq!((short.blocks, short.more), (4, None), "the part ended before the wish: the reader decides");
}

#[test]
fn the_scan_gives_the_same_answer_however_the_bytes_arrive() {
    let bytes = NESTED.as_bytes();
    for want in [1, 3, 4, 9] {
        let whole = scanned(NESTED, want);
        for split in 0..=bytes.len() {
            let mut scan = Scan::new(want);
            scan.advance(&bytes[..split]).unwrap();
            scan.advance(bytes).unwrap();
            assert_eq!((scan.blocks, scan.cut, scan.more, &scan.closers), (whole.blocks, whole.cut, whole.more, &whole.closers), "split at {split}, wish {want}");
        }
    }
}

#[test]
fn bytes_that_are_no_text_end_the_scan_where_they_start() {
    let mut raw = b"<w:document><w:body><w:p>ok</w:p>".to_vec();
    raw.extend_from_slice(&[0xFF, 0xFE]);
    raw.extend_from_slice(b"<w:p>never seen</w:p>");
    let mut scan = Scan::new(5);
    scan.advance(&raw).unwrap();
    assert!(scan.bad);
    assert_eq!(scan.blocks, 1);
    assert_eq!(scan.more, None);
    let cut = scan.cut_text(&raw);
    assert_eq!(String::from_utf8(cut).unwrap(), "<w:document><w:body><w:p>ok</w:p></w:body></w:document>");
}

#[test]
fn elements_nested_without_end_are_refused_and_never_panic() {
    let mut text = String::from("<w:document><w:body>");
    for _ in 0..(MAX_DEPTH + 50) {
        text.push_str("<w:x>");
    }
    let mut scan = Scan::new(3);
    assert!(matches!(scan.advance(text.as_bytes()), Err(Refusal::Unreadable(_))));
    // closing tags that match nothing are ignored
    let stray = scanned("<w:document><w:body></w:p></w:q></w:p><w:p/></w:body></w:document>", 1);
    assert_eq!(stray.blocks, 1);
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
    let file = write(&long(300)).unwrap();
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let (mut read_ok, mut refused) = (0, 0);
    for round in 0..400_usize {
        let mut bytes = file.clone();
        for _ in 0..=(round % 5) {
            let at = usize::try_from(next(&mut seed) % bytes.len() as u64).unwrap_or(0);
            bytes[at] ^= 1 << (next(&mut seed) % 8);
        }
        if round.is_multiple_of(7) {
            let to = usize::try_from(next(&mut seed) % bytes.len() as u64).unwrap_or(0);
            bytes.truncate(to);
        }
        // `read` turns a panic of the reader into this refusal where the build unwinds: here it is a failure
        match first_page(&bytes, &STANDARD, 20) {
            Ok(_) => read_ok += 1,
            Err(Refusal::Unreadable(why)) if why.contains("stopped on this file") => panic!("the reader panicked on round {round}"),
            Err(_) => refused += 1,
        }
    }
    assert!(read_ok > 0 && refused > 0, "some flips are harmless and some are refused: {read_ok} read, {refused} refused");
}

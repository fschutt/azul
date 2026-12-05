use super::*;
use crate::package::{open, read_part, Kind as PackageKind, Limits};

/// A 2 x 1 PNG header: the signature, the IHDR length and type, then width 2 and height 1 (the rest is not read).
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

fn sample() -> Document {
    let bold = Run { bold: true, ..run("bold") };
    let linked = Run { link: Some("https://example.org/a?b=1&c=2".to_string()), ..run("the wiki") };
    let code = Run { code: true, ..run("x = 1") };
    let colored = Run { color: Some([204, 0, 0]), highlight: Some([255, 255, 0]), family: Some("EB Garamond".to_string()), half_points: 28, underline: true, strike: true, italic: true, ..run("loud") };
    Document {
        title: "Quarterly <review> & \"notes\"".to_string(),
        modified_unix: 1_765_000_000,
        images: vec![Image { bytes: tiny_png(), format: ImageFormat::Png }],
        blocks: vec![
            Block::new(Kind::Heading(1), vec![run("Quarterly review")]),
            Block::new(Kind::Paragraph, vec![run("A paragraph with "), bold, run(", "), linked, run(" and "), code, run(" and "), colored]),
            Block { align: Align::Center, ..Block::new(Kind::Heading(3), vec![run("Centered")]) },
            Block::new(Kind::Bullet(0), vec![run("first")]),
            Block::new(Kind::Bullet(1), vec![run("nested")]),
            Block::new(Kind::Numbered(0), vec![run("one")]),
            Block::new(Kind::Numbered(0), vec![run("two")]),
            Block::paragraph("between"),
            Block::new(Kind::Numbered(0), vec![run("again one")]),
            Block::new(Kind::Check { indent: 0, checked: true }, vec![run("done")]),
            Block::new(Kind::Check { indent: 0, checked: false }, vec![run("open")]),
            Block { quote_depth: 1, ..Block::paragraph("a quote") },
            Block::new(Kind::Code, vec![run("let a = 1;\n\tlet b = 2;")]),
            Block::new(Kind::Rule, vec![]),
            Block::new(Kind::Image { index: 0, alt: "a tiny \"picture\"".to_string(), width_px: 2, height_px: 1 }, vec![]),
            Block::new(Kind::PageBreak, vec![]),
            Block::new(Kind::Table(Table { rows: vec![vec!["Region".into(), "Sales".into()], vec!["North".into(), "10".into()], vec!["South".into()]], header: true }), vec![]),
        ],
    }
}

fn part(file: &[u8], name: &str) -> String {
    String::from_utf8(read_part(file, name, 1 << 24).unwrap_or_else(|| panic!("no part {name}"))).unwrap()
}

#[test]
fn the_written_file_is_a_package_of_well_formed_parts() {
    let file = write(&sample()).unwrap();
    let package = open(&file, &Limits::STANDARD).unwrap();
    assert_eq!(package.kind(), PackageKind::Docx);
    assert!(package.has("[Content_Types].xml") && package.has("word/media/image1.png"));
    for entry in &package.entries {
        if entry.name.ends_with(".xml") || entry.name.ends_with(".rels") {
            let text = part(&file, &entry.name);
            roxmltree::Document::parse(&text).unwrap_or_else(|e| panic!("{} is no XML: {e}", entry.name));
        }
    }
}

#[test]
fn the_body_carries_every_block_in_the_schema_order() {
    let file = write(&sample()).unwrap();
    let body = part(&file, "word/document.xml");
    assert!(body.contains("<w:pStyle w:val=\"Heading1\"/>"));
    assert!(body.contains("<w:pStyle w:val=\"Heading3\"/></w:pPr>") || body.contains("<w:pStyle w:val=\"Heading3\"/><w:jc w:val=\"center\"/>"), "{body}");
    assert!(body.contains("<w:jc w:val=\"center\"/>"));
    assert!(body.contains("<w:rStyle w:val=\"CodeChar\"/>") && body.contains("<w:rStyle w:val=\"Hyperlink\"/>"));
    assert!(body.contains("<w:color w:val=\"CC0000\"/><w:sz w:val=\"28\"/><w:szCs w:val=\"28\"/><w:u w:val=\"single\"/><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"FFFF00\"/>"));
    assert!(body.contains("<w:rFonts w:ascii=\"EB Garamond\" w:hAnsi=\"EB Garamond\" w:cs=\"EB Garamond\"/><w:i/><w:iCs/><w:strike/>"));
    assert!(body.contains("<w:br w:type=\"page\"/>"));
    assert!(body.contains("<w:tblHeader/>"));
    assert!(body.contains("<w:br/><w:tab/>"), "a line break and a tab inside the code run");
    assert!(body.contains("descr=\"a tiny &quot;picture&quot;\""));
    assert!(body.contains("<wp:extent cx=\"19050\" cy=\"9525\"/>"), "2 x 1 pixels at 96 dpi");
    // the section is the last child of the body, and a table is followed by a paragraph
    assert!(body.ends_with("</w:sectPr></w:body></w:document>"));
    assert!(body.contains("</w:tbl><w:p/><w:sectPr>"));
}

#[test]
fn every_numbered_list_restarts_and_every_list_item_names_its_numbering() {
    let file = write(&sample()).unwrap();
    let body = part(&file, "word/document.xml");
    let numbering = part(&file, "word/numbering.xml");
    // bullets 1, open check 2, checked check 3, the first numbered list 4, the second after the paragraph 5
    assert!(body.contains("<w:numId w:val=\"1\"/>") && body.contains("<w:numId w:val=\"2\"/>") && body.contains("<w:numId w:val=\"3\"/>"));
    assert_eq!(body.matches("<w:numId w:val=\"4\"/>").count(), 2);
    assert_eq!(body.matches("<w:numId w:val=\"5\"/>").count(), 1);
    assert!(numbering.contains("<w:num w:numId=\"4\">") && numbering.contains("<w:num w:numId=\"5\">") && !numbering.contains("<w:num w:numId=\"6\">"));
    assert!(body.contains("<w:ilvl w:val=\"1\"/><w:numId w:val=\"1\"/>"), "the nested bullet is on level 1");
}

#[test]
fn text_is_escaped_and_the_characters_xml_forbids_are_dropped() {
    let doc = Document { blocks: vec![Block::paragraph("a < b && \"c\" > d \u{0}\u{1}\u{b}\u{fffe}ok")], title: "t".into(), ..Document::default() };
    let file = write(&doc).unwrap();
    let body = part(&file, "word/document.xml");
    assert!(body.contains("a &lt; b &amp;&amp; &quot;c&quot; &gt; d ok"), "{body}");
    roxmltree::Document::parse(&body).unwrap();
    let core = part(&write(&sample()).unwrap(), "docProps/core.xml");
    assert!(core.contains("<dc:title>Quarterly &lt;review&gt; &amp; &quot;notes&quot;</dc:title>"));
    assert!(core.contains("2025-12-06T05:46:40Z"));
}

#[test]
fn links_are_external_relationships_once_each_and_pictures_are_media() {
    let file = write(&sample()).unwrap();
    let rels = part(&file, "word/_rels/document.xml.rels");
    assert_eq!(rels.matches("TargetMode=\"External\"").count(), 1);
    assert!(rels.contains("Target=\"https://example.org/a?b=1&amp;c=2\""));
    assert!(rels.contains("Id=\"rId100\"") && rels.contains("Target=\"media/image1.png\""));
    let types = part(&file, "[Content_Types].xml");
    assert!(types.contains("Extension=\"png\"") && !types.contains("Extension=\"jpeg\""));
}

#[test]
fn an_empty_document_and_a_missing_picture_still_make_a_file() {
    let file = write(&Document::default()).unwrap();
    assert!(part(&file, "word/document.xml").contains("<w:p/><w:sectPr>"));
    let doc = Document { blocks: vec![Block::new(Kind::Image { index: 7, alt: "gone".into(), width_px: 1, height_px: 1 }, vec![])], ..Document::default() };
    let body = part(&write(&doc).unwrap(), "word/document.xml");
    assert!(body.contains("<w:t xml:space=\"preserve\">gone</w:t>"), "the alternative text takes the place of a picture that is not there");
}

#[test]
fn a_large_picture_is_scaled_to_the_text_width() {
    assert_eq!(picture_emu(2, 1), (19_050, 9_525));
    let (w, h) = picture_emu(4000, 2000);
    assert_eq!(w, TEXT_W_EMU);
    assert_eq!(h, TEXT_W_EMU / 2);
    assert_eq!(picture_emu(0, 0), (9_525, 9_525));
}

#[test]
fn the_picture_formats_are_recognised_by_their_bytes() {
    assert_eq!(sniff_image(&tiny_png()), Some((ImageFormat::Png, 2, 1)));
    let mut gif = b"GIF89a".to_vec();
    gif.extend_from_slice(&[3, 0, 5, 0, 0, 0]);
    assert_eq!(sniff_image(&gif), Some((ImageFormat::Gif, 3, 5)));
    // a JPEG: SOI, an APP0 segment of 16 bytes, then a baseline frame of height 7 and width 9
    let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16];
    jpeg.extend_from_slice(&[0; 14]);
    jpeg.extend_from_slice(&[0xFF, 0xC0, 0, 17, 8, 0, 7, 0, 9, 3]);
    jpeg.extend_from_slice(&[0; 12]);
    assert_eq!(sniff_image(&jpeg), Some((ImageFormat::Jpeg, 9, 7)));
    assert_eq!(sniff_image(b"BM......"), None);
    assert_eq!(sniff_image(&[]), None);
    assert_eq!(sniff_image(&[0xFF, 0xD8]), None);
}

#[test]
fn the_date_is_written_in_the_form_word_reads() {
    assert_eq!(w3cdtf(0), "1970-01-01T00:00:00Z");
    assert_eq!(w3cdtf(951_782_400), "2000-02-29T00:00:00Z");
    assert_eq!(w3cdtf(1_800_000_000), "2027-01-15T08:00:00Z");
}

#[test]
fn runs_with_the_same_look_can_be_told() {
    let a = Run { bold: true, ..run("a") };
    assert!(a.same_look(&Run { bold: true, ..run("b") }));
    assert!(!a.same_look(&run("a")));
    assert_eq!(Block::paragraph("x y").text(), "x y");
}

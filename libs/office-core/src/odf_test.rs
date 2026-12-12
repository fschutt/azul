use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use super::*;
use crate::package::STANDARD;

/// The namespaces every OpenDocument part declares.
pub(crate) const NAMESPACES: &str = concat!(
    r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" "#,
    r#"xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" "#,
    r#"xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" "#,
    r#"xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" "#,
    r#"xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" "#,
    r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" "#,
    r#"xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" "#,
    r#"xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0" "#,
    r#"xmlns:xlink="http://www.w3.org/1999/xlink" "#,
    r#"xmlns:dc="http://purl.org/dc/elements/1.1/" "#,
    r#"xmlns:meta="urn:oasis:names:tc:opendocument:xmlns:meta:1.0""#,
);

/// A 2 x 1 PNG header (the rest is not read).
pub(crate) fn tiny_png() -> Vec<u8> {
    let mut b = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
    b.extend_from_slice(&2u32.to_be_bytes());
    b.extend_from_slice(&1u32.to_be_bytes());
    b.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    b
}

/// An OpenDocument zip: the `mimetype` first and stored, as the standard says, then the parts.
pub(crate) fn odf_zip(mimetype: &str, parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("mimetype", SimpleFileOptions::default().compression_method(CompressionMethod::Stored)).unwrap();
    zip.write_all(mimetype.as_bytes()).unwrap();
    for (name, bytes) in parts {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn lengths_are_read_in_every_unit_the_files_use() {
    assert_eq!(emu("1in"), Some(914_400));
    assert_eq!(emu("2.54cm"), Some(914_400));
    assert_eq!(emu("25.4mm"), Some(914_400));
    assert_eq!(emu("72pt"), Some(914_400));
    assert_eq!(emu("96px"), Some(914_400));
    assert_eq!(emu(" 1pc "), Some(152_400));
    assert_eq!(emu("-1cm"), Some(-360_000));
    assert_eq!(emu("50%"), None);
    assert_eq!(emu("cm"), None);
    assert_eq!(emu("1em"), None);
    assert_eq!(emu("1e99cm"), None);
}

#[test]
fn colours_are_six_hex_digits() {
    assert_eq!(color("#ff8000"), Some([255, 128, 0]));
    assert_eq!(color("#FF8000"), Some([255, 128, 0]));
    assert_eq!(color("transparent"), None);
    assert_eq!(color("#fff"), None);
    assert_eq!(color("#ggg000"), None);
    assert_eq!(color("#é00000"), None);
}

#[test]
fn the_kind_of_a_file_is_its_mimetype() {
    assert_eq!(kind(&odf_zip("application/vnd.oasis.opendocument.text", &[])), Some(Kind::Text));
    assert_eq!(kind(&odf_zip("application/vnd.oasis.opendocument.text-template", &[])), Some(Kind::Text));
    assert_eq!(kind(&odf_zip("application/vnd.oasis.opendocument.presentation", &[])), Some(Kind::Presentation));
    assert_eq!(kind(&odf_zip("application/vnd.oasis.opendocument.spreadsheet", &[])), None);
    assert_eq!(kind(&odf_zip("text/plain", &[])), None);
    assert_eq!(kind(b"not a zip"), None);
}

#[test]
fn a_style_says_what_its_parents_say_and_what_it_changes() {
    let xml = format!(
        r##"<office:document-styles {NAMESPACES}>
  <office:styles>
    <style:default-style style:family="paragraph"><style:text-properties fo:font-size="12pt" style:font-name="Serif"/></style:default-style>
    <style:style style:name="Standard" style:family="paragraph"/>
    <style:style style:name="Heading_20_1" style:display-name="Heading 1" style:family="paragraph" style:parent-style-name="Standard">
      <style:text-properties fo:font-weight="bold" fo:font-size="20pt" fo:color="#336699"/>
      <style:paragraph-properties fo:text-align="center" fo:break-before="page"/>
    </style:style>
    <style:style style:name="Mine" style:family="paragraph" style:parent-style-name="Heading_20_1">
      <style:text-properties fo:font-weight="normal" fo:font-style="italic" style:text-underline-style="solid"/>
    </style:style>
    <text:list-style style:name="L1">
      <text:list-level-style-bullet text:level="1"/>
      <text:list-level-style-number text:level="2"/>
    </text:list-style>
  </office:styles>
</office:document-styles>"##
    );
    let document = parse(&xml, "styles.xml").expect("parses");
    let styles = Styles::read(&[&document]);
    let heading = styles.props("paragraph", "Heading_20_1");
    assert_eq!((heading.bold, heading.half_points, heading.color, heading.align, heading.page_break), (Some(true), Some(40), Some([0x33, 0x66, 0x99]), Some(1), Some(true)));
    assert_eq!(heading.family.as_deref(), Some("Serif"), "the default of the family is under everything");
    let mine = styles.props("paragraph", "Mine");
    assert_eq!((mine.bold, mine.italic, mine.underline, mine.half_points, mine.align), (Some(false), Some(true), Some(true), Some(40), Some(1)));
    assert!(styles.called("paragraph", "Mine", &["heading 1"]), "a style is called what its parent is called");
    assert!(!styles.called("paragraph", "Standard", &["heading 1"]));
    assert_eq!(styles.list_level("L1", 0), Some(ListLevel { level: 1, numbered: false }));
    assert_eq!(styles.list_level("L1", 1), Some(ListLevel { level: 2, numbered: true }));
    assert_eq!(styles.list_level("L1", 2), None);
    assert_eq!(styles.list_level("nothing", 0), None);
}

#[test]
fn a_loop_of_parents_ends() {
    let xml = format!(
        r#"<office:document-styles {NAMESPACES}><office:styles>
        <style:style style:name="A" style:family="paragraph" style:parent-style-name="B"/>
        <style:style style:name="B" style:family="paragraph" style:parent-style-name="A"/>
        </office:styles></office:document-styles>"#
    );
    let document = parse(&xml, "styles.xml").expect("parses");
    let styles = Styles::read(&[&document]);
    assert!(styles.chain("paragraph", "A").len() <= 24);
    assert_eq!(styles.props("paragraph", "A"), Props::default());
}

#[test]
fn xml_with_a_dtd_or_too_many_elements_is_refused() {
    let bomb = r#"<?xml version="1.0"?><!DOCTYPE x [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;">]><x>&b;</x>"#;
    assert!(matches!(parse(bomb, "content.xml"), Err(Refusal::Unreadable(_))));
    assert!(parse("<a><b/></a>", "content.xml").is_ok());
    assert!(matches!(parse("<a><b></a>", "content.xml"), Err(Refusal::Unreadable(_))));
}

#[test]
fn elements_nested_deeper_than_any_file_are_refused_before_the_parser_sees_them() {
    let nest = |depth: usize| format!("<a>{}x{}</a>", "<b>".repeat(depth), "</b>".repeat(depth));
    assert!(parse(&nest(100), "content.xml").is_ok());
    assert!(matches!(parse(&nest(200), "content.xml"), Err(Refusal::Unreadable(m)) if m.contains("nested")));
    // a hundred thousand levels would end the process in the parser itself
    assert!(matches!(parse(&nest(100_000), "content.xml"), Err(Refusal::Unreadable(_))));
    // what is no element is not counted: comments, CDATA, processing instructions, quoted attributes, empty elements
    let quiet = format!(
        "<a>{}{}{}{}</a>",
        "<!-- <b><b><b> -->".repeat(300),
        "<![CDATA[ <b><b><b> ]]>".repeat(300),
        "<?pi <b> ?>".repeat(300),
        r#"<c d="e>e>" f='>' />"#.repeat(300)
    );
    assert!(parse(&quiet, "content.xml").is_ok());
    // a close tag without an open one does not wrap the count round
    assert!(!nesting_over(&"</b>".repeat(500), 128));
    // a tag that is cut off ends the scan; the parser then says what is wrong
    assert!(!nesting_over("<a><b", 128));
    assert!(matches!(parse("<a><b", "content.xml"), Err(Refusal::Unreadable(_))));
}

#[test]
fn a_part_over_the_limit_is_refused_and_a_part_that_is_not_text_is_too() {
    let limits = Limits { max_xml_bytes: 100, ..STANDARD };
    let big = odf_zip("application/vnd.oasis.opendocument.text", &[("content.xml", &[b'a'; 500])]);
    assert!(matches!(part(&big, "content.xml", &limits), Err(Refusal::PartTooLarge { .. })));
    assert_eq!(part(&big, "meta.xml", &STANDARD), Ok(None));
    let latin = odf_zip("application/vnd.oasis.opendocument.text", &[("content.xml", &[0xE9, b'x'])]);
    assert!(matches!(part(&latin, "content.xml", &STANDARD), Err(Refusal::Unreadable(_))));
}

#[test]
fn the_title_is_the_title_of_the_meta_part() {
    let meta = format!(r#"<office:document-meta {NAMESPACES}><office:meta><dc:title> The Plan </dc:title></office:meta></office:document-meta>"#);
    let file = odf_zip("application/vnd.oasis.opendocument.text", &[("meta.xml", meta.as_bytes())]);
    assert_eq!(title(&file, &STANDARD), "The Plan");
    assert_eq!(title(&odf_zip("application/vnd.oasis.opendocument.text", &[]), &STANDARD), "");
}

#[test]
fn pictures_are_read_once_and_only_when_they_are_pictures() {
    let png = tiny_png();
    let file = odf_zip(
        "application/vnd.oasis.opendocument.text",
        &[("Pictures/a.png", &png), ("Pictures/b.svg", b"<svg/>"), ("Pictures/c.png", &png)],
    );
    let mut pictures = Pictures::new(&file, &STANDARD);
    assert_eq!(pictures.get("Pictures/a.png"), Some(0));
    assert_eq!(pictures.get("./Pictures/a.png"), Some(0), "the same file is one picture");
    assert_eq!(pictures.get("Pictures/c.png"), Some(1));
    assert_eq!(pictures.get("Pictures/b.svg"), None, "a drawing is no picture of the model");
    assert_eq!(pictures.get("Pictures/none.png"), None);
    assert_eq!(pictures.get("https://example.org/a.png"), None);
    assert_eq!(pictures.get("../a.png"), None);
    assert_eq!(pictures.get("/Pictures/a.png"), None);
    assert_eq!(pictures.images.len(), 2);
    // shown at 2 cm by 1 cm: 76 by 38 pixels at 96 per inch; a length that is missing is the picture's own
    assert_eq!(pictures.size_px(0, Some("2cm"), Some("1cm")), Some((76, 38)));
    assert_eq!(pictures.size_px(0, None, None), Some((2, 1)));
    assert_eq!(pictures.size_px(9, None, None), None);
}

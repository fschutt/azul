//! Every file here is made in the test: a document with the things Word writes and the editor does not show.

use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, ZipWriter};

use super::*;
use crate::{
    docx::{sniff_image, Table},
    package::STANDARD,
};

pub(super) const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" mc:Ignorable="w14"><w:body>"#;
pub(super) const SECT: &str = r#"<w:sectPr w:rsidR="00A1"><w:headerReference w:type="default" r:id="rId4"/><w:footerReference w:type="default" r:id="rId5"/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1417" w:right="1417" w:bottom="1134" w:left="1417" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr>"#;

/// A PNG of one pixel; `tint` makes it another file.
fn png(tint: u8) -> Vec<u8> {
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0, 0x90, 0x77, 0x53, 0xDE];
    out.extend([0, 0, 0, 0, b't', b'E', b'X', b't', tint]);
    out
}

fn drawing(rel: &str, id: u32) -> String {
    docx::drawing_xml(rel, id, "A picture", 40, 30)
}

const TEXT_BOX: &str = r#"<w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="251659264" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>100</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>100</wp:posOffset></wp:positionV><wp:extent cx="1000" cy="1000"/><wp:wrapNone/><wp:docPr id="7" name="Box 7"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr/><wps:txbx><w:txbxContent><w:p><w:r><w:t>Text in a box</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></mc:Choice><mc:Fallback><w:pict><v:shape><v:textbox><w:txbxContent><w:p><w:r><w:t>Text in a box</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></mc:Fallback></mc:AlternateContent></w:r>"#;

fn field(instr: &str, result: &str) -> String {
    format!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {instr} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>{result}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
    )
}

/// The body of the document most tests change.
fn body() -> String {
    let mut b = String::new();
    b.push_str(r#"<w:p w14:paraId="11111111" w14:textId="77777777" w:rsidR="00A1"><w:pPr><w:pStyle w:val="berschrift1"/></w:pPr><w:bookmarkStart w:id="0" w:name="_Toc1"/><w:r><w:t>Quarterly report</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>"#);
    // a table of contents in a content control, one field over all of its paragraphs
    b.push_str(r#"<w:sdt><w:sdtPr><w:id w:val="5"/><w:docPartObj><w:docPartGallery w:val="Table of Contents"/></w:docPartObj></w:sdtPr><w:sdtContent>"#);
    b.push_str(r#"<w:p><w:pPr><w:pStyle w:val="Verzeichnis1"/></w:pPr><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-3" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:hyperlink w:anchor="_Toc1" w:history="1"><w:r><w:t>Entry alpha</w:t></w:r></w:hyperlink></w:p>"#);
    b.push_str(r#"<w:p><w:pPr><w:pStyle w:val="Verzeichnis1"/></w:pPr><w:r><w:t>Entry beta</w:t></w:r></w:p>"#);
    b.push_str(r#"<w:p><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:sdtContent></w:sdt>"#);
    b.push_str(&format!(
        r#"<w:p w14:paraId="22222222"><w:pPr><w:pStyle w:val="Textkrper"/><w:spacing w:after="240"/></w:pPr><w:r w:rsidR="00B2"><w:t xml:space="preserve">The first </w:t></w:r><w:r><w:rPr><w:b/><w:color w:val="C00000"/></w:rPr><w:t>important</w:t></w:r><w:r><w:t xml:space="preserve"> sentence has a note</w:t></w:r><w:r><w:rPr><w:rStyle w:val="Funotenzeichen"/></w:rPr><w:footnoteReference w:id="2"/></w:r><w:r><w:t xml:space="preserve"> and goes on until page </w:t></w:r>{}<w:r><w:t>.</w:t></w:r></w:p>"#,
        field("PAGE", "17")
    ));
    b.push_str(r#"<w:p/>"#);
    b.push_str(r#"<w:p><w:pPr><w:pStyle w:val="Textkrper"/></w:pPr><w:commentRangeStart w:id="1"/><w:r><w:t>Somebody said something here</w:t></w:r><w:commentRangeEnd w:id="1"/><w:r><w:rPr><w:rStyle w:val="Kommentarzeichen"/></w:rPr><w:commentReference w:id="1"/></w:r></w:p>"#);
    b.push_str(&format!(r#"<w:p><w:pPr><w:pStyle w:val="Textkrper"/></w:pPr>{TEXT_BOX}<w:r><w:t>Beside the box stands this text</w:t></w:r></w:p>"#));
    for (n, item) in ["Apples from the garden", "Pears from the market", "Plums from the neighbour"].iter().enumerate() {
        let level = usize::from(n == 1);
        b.push_str(&format!(r#"<w:p><w:pPr><w:pStyle w:val="Listenabsatz"/><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="3"/></w:numPr></w:pPr><w:r><w:t>{item}</w:t></w:r></w:p>"#));
    }
    b.push_str(r#"<w:p><w:pPr><w:pStyle w:val="Textkrper"/></w:pPr><w:r><w:t xml:space="preserve">See the </w:t></w:r><w:hyperlink r:id="rId6" w:history="1"><w:r><w:rPr><w:rStyle w:val="Hyperlink"/></w:rPr><w:t>project site</w:t></w:r></w:hyperlink><w:r><w:t xml:space="preserve"> for </w:t></w:r><w:ins w:id="9" w:author="Ada" w:date="2026-01-01T00:00:00Z"><w:r><w:t xml:space="preserve">inserted </w:t></w:r></w:ins><w:del w:id="10" w:author="Ada" w:date="2026-01-01T00:00:00Z"><w:r><w:delText xml:space="preserve">deleted </w:delText></w:r></w:del><w:r><w:t>words</w:t></w:r></w:p>"#);
    b.push_str(&format!(r#"<w:p><w:pPr><w:pStyle w:val="Textkrper"/></w:pPr><w:r><w:t>A picture follows</w:t></w:r><w:r>{}</w:r></w:p>"#, drawing("rId7", 3)));
    b.push_str(&format!(r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r>{}</w:r></w:p>"#, drawing("rId8", 4)));
    // the end of the first section, on a paragraph with text
    b.push_str(&format!(r#"<w:p><w:pPr><w:pStyle w:val="Textkrper"/>{}</w:pPr><w:r><w:t>Last words of the first section</w:t></w:r></w:p>"#, SECT.replace("rId4", "rId9")));
    b.push_str(&table());
    b.push_str(r#"<w:p><w:pPr><w:pStyle w:val="Textkrper"/></w:pPr><w:r><w:br w:type="page"/></w:r><w:r><w:t>On a page of its own</w:t></w:r></w:p>"#);
    b.push_str(r#"<w:p><w:pPr><w:pStyle w:val="Textkrper"/></w:pPr><w:r><w:t xml:space="preserve">Name: </w:t></w:r><w:sdt><w:sdtPr><w:id w:val="6"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Jane Miller</w:t></w:r></w:sdtContent></w:sdt></w:p>"#);
    b.push_str(r#"<w:p><w:pPr><w:pStyle w:val="Textkrper"/></w:pPr><w:r><w:t>The very last paragraph</w:t></w:r></w:p>"#);
    b
}

/// Three columns: a head, a row with a wide cell, two rows with a cell that is one downwards.
fn table() -> String {
    let cell = |pr: &str, text: &str| format!(r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/>{pr}</w:tcPr><w:p><w:pPr><w:spacing w:after="0"/></w:pPr><w:r><w:rPr><w:i/></w:rPr><w:t>{text}</w:t></w:r></w:p></w:tc>"#);
    let row = |pr: &str, cells: &[String]| format!("<w:tr>{pr}{}</w:tr>", cells.concat());
    let shade = r#"<w:shd w:val="clear" w:color="auto" w:fill="DDDDDD"/>"#;
    format!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="Tabellenraster"/><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3001"/><w:gridCol w:w="3002"/></w:tblGrid>{}{}{}{}</w:tbl>"#,
        row("<w:trPr><w:tblHeader/></w:trPr>", &[cell(shade, "Item"), cell(shade, "Count"), cell(shade, "Remark")]),
        row("", &[cell(r#"<w:gridSpan w:val="2"/>"#, "Wide cell"), cell("", "right of it")]),
        row("", &[cell(r#"<w:vMerge w:val="restart"/>"#, "Tall cell"), cell("", "seven"), cell("", "upper")]),
        row("", &[cell("<w:vMerge/>", ""), cell("", "eight"), cell("", "lower")]),
    )
}

pub(super) fn package_of(body: &str) -> Vec<u8> {
    let style = |kind: &str, id: &str, name: &str, more: &str| format!(r#"<w:style w:type="{kind}" {more} w:styleId="{id}"><w:name w:val="{name}"/></w:style>"#);
    let styles = format!(
        r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{}{}{}{}{}{}{}{}</w:styles>"#,
        style("paragraph", "Standard", "Normal", r#"w:default="1""#),
        r#"<w:style w:type="paragraph" w:styleId="berschrift1"><w:name w:val="heading 1"/><w:basedOn w:val="Standard"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style>"#,
        style("paragraph", "Textkrper", "Body Text", ""),
        style("paragraph", "Verzeichnis1", "toc 1", ""),
        style("paragraph", "Listenabsatz", "List Paragraph", ""),
        r#"<w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/><w:rPr><w:color w:val="0563C1"/><w:u w:val="single"/></w:rPr></w:style>"#,
        style("character", "Funotenzeichen", "footnote reference", ""),
        style("table", "Tabellenraster", "Table Grid", ""),
    );
    let level = |n: u32, format: &str| format!(r#"<w:lvl w:ilvl="{n}"><w:start w:val="1"/><w:numFmt w:val="{format}"/><w:lvlText w:val="%{}."/></w:lvl>"#, n + 1);
    let numbering = format!(
        r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="4">{}{}</w:abstractNum><w:num w:numId="3"><w:abstractNumId w:val="4"/></w:num></w:numbering>"#,
        level(0, "decimal"),
        level(1, "decimal")
    );
    let w = |name: &str, inner: &str| format!(r#"<w:{name} xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{inner}</w:{name}>"#);
    let rel = |id: &str, kind: &str, target: &str, mode: &str| format!(r#"<Relationship Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="{target}"{mode}/>"#);
    let rels = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{}{}{}{}{}{}{}{}{}{}</Relationships>"#,
        rel("rId1", "styles", "styles.xml", ""),
        rel("rId2", "numbering", "numbering.xml", ""),
        rel("rId3", "footnotes", "footnotes.xml", ""),
        rel("rId4", "header", "header1.xml", ""),
        rel("rId5", "footer", "footer1.xml", ""),
        rel("rId6", "hyperlink", "https://example.org/", r#" TargetMode="External""#),
        rel("rId7", "image", "media/image1.png", ""),
        rel("rId8", "image", "media/image2.png", ""),
        rel("rId9", "header", "header2.xml", ""),
        rel("rId10", "comments", "comments.xml", ""),
    );
    let ct = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let over = |part: &str, kind: &str| format!(r#"<Override PartName="/word/{part}.xml" ContentType="{ct}.{kind}+xml"/>"#);
    let types = format!(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/>{}{}{}{}{}{}{}{}</Types>"#,
        over("document", "document.main"),
        over("styles", "styles"),
        over("numbering", "numbering"),
        over("footnotes", "footnotes"),
        over("comments", "comments"),
        over("header1", "header"),
        over("header2", "header"),
        over("footer1", "footer"),
    );
    let main = format!("{HEAD}{body}{SECT}</w:body></w:document>");
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut put = |name: &str, bytes: &[u8]| {
        zip.start_file(name, SimpleFileOptions::default()).expect("a part");
        zip.write_all(bytes).expect("its bytes");
    };
    put("[Content_Types].xml", types.as_bytes());
    put("_rels/.rels", br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#);
    put("word/document.xml", main.as_bytes());
    put("word/_rels/document.xml.rels", rels.as_bytes());
    put("word/styles.xml", styles.as_bytes());
    put("word/numbering.xml", numbering.as_bytes());
    put("word/footnotes.xml", w("footnotes", r#"<w:footnote w:id="2"><w:p><w:r><w:t>The note</w:t></w:r></w:p></w:footnote>"#).as_bytes());
    put("word/comments.xml", w("comments", r#"<w:comment w:id="1" w:author="Ada"><w:p><w:r><w:t>Who?</w:t></w:r></w:p></w:comment>"#).as_bytes());
    put("word/header1.xml", w("hdr", "<w:p><w:r><w:t>Head one</w:t></w:r></w:p>").as_bytes());
    put("word/header2.xml", w("hdr", "<w:p><w:r><w:t>Head two</w:t></w:r></w:p>").as_bytes());
    put("word/footer1.xml", w("ftr", "<w:p><w:r><w:t>Foot</w:t></w:r></w:p>").as_bytes());
    put("word/media/image1.png", &png(1));
    put("word/media/image2.png", &png(2));
    put("customXml/item1.xml", b"<anything/>");
    zip.finish().expect("a zip").into_inner()
}

pub(super) fn file() -> Vec<u8> {
    package_of(&body())
}

/// The document as the editor has it: pictures by their names.
pub(super) fn opened(bytes: &[u8]) -> Document {
    let mut doc = docx_read::read(bytes, &STANDARD).expect("the file is read").document;
    for block in &mut doc.blocks {
        if let Kind::Image { index, alt, .. } = &block.kind {
            block.kind = Kind::Linked { src: format!("media/image{}.png", index + 1), alt: alt.clone() };
        }
    }
    doc.images.clear();
    doc
}

pub(super) fn main_of(bytes: &[u8]) -> String {
    String::from_utf8(read_part(bytes, "word/document.xml", 1 << 30).expect("a main part")).expect("UTF-8")
}

/// Every text and every picture, table, break of the document in one line each.
fn shape(doc: &Document) -> Vec<String> {
    doc.blocks
        .iter()
        .map(|b| match &b.kind {
            Kind::Table(t) => format!("table {:?}", t.rows),
            Kind::Linked { .. } | Kind::Image { .. } => "picture".to_string(),
            Kind::PageBreak => "break".into(),
            Kind::Rule => "rule".into(),
            kind => format!("{kind:?} {}", b.text().trim()),
        })
        .collect()
}

/// Saves `change` of the file and looks at everything that must be true of every save.
#[track_caller]
fn saved(bytes: &[u8], change: impl FnOnce(&mut Document)) -> (Kept, String) {
    let before = opened(bytes);
    let mut after = before.clone();
    change(&mut after);
    let kept = save(bytes, &before, &after, &STANDARD).expect("a save");
    assert_eq!(kept.how, How::Changed, "the change is made in the file");
    let back = opened(&kept.bytes);
    assert_eq!(shape(&back), shape(&after), "the file has what the editor had");
    let cmp = patch::compare(bytes, &kept.bytes).expect("two packages");
    assert!(cmp.missing.is_empty(), "no part is gone: {cmp:?}");
    let may = ["word/document.xml", "word/_rels/document.xml.rels", "word/styles.xml", "word/numbering.xml", "[Content_Types].xml"];
    assert!(cmp.changed.iter().all(|c| may.contains(&c.as_str())), "{cmp:?}");
    let main = main_of(&kept.bytes);
    roxmltree::Document::parse(&main).expect("well-formed");
    for part in ["word/styles.xml", "word/numbering.xml", "word/_rels/document.xml.rels", "[Content_Types].xml"] {
        let text = String::from_utf8(read_part(&kept.bytes, part, 1 << 30).expect("a part")).expect("UTF-8");
        roxmltree::Document::parse(&text).expect(part);
    }
    (kept, main)
}

fn find(doc: &Document, start: &str) -> usize {
    doc.blocks.iter().position(|b| text_of(b).starts_with(start)).unwrap_or_else(|| panic!("no block {start}"))
}

/// Puts `new` in the place of `old` in the run that has it.
fn retype(doc: &mut Document, old: &str, new: &str) {
    let run = doc.blocks.iter_mut().flat_map(|b| b.runs.iter_mut()).find(|r| r.text.contains(old)).unwrap_or_else(|| panic!("no run {old}"));
    run.text = run.text.replacen(old, new, 1);
}

fn paragraph(text: &str) -> Block {
    Block::paragraph(text)
}

#[test]
fn the_fixture_is_read_as_a_person_sees_it() {
    let doc = opened(&file());
    let want = [
        "Heading(1) Quarterly report",
        "Paragraph Entry alpha",
        "Paragraph Entry beta",
        "Paragraph The first important sentence has a note and goes on until page 17.",
        "Paragraph Somebody said something here",
        "Paragraph Beside the box stands this text",
        "Numbered(0) Apples from the garden",
        "Numbered(1) Pears from the market",
        "Numbered(0) Plums from the neighbour",
        "Paragraph See the project site for inserted words",
        "Paragraph A picture follows",
        "picture",
        "picture",
        "Paragraph Last words of the first section",
        "table [[\"Item\", \"Count\", \"Remark\"], [\"Wide cell\", \"\", \"right of it\"], [\"Tall cell\", \"seven\", \"upper\"], [\"\", \"eight\", \"lower\"]]",
        "break",
        "Paragraph On a page of its own",
        "Paragraph Name: Jane Miller",
        "Paragraph The very last paragraph",
    ];
    assert_eq!(shape(&doc), want);
    assert_eq!(sniff_image(&png(1)).map(|s| (s.1, s.2)), Some((1, 1)));
}

#[test]
fn a_document_that_did_not_change_is_the_same_file() {
    let bytes = file();
    let doc = opened(&bytes);
    let kept = save(&bytes, &doc, &doc, &STANDARD).expect("a save");
    assert_eq!((kept.how, kept.bytes == bytes, kept.lost.is_empty()), (How::Same, true, true));
}

#[test]
fn typing_in_a_paragraph_changes_that_paragraph_alone() {
    let bytes = file();
    let (kept, main) = saved(&bytes, |d| retype(d, "sentence", "big sentence"));
    assert!(kept.lost.is_empty(), "{:?}", kept.lost);
    let old = main_of(&bytes);
    // everything before and after the paragraph is the same text
    let at = old.find("The first ").expect("there");
    let start = old[..at].rfind("<w:p ").expect("its start");
    assert_eq!(main[..start], old[..start]);
    let end = old[at..].find("</w:p>").map(|i| i + at).expect("its end");
    assert!(main.ends_with(&old[end..]));
    // the note stands behind its word, and the run its text was typed in has it
    assert!(main.contains(r#" big sentence has a note</w:t></w:r><w:r><w:rPr><w:rStyle w:val="Funotenzeichen"/></w:rPr><w:footnoteReference w:id="2"/></w:r>"#), "{}", &main[start..]);
    assert!(main.contains(r#"<w:spacing w:after="240"/>"#));
}

#[test]
fn text_typed_behind_a_note_and_behind_a_field_goes_behind_them() {
    let (_, main) = saved(&file(), |d| {
        retype(d, "has a note", "has a note, really,");
        retype(d, "17", "17 or later");
    });
    let note = main.find("footnoteReference").expect("the note");
    assert!(main[note..].find("really").is_some(), "the text is behind the mark");
    let end = main.find("or later").expect("the text");
    let field = main[..end].rfind("fldCharType=\"end\"").expect("the end of the field");
    assert!(main[..end].rfind("PAGE").expect("its code") < field);
}

#[test]
fn a_paragraph_that_is_split_gives_each_half_what_stands_in_it() {
    let (kept, main) = saved(&file(), |d| {
        let i = find(d, "The first important");
        let mut second = d.blocks[i].clone();
        // cut after "sentence": the note and the field go with the second half
        let mut first = d.blocks[i].clone();
        first.runs.truncate(3);
        first.runs[2].text = " sentence".into();
        second.runs.drain(..2);
        second.runs[0].text = second.runs[0].text.replacen(" sentence ", "", 1);
        d.blocks[i] = first;
        d.blocks.insert(i + 1, second);
    });
    assert!(kept.lost.is_empty(), "{:?}", kept.lost);
    let cut = main.find(" sentence</w:t>").expect("the first half ends here");
    let next = main[cut..].find("<w:p>").expect("the second half has no copied id") + cut;
    assert!(main[next..].starts_with(r#"<w:p><w:pPr><w:pStyle w:val="Textkrper"/><w:spacing w:after="240"/></w:pPr>"#), "{}", &main[next..next + 200]);
    assert!(main[next..].find("footnoteReference").is_some() && !main[..next].contains("footnoteReference"));
    assert_eq!(main.matches("22222222").count(), 1, "an id is there once");
}

#[test]
fn joined_paragraphs_keep_what_stood_in_both() {
    let (kept, main) = saved(&file(), |d| {
        let i = find(d, "Somebody said");
        let next = d.blocks.remove(i + 1);
        d.blocks[i].runs.push(Run::plain(" "));
        d.blocks[i].runs.extend(next.runs);
    });
    assert!(kept.lost.is_empty(), "{:?}", kept.lost);
    let p = main.find("Somebody said").expect("there");
    let end = main[p..].find("Beside the box").expect("in one paragraph") + p;
    assert!(main[p..end].contains("commentReference") && main[p..end].contains("Text in a box"));
}

#[test]
fn a_deleted_paragraph_leaves_the_text_box_the_person_did_not_see() {
    let (kept, main) = saved(&file(), |d| {
        let i = find(d, "Beside the box");
        d.blocks.remove(i);
    });
    assert!(kept.lost.is_empty(), "{:?}", kept.lost);
    assert!(main.contains("Text in a box") && !main.contains("Beside the box"));
}

#[test]
fn a_comment_goes_with_its_text_and_the_person_is_told() {
    let (kept, main) = saved(&file(), |d| {
        let i = find(d, "Somebody said");
        d.blocks.remove(i);
    });
    assert_eq!(kept.lost.dropped, vec![report::Dropped { feature: Feature::Comments, count: 1 }]);
    assert!(!main.contains("commentRangeStart") && !main.contains("commentReference"));
    assert!(read_part(&kept.bytes, "word/comments.xml", 1 << 20).is_some(), "the part stays");
}

#[test]
fn a_note_stays_when_the_text_around_it_is_typed_over() {
    let (kept, main) = saved(&file(), |d| {
        let i = find(d, "The first important");
        d.blocks[i].runs = vec![Run::plain("Completely different words")];
    });
    assert!(main.contains("footnoteReference"));
    // the page number was text of the paragraph and is gone with it
    assert_eq!(kept.lost.dropped, vec![report::Dropped { feature: Feature::Fields, count: 1 }]);
    assert!(main.contains(r#"<w:spacing w:after="240"/>"#), "it is still that paragraph");
}

#[test]
fn a_moved_paragraph_takes_its_note_along() {
    let (kept, main) = saved(&file(), |d| {
        let i = find(d, "The first important");
        let block = d.blocks.remove(i);
        d.blocks.push(block);
    });
    assert!(kept.lost.is_empty(), "{:?}", kept.lost);
    assert!(main.find("footnoteReference").expect("the note") > main.find("The very last paragraph").expect("the end"));
}

#[test]
fn text_that_is_cut_out_and_put_into_another_paragraph_takes_its_note_along() {
    let (kept, main) = saved(&file(), |d| {
        // "sentence has a note" goes to the end of the document, into another paragraph
        retype(d, " sentence has a note", "");
        retype(d, "The very last paragraph", "The very last paragraph, and a sentence has a note");
    });
    assert!(kept.lost.is_empty(), "{:?}", kept.lost);
    assert!(main.contains("footnoteReference"));
    let (kept, main) = saved(&file(), |d| {
        // two paragraphs joined and moved to the start
        let i = find(d, "Name: ");
        let next = d.blocks.remove(i + 1);
        let mut b = d.blocks.remove(i);
        b.runs.extend(next.runs);
        d.blocks.insert(1, b);
    });
    assert!(kept.lost.is_empty(), "{:?}", kept.lost);
    assert!(main.find("<w:id w:val=\"6\"/>").expect("the control") < main.find("Entry alpha").expect("before the entries"));
}

#[test]
fn the_end_of_a_section_stays_where_it_is_when_its_paragraph_goes_or_moves() {
    for moved in [false, true] {
        let (kept, main) = saved(&file(), |d| {
            let i = find(d, "Last words of the first");
            let block = d.blocks.remove(i);
            if moved {
                d.blocks.push(block);
            }
        });
        assert!(kept.lost.is_empty(), "{:?}", kept.lost);
        assert_eq!(main.matches("<w:sectPr").count(), 2);
        let section = main.find("rId9").expect("the head of the first section");
        assert!(section < main.find("<w:tbl>").expect("the table") && section > main.find("A picture follows").expect("before"));
    }
}

#[test]
fn a_new_paragraph_looks_like_the_others_and_not_like_the_entry_before_it() {
    let (_, main) = saved(&file(), |d| {
        let i = find(d, "Entry beta");
        d.blocks.insert(i + 1, paragraph("Fresh words"));
    });
    let at = main.find("Fresh words").expect("there");
    assert!(main[..at].ends_with(r#"<w:p><w:pPr><w:pStyle w:val="Textkrper"/></w:pPr><w:r><w:t xml:space="preserve">"#), "{}", &main[at - 200..at]);
    // behind the table of contents: Word writes that field new and everything in it goes
    assert!(main[..at].contains("</w:sdt>"), "{}", &main[..at]);
}

#[test]
fn a_new_item_joins_the_list_and_a_new_list_starts_at_one() {
    let (kept, main) = saved(&file(), |d| {
        let i = find(d, "Plums from");
        d.blocks.insert(i + 1, Block::new(Kind::Numbered(0), vec![Run::plain("Quinces")]));
        d.blocks.push(Block::new(Kind::Numbered(0), vec![Run::plain("Another list")]));
        d.blocks.push(Block::new(Kind::Bullet(0), vec![Run::plain("A point")]));
        d.blocks.push(Block::new(Kind::Bullet(1), vec![Run::plain("A point below")]));
    });
    let number = |text: &str| {
        let at = main.find(text).expect("there");
        let p = main[..at].rfind("<w:numPr>").expect("in a list");
        wml::children_of(&main[p..at][..main[p..at].find("</w:numPr>").expect("closed") + 10]).expect("its parts").iter().map(|(_, x)| wml::attr_in(x, "val").unwrap_or_default()).collect::<Vec<_>>()
    };
    assert_eq!(number("Quinces"), ["0", "3"]);
    assert_eq!(number("Another list"), ["0", "4"]);
    assert_eq!(number("A point<"), ["0", "5"]);
    assert_eq!(number("A point below"), ["1", "5"]);
    let lists = String::from_utf8(read_part(&kept.bytes, "word/numbering.xml", 1 << 20).expect("the lists")).expect("UTF-8");
    assert!(lists.contains(r#"<w:num w:numId="4"><w:abstractNumId w:val="4"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="1"/>"#), "{lists}");
    assert!(lists.rfind("<w:abstractNum ").expect("one") < lists.find("<w:num ").expect("one"), "the kinds of lists stand first");
}

#[test]
fn an_item_goes_deeper_in_its_list() {
    let (_, main) = saved(&file(), |d| {
        let i = find(d, "Plums from");
        d.blocks[i].kind = Kind::Numbered(1);
    });
    let at = main.find("Plums").expect("there");
    assert!(main[..at].ends_with(r#"<w:numPr><w:ilvl w:val="1"/><w:numId w:val="3"/></w:numPr></w:pPr><w:r><w:t xml:space="preserve">"#), "{}", &main[at - 300..at]);
}

#[test]
fn a_paragraph_becomes_a_heading_with_the_style_of_the_file_or_with_ours() {
    let (kept, main) = saved(&file(), |d| {
        let i = find(d, "Somebody said");
        d.blocks[i].kind = Kind::Heading(1);
        let i = find(d, "The very last");
        d.blocks[i].kind = Kind::Heading(3);
        d.blocks[i].align = Align::Center;
    });
    let ppr = |text: &str| {
        let at = main.find(text).expect("there");
        main[main[..at].rfind("<w:pPr>").expect("properties")..at].to_string()
    };
    assert!(ppr("Somebody").contains(r#"<w:pStyle w:val="berschrift1"/>"#));
    assert!(main.contains("commentReference"));
    assert!(ppr("The very last").starts_with(r#"<w:pPr><w:pStyle w:val="Heading3"/><w:jc w:val="center"/></w:pPr>"#), "{}", ppr("The very last"));
    let styles = String::from_utf8(read_part(&kept.bytes, "word/styles.xml", 1 << 20).expect("the styles")).expect("UTF-8");
    assert!(styles.contains(r#"w:styleId="Heading3"><w:name w:val="heading 3"/><w:basedOn w:val="Standard"/>"#), "{styles}");
}

#[test]
fn formats_change_on_the_words_alone() {
    let (_, main) = saved(&file(), |d| {
        let i = find(d, "The first important");
        d.blocks[i].runs[1].bold = false;
        d.blocks[i].runs[0].italic = true;
        let i = find(d, "The very last");
        d.blocks[i].runs[0].color = Some([1, 2, 3]);
        d.blocks[i].runs[0].code = true;
    });
    assert!(main.contains(r#"<w:rPr><w:b w:val="0"/><w:bCs w:val="0"/><w:color w:val="C00000"/></w:rPr><w:t xml:space="preserve">important</w:t>"#), "{main}");
    assert!(main.contains(r#"<w:r w:rsidR="00B2"><w:rPr><w:i/><w:iCs/></w:rPr><w:t xml:space="preserve">The first </w:t>"#));
    assert!(main.contains(r#"<w:rFonts w:ascii="Consolas" w:hAnsi="Consolas" w:cs="Consolas"/><w:color w:val="010203"/>"#));
}

#[test]
fn links_are_made_changed_and_taken_off() {
    let bytes = file();
    let (kept, main) = saved(&bytes, |d| {
        let i = find(d, "See the project");
        let link = d.blocks[i].runs.iter().position(|r| r.link.is_some()).expect("a link");
        d.blocks[i].runs[link].link = Some("https://example.com/?a=1&b=2".into());
        let i = find(d, "The very last");
        d.blocks[i].runs[0].link = Some("#_Toc1".into());
        let i = find(d, "Entry alpha");
        for r in &mut d.blocks[i].runs {
            r.link = None;
        }
    });
    assert!(kept.lost.is_empty(), "{:?}", kept.lost);
    assert!(main.contains(r#"<w:hyperlink r:id="rId11" w:history="1">"#) || main.contains(r#"<w:hyperlink r:id="rId11">"#), "{main}");
    let rels = String::from_utf8(read_part(&kept.bytes, "word/_rels/document.xml.rels", 1 << 20).expect("the relations")).expect("UTF-8");
    assert!(rels.contains(r#"Target="https://example.com/?a=1&amp;b=2" TargetMode="External""#));
    assert!(main.contains(r#"<w:hyperlink w:anchor="_Toc1"><w:r><w:rPr><w:rStyle w:val="Hyperlink"/></w:rPr>"#), "{main}");
    let doc = opened(&kept.bytes);
    let link = |t: &str| doc.blocks[find(&doc, t)].runs.iter().find_map(|r| r.link.clone());
    assert_eq!(link("The very last").as_deref(), Some("#_Toc1"));
    assert_eq!(link("Entry alpha"), None);
    assert_eq!(link("See the").as_deref(), Some("https://example.com/?a=1&b=2"));
}

#[test]
fn a_content_control_keeps_the_text_that_is_typed_into_it() {
    let (kept, main) = saved(&file(), |d| retype(d, "Jane Miller", "Bob"));
    assert!(kept.lost.is_empty());
    let at = main.find(">Bob<").expect("there");
    assert!(main[..at].rfind("<w:sdtContent>").expect("in the control") > main[..at].rfind("Name: ").expect("behind the label"));
    let (kept, main) = saved(&file(), |d| retype(d, "Jane Miller", ""));
    assert!(kept.lost.is_empty(), "an empty control is still there: {:?}", kept.lost);
    assert!(main.contains(r#"<w:sdtContent><w:r><w:t></w:t></w:r></w:sdtContent>"#), "{main}");
}

#[test]
fn text_typed_into_a_field_that_is_worked_out_again_takes_the_place_of_the_field() {
    let date = |inner: &str| format!(r#"<w:p><w:r><w:t xml:space="preserve">On </w:t></w:r>{inner}<w:r><w:t xml:space="preserve"> we met</w:t></w:r></w:p>"#);
    let simple = r#"<w:fldSimple w:instr=" DATE "><w:r><w:t>1 March 2026</w:t></w:r></w:fldSimple>"#;
    for inner in [field("DATE", "1 March 2026"), simple.to_string()] {
        let bytes = package_of(&date(&inner));
        // LibreOffice and Word work a date out when the file opens: a word in it would be gone
        let (kept, main) = saved(&bytes, |d| retype(d, "March", "sunny March"));
        assert!(!main.contains("DATE") && main.contains("sunny"), "{main}");
        assert_eq!(kept.lost.dropped, vec![report::Dropped { feature: Feature::Fields, count: 1 }]);
        // text beside it leaves it alone
        let (kept, main) = saved(&bytes, |d| retype(d, "we met", "we all met"));
        assert!(main.contains("DATE") && kept.lost.is_empty());
    }
    // what is typed into a form field or a link is what the field holds
    let bytes = package_of(&date(&field("FORMTEXT", "Jane Miller")));
    let (kept, main) = saved(&bytes, |d| retype(d, "Jane", "Jane B."));
    assert!(main.contains("FORMTEXT") && kept.lost.is_empty());
}

#[test]
fn an_equation_stays_whole_or_becomes_its_text() {
    let math = "<m:oMath><m:r><m:t>x=12</m:t></m:r></m:oMath>";
    let bytes = package_of(&format!("<w:p><w:r><w:t xml:space=\"preserve\">So </w:t></w:r>{math}<w:r><w:t xml:space=\"preserve\"> holds</w:t></w:r></w:p><w:p><w:r><w:t>Other text</w:t></w:r></w:p>"));
    let (kept, main) = saved(&bytes, |d| retype(d, "holds", "always holds"));
    assert!(kept.lost.is_empty() && main.contains(math));
    let (kept, main) = saved(&bytes, |d| retype(d, "x=12", "x=13"));
    assert_eq!(kept.lost.dropped, vec![report::Dropped { feature: Feature::Equations, count: 1 }]);
    assert!(main.contains("x=13") && !main.contains("oMath>"), "{main}");
}

#[test]
fn a_control_that_is_bound_to_stored_data_holds_the_text_that_was_typed() {
    let pr = r#"<w:sdtPr><w:id w:val="9"/><w:showingPlcHdr/><w:dataBinding w:prefixMappings="" w:xpath="/a" w:storeItemID="{1}"/><w:text/></w:sdtPr>"#;
    let run = "<w:r><w:t>Title of it</w:t></w:r>";
    let inline = format!("<w:p><w:r><w:t xml:space=\"preserve\">It: </w:t></w:r><w:sdt>{pr}<w:sdtContent>{run}</w:sdtContent></w:sdt></w:p><w:p><w:r><w:t>Other text</w:t></w:r></w:p>");
    let block = format!("<w:sdt>{pr}<w:sdtContent><w:p>{run}</w:p></w:sdtContent></w:sdt><w:p><w:r><w:t>Other text</w:t></w:r></w:p>");
    let cell = format!("<w:tbl><w:tr><w:sdt>{pr}<w:sdtContent><w:tc><w:p>{run}</w:p></w:tc></w:sdtContent></w:sdt><w:tc><w:p/></w:tc></w:tr></w:tbl><w:p><w:r><w:t>Other text</w:t></w:r></w:p>");
    for body in [inline, block, cell] {
        let bytes = package_of(&body);
        let (kept, main) = saved(&bytes, |d| match d.blocks.iter_mut().find_map(|b| if let Kind::Table(t) = &mut b.kind { Some(t) } else { None }) {
            Some(t) => t.rows[0][0] = "Title of mine".into(),
            None => retype(d, "of it", "of mine"),
        });
        assert!(main.contains("<w:id w:val=\"9\"/>") && !main.contains("dataBinding") && !main.contains("showingPlcHdr"), "{main}");
        assert!(kept.lost.is_empty());
        let (_, main) = saved(&bytes, |d| retype(d, "Other", "Another"));
        assert!(main.contains("dataBinding") && main.contains("showingPlcHdr"), "an untouched control stays bound");
    }
}

#[test]
fn pictures_are_moved_deleted_and_described() {
    let (kept, main) = saved(&file(), |d| {
        let i = find(d, "A picture follows");
        let picture = d.blocks.remove(i + 1);
        d.blocks.insert(1, picture);
    });
    assert!(kept.lost.is_empty(), "{:?}", kept.lost);
    assert!(main.find("rId7").expect("the first picture") < main.find("Entry alpha").expect("before the entries"));
    assert_eq!(main.matches("rId7").count(), 1);
    let (kept, main) = saved(&file(), |d| {
        let i = find(d, "A picture follows");
        d.blocks.remove(i + 1);
        if let Kind::Linked { alt, .. } = &mut d.blocks[i + 1].kind {
            *alt = "Another \"text\"".into();
        }
    });
    assert_eq!(kept.lost.dropped, vec![report::Dropped { feature: Feature::Pictures, count: 1 }]);
    assert!(!main.contains("rId7") && main.contains(r#"descr="Another &quot;text&quot;""#), "{main}");
    assert!(read_part(&kept.bytes, "word/media/image1.png", 1 << 20).is_some());
}

#[test]
fn a_break_goes_and_comes() {
    let (_, main) = saved(&file(), |d| {
        let i = d.blocks.iter().position(|b| b.kind == Kind::PageBreak).expect("a break");
        d.blocks.remove(i);
        d.blocks.insert(1, Block::new(Kind::PageBreak, Vec::new()));
    });
    assert_eq!(main.matches(r#"w:type="page""#).count(), 1);
    assert!(main.find(r#"w:type="page""#).expect("the break") < main.find("Entry alpha").expect("before"));
}

fn table_of(doc: &mut Document) -> &mut Table {
    doc.blocks.iter_mut().find_map(|b| if let Kind::Table(t) = &mut b.kind { Some(t) } else { None }).expect("a table")
}

#[test]
fn a_cell_gets_other_text_and_keeps_its_look() {
    let bytes = file();
    let (_, main) = saved(&bytes, |d| table_of(d).rows[2][1] = "seventy\nand more".into());
    assert!(main.contains(r#"<w:r><w:rPr><w:i/></w:rPr><w:t xml:space="preserve">seventy</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:after="0"/></w:pPr><w:r><w:rPr><w:i/></w:rPr><w:t xml:space="preserve">and more</w:t></w:r></w:p>"#), "{main}");
    let old = main_of(&bytes);
    assert!(main.contains(&old[old.find("Tall cell").expect("there")..old.find("seven").expect("there") - 5]), "the cell beside it is as it was");
}

#[test]
fn rows_are_added_and_removed() {
    let (_, main) = saved(&file(), |d| {
        let t = table_of(d);
        t.rows.insert(1, vec!["new".into(), "row".into(), "here".into()]);
        t.rows.push(vec!["last".into(), String::new(), "row".into()]);
    });
    assert_eq!(main.matches("<w:tblHeader/>").count(), 1, "the head is copied to no row");
    assert_eq!(main.matches("DDDDDD").count(), 3, "a new row does not look like the head");
    let (_, main) = saved(&file(), |d| {
        table_of(d).rows.remove(2);
    });
    assert!(main.contains(r#"<w:vMerge w:val="restart"/>"#) && !main.contains("<w:vMerge/>"), "the cell below begins the merge now: {main}");
    assert!(main.contains("Wide cell") && !main.contains("Tall cell"));
}

#[test]
fn columns_are_added_and_removed() {
    let (_, main) = saved(&file(), |d| {
        for (r, row) in table_of(d).rows.iter_mut().enumerate() {
            row.insert(3, format!("extra {r}"));
        }
    });
    assert_eq!(main.matches("<w:gridCol ").count(), 4);
    let (_, main) = saved(&file(), |d| {
        for row in &mut table_of(d).rows {
            row.remove(1);
        }
    });
    assert_eq!(main.matches("<w:gridCol ").count(), 2);
    assert!(!main.contains("gridSpan"), "the wide cell covers one column now");
    assert!(main.contains(r#"<w:gridCol w:w="3000"/><w:gridCol w:w="3002"/>"#));
}

#[test]
fn a_cell_of_two_lines_that_markdown_holds_in_one_keeps_both() {
    let cell = "<w:tc><w:p><w:r><w:t>Strom</w:t></w:r></w:p><w:p><w:r><w:t>und Wasser</w:t></w:r></w:p></w:tc>";
    let bytes = file();
    let mut parts = Parts::of(&bytes, patch::listing(&bytes).expect("a package"), "word/document.xml");
    let flow = wml::flow(cell, "tc").expect("a cell");
    let done = change_lines(cell, &flow, "Strom und Wasser", "Strom und Warmwasser", &mut parts, "").expect("changed");
    assert_eq!(done.matches("<w:p>").count(), 2, "{done}");
    assert!(done.contains("<w:t>Strom</w:t>") && done.contains("und Warmwasser"));
}

#[test]
fn a_short_row_stays_short() {
    let cell = |t: &str| format!("<w:tc><w:p><w:r><w:t>{t}</w:t></w:r></w:p></w:tc>");
    let bytes = package_of(&format!("<w:tbl><w:tblGrid><w:gridCol w:w=\"1\"/><w:gridCol w:w=\"1\"/></w:tblGrid><w:tr>{}{}</w:tr><w:tr>{}</w:tr></w:tbl><w:p/>", cell("a"), cell("b"), cell("short")));
    let mut before = opened(&bytes);
    // Markdown makes every row as wide as the table
    table_of(&mut before).rows[1] = vec!["short".into(), String::new()];
    let mut after = before.clone();
    table_of(&mut after).rows[1][0] = "shorter".into();
    let kept = save(&bytes, &before, &after, &STANDARD).expect("a save");
    assert_eq!((kept.how, main_of(&kept.bytes).matches("<w:tc>").count()), (How::Changed, 3));
}

#[test]
fn text_typed_into_a_column_that_a_wide_cell_covers_makes_a_cell() {
    let (_, main) = saved(&file(), |d| table_of(d).rows[1][1] = "typed".into());
    assert!(!main.contains("gridSpan"));
}

#[test]
fn text_typed_into_a_covered_cell_is_not_lost() {
    saved(&file(), |d| table_of(d).rows[3][0] = "typed below the tall cell".into());
}

#[test]
fn a_table_goes_and_a_new_one_comes() {
    let (kept, main) = saved(&file(), |d| {
        let i = find(d, "Item");
        d.blocks.remove(i);
        d.blocks.push(Block::new(Kind::Table(Table { rows: vec![vec!["a".into(), "b".into()], vec!["c".into(), "d".into()]], header: true }), Vec::new()));
    });
    assert!(kept.lost.is_empty());
    assert!(main.contains(r#"<w:tblStyle w:val="Tabellenraster"/><w:tblW w:w="0" w:type="auto"/><w:tblLook"#), "{main}");
    let tail = &main[main.rfind("</w:tbl>").expect("the table")..];
    assert!(tail.starts_with("</w:tbl><w:p></w:p><w:sectPr"), "a body does not end with a table: {tail}");
}

#[test]
fn everything_replaced_still_has_heads_and_feet() {
    let (kept, main) = saved(&file(), |d| d.blocks = vec![paragraph("Only this is left")]);
    assert_eq!(main.matches("headerReference").count(), 2);
    assert!(main.contains("Text in a box"));
    assert!(kept.lost.dropped.iter().all(|x| !matches!(x.feature, Feature::HeadersFooters | Feature::TextBoxes)), "{:?}", kept.lost);
}

#[test]
fn a_file_without_styles_and_lists_gets_them() {
    let word = crate::docx::Document { blocks: vec![paragraph("One"), paragraph("Two")], ..Document::default() };
    let full = docx::write(&word).expect("a file");
    // the same file without the parts
    let mut patch = patch::Patch::default();
    let info = patch::listing(&full).expect("a package");
    patch.remove("word/styles.xml");
    patch.remove("word/numbering.xml");
    patch.set("word/_rels/document.xml.rels", br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"/>"#.to_vec(), &info);
    let bytes = patch::apply(&full, &patch).expect("a file");
    let (kept, _) = saved(&bytes, |d| {
        d.blocks.push(Block::new(Kind::Heading(2), vec![Run::plain("Head")]));
        d.blocks.push(Block::new(Kind::Bullet(0), vec![Run::plain("Point")]));
    });
    let rels = String::from_utf8(read_part(&kept.bytes, "word/_rels/document.xml.rels", 1 << 20).expect("the relations")).expect("UTF-8");
    assert!(rels.contains("numbering.xml") && rels.contains("styles.xml"), "{rels}");
}

#[test]
fn a_character_written_as_a_number_stays_that_character() {
    let bytes = package_of(r#"<w:p><w:r><w:t>It&#8217;s 5 &lt; 6 &amp;amp; more</w:t></w:r></w:p>"#);
    let (_, main) = saved(&bytes, |d| retype(d, "more", "much more"));
    assert!(main.contains("It\u{2019}s 5 &lt; 6 &amp;amp; much more"), "{main}");
}

#[test]
fn hostile_files_end_in_an_answer() {
    let deep = format!("{}<w:p><w:r><w:t>x</w:t></w:r></w:p>{}", "<w:sdt><w:sdtContent>".repeat(3_000), "</w:sdtContent></w:sdt>".repeat(3_000));
    let wraps = format!("<w:p>{}<w:r><w:t>x</w:t></w:r>{}</w:p>", "<w:smartTag>".repeat(300), "</w:smartTag>".repeat(300));
    let spans = r#"<w:tbl><w:tr><w:tc><w:tcPr><w:gridSpan w:val="4000000000"/></w:tcPr><w:p><w:r><w:t>x</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#.to_string();
    let lost_rel = r#"<w:p><w:hyperlink r:id="rId999"><w:r><w:t>x</w:t></w:r></w:hyperlink></w:p>"#.to_string();
    let open_field = r#"<w:p><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>x</w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r></w:p>"#.to_string();
    for body in [deep, wraps, spans, lost_rel, open_field] {
        let bytes = package_of(&body);
        let Ok(read) = docx_read::read(&bytes, &STANDARD) else { continue };
        let before = read.document;
        let mut after = before.clone();
        after.blocks.push(paragraph("typed"));
        for b in &mut after.blocks {
            for r in &mut b.runs {
                r.text.push_str(" changed");
            }
        }
        let kept = save(&bytes, &before, &after, &STANDARD).expect("a file comes out");
        assert_eq!(missing_words(&super::words_of(&opened(&kept.bytes).blocks), &after), 0);
    }
}

/// Why the change could not be made in the file.
fn why_not(bytes: &[u8], before: &Document, after: &Document) -> String {
    let pictures = docx_read::read(bytes, &STANDARD).expect("read").document.images;
    match change(bytes, before, after, &pictures, How::Changed) {
        Err(e) => format!("{e:?}\nwanted {:#?}", shape(after)),
        Ok((made, _)) => format!("words are missing\nwanted {:#?}\n   got {:#?}", shape(after), shape(&opened(&made))),
    }
}

/// The reader calls the first depth it meets in a list the first one: an item whose parent went is no deeper than others to it.
fn without_depth(line: String) -> String {
    match line.split_once(')') {
        Some((head, rest)) if head.starts_with("Numbered(") || head.starts_with("Bullet(") => format!("{} {rest}", head.split('(').next().unwrap_or(head)),
        _ => line,
    }
}

/// How many random rounds a test makes: all of them with `AZ_DOCX_LONG=1` (they were run before the landing), else every seventh.
fn rounds(all: usize) -> usize {
    if std::env::var_os("AZ_DOCX_LONG").is_some() {
        all
    } else {
        all / 7
    }
}

/// Numbers that are the same in every run.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

/// One thing a person does, somewhere.
fn anything(doc: &mut Document, dice: &mut Dice, n: usize) {
    let word = format!("w{n}x");
    if doc.blocks.is_empty() {
        doc.blocks.push(paragraph(&word));
        return;
    }
    let i = dice.below(doc.blocks.len());
    let len = doc.blocks.len();
    match dice.below(14) {
        0 => drop(doc.blocks.remove(i)),
        1 => {
            let b = doc.blocks.remove(i);
            let to = dice.below(len);
            doc.blocks.insert(to.min(doc.blocks.len()), b);
        }
        2 => doc.blocks.insert(i, paragraph(&word)),
        3 => doc.blocks.insert(i, Block::new([Kind::Bullet(0), Kind::Numbered(1), Kind::Heading(2), Kind::PageBreak][dice.below(4)].clone(), Vec::new())),
        4 if is_text_kind(&doc.blocks[i].kind) => {
            // Enter
            let text: Vec<char> = doc.blocks[i].text().chars().collect();
            let cut = dice.below(text.len() + 1);
            let mut second = doc.blocks[i].clone();
            let (mut at, mut left, mut right) = (0, Vec::new(), Vec::new());
            for run in doc.blocks[i].runs.clone() {
                let chars: Vec<char> = run.text.chars().collect();
                let here = cut.saturating_sub(at).min(chars.len());
                left.push(Run { text: chars[..here].iter().collect(), ..run.clone() });
                right.push(Run { text: chars[here..].iter().collect(), ..run });
                at += chars.len();
            }
            doc.blocks[i].runs = left;
            second.runs = right;
            doc.blocks.insert(i + 1, second);
        }
        5 if i + 1 < len && is_text_kind(&doc.blocks[i].kind) && is_text_kind(&doc.blocks[i + 1].kind) => {
            // Backspace
            let next = doc.blocks.remove(i + 1);
            doc.blocks[i].runs.extend(next.runs);
        }
        6 if is_text_kind(&doc.blocks[i].kind) => doc.blocks[i].kind = [Kind::Paragraph, Kind::Heading(1), Kind::Heading(4), Kind::Bullet(0), Kind::Numbered(0)][dice.below(5)].clone(),
        7 => {
            if let Some(r) = doc.blocks[i].runs.first_mut() {
                r.bold = !r.bold;
            }
        }
        8 => {
            if let Some(r) = doc.blocks[i].runs.last_mut() {
                r.link = if r.link.is_some() { None } else { Some("https://example.net/".into()) };
            }
        }
        9 => {
            if let Kind::Table(t) = &mut doc.blocks[i].kind {
                let r = dice.below(t.rows.len());
                match dice.below(4) {
                    0 if t.rows.len() > 1 => drop(t.rows.remove(r)),
                    1 => {
                        let row = vec![word; t.rows[r].len()];
                        t.rows.insert(r, row);
                    }
                    2 => t.rows.iter_mut().for_each(|row| row.insert(1.min(row.len()), word.clone())),
                    _ => t.rows[r][0] = word,
                }
            }
        }
        _ if is_text_kind(&doc.blocks[i].kind) => {
            // typing, in the middle or over something
            if doc.blocks[i].runs.is_empty() {
                doc.blocks[i].runs.push(Run::plain(""));
            }
            let r = dice.below(doc.blocks[i].runs.len());
            let run = &mut doc.blocks[i].runs[r];
            let chars: Vec<char> = run.text.chars().collect();
            let (a, b) = (dice.below(chars.len() + 1), dice.below(chars.len() + 1));
            let (a, b) = (a.min(b), a.max(b));
            run.text = chars[..a].iter().collect::<String>() + " " + &word + " " + &chars[b..].iter().collect::<String>();
        }
        _ => {}
    }
}

#[test]
fn whatever_a_person_does_the_file_keeps_the_rest() {
    let bytes = file();
    let before = opened(&bytes);
    let old = main_of(&bytes);
    // 3000 were run while this was written
    let seeds: u64 = std::env::var("AZ_DOCX_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(300);
    for seed in 1..=seeds {
        let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut after = before.clone();
        let steps = 1 + dice.below(6);
        for n in 0..steps {
            anything(&mut after, &mut dice, n);
        }
        let kept = save(&bytes, &before, &after, &STANDARD).expect("a save");
        assert!(matches!(kept.how, How::Changed | How::Same), "seed {seed}: {:?}, {}", kept.how, why_not(&bytes, &before, &after));
        let back = opened(&kept.bytes);
        let words_of = |d: &Document| d.blocks.iter().flat_map(|b| words(&text_of(b))).collect::<Vec<_>>();
        assert_eq!(words_of(&back), words_of(&after), "seed {seed}: the words in their order");
        let solid = |d: &Document| shape(d).into_iter().filter(|s| !s.ends_with(' ')).map(without_depth).collect::<Vec<_>>();
        assert_eq!(solid(&back), solid(&after), "seed {seed}");
        let main = main_of(&kept.bytes);
        roxmltree::Document::parse(&main).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        for mark in ["<w:sectPr", "headerReference", "footerReference", "Text in a box", "Table of Contents"] {
            assert_eq!(main.matches(mark).count(), old.matches(mark).count(), "seed {seed}: {mark}");
        }
        // what went with a text is named, and nothing is named that is still there
        for (mark, feature) in [("<w:sdt>", Feature::ContentControls), ("footnoteReference ", Feature::Notes), ("commentReference ", Feature::Comments), (":embed=", Feature::Pictures)] {
            let (had, has) = (old.matches(mark).count(), main.matches(mark).count());
            assert_eq!(had.saturating_sub(has), kept.lost.count(feature), "seed {seed}: {mark}");
        }
        assert!(main.contains("<w:sdt>") && (main.matches("<w:sdt>").count() == 2 || !after.blocks.iter().any(|b| b.text().contains("Name:") && b.text().contains("Miller"))), "seed {seed}: the controls\n{:?}\n{}", after.blocks.iter().filter(|b| b.text().contains("Miller")).collect::<Vec<_>>(), &main[main.find("Name:").unwrap_or(0)..]);
        assert_eq!(fields_nest(&main), 0, "seed {seed}: the fields");
        for (start, end) in [("<w:bookmarkStart", "<w:bookmarkEnd"), ("<w:commentRangeStart", "<w:commentRangeEnd")] {
            assert_eq!(main.matches(start).count(), main.matches(end).count(), "seed {seed}: {start}");
        }
        let cmp = patch::compare(&bytes, &kept.bytes).expect("two packages");
        assert!(cmp.missing.is_empty() && cmp.same.len() >= 9, "seed {seed}: {cmp:?}");
        // a note goes only with its text
        let had_note = after.blocks.iter().any(|b| text_of(b).contains("has a note") || text_of(b).contains("important"));
        assert!(!had_note || main.contains("footnoteReference"), "seed {seed}: the note");
    }
}

/// Real documents from a folder (`AZ_DOCX_IN`), changed at random. The results go to `AZ_DOCX_OUT` with the text they must have, for another
/// program to open. Run by hand: `AZ_DOCX_IN=in AZ_DOCX_OUT=out cargo test ... real_documents -- --ignored`.
#[test]
#[cfg_attr(not(feature = "real-documents"), ignore = "needs a folder of documents")]
fn real_documents_keep_everything() {
    let (Ok(from), Ok(to)) = (std::env::var("AZ_DOCX_IN"), std::env::var("AZ_DOCX_OUT")) else { panic!("AZ_DOCX_IN and AZ_DOCX_OUT") };
    let seeds: u64 = std::env::var("AZ_DOCX_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(200);
    std::fs::write(format!("{from}/fixture.docx"), file()).expect("written");
    let mut names: Vec<_> = std::fs::read_dir(&from).expect("a folder").flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "docx")).collect();
    names.sort();
    let mut wrong = Vec::new();
    for path in names {
        let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("?").to_string();
        let bytes = std::fs::read(&path).expect("a file");
        let before = opened(&bytes);
        let old = main_of(&bytes);
        println!("{name}: {} blocks", before.blocks.len());
        for seed in 1..=seeds {
            let mut dice = Dice((seed + name.len() as u64 * 7_919).wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let mut after = before.clone();
            for n in 0..1 + dice.below(8) {
                anything(&mut after, &mut dice, n);
            }
            let kept = save(&bytes, &before, &after, &STANDARD).expect("a save");
            let main = main_of(&kept.bytes);
            let back = opened(&kept.bytes);
            let words_of = |d: &Document| d.blocks.iter().flat_map(|b| words(&text_of(b))).collect::<Vec<_>>();
            let mut say = |what: String| wrong.push(format!("{name} seed {seed}: {what}"));
            if !matches!(kept.how, How::Changed | How::Same) {
                say(format!("written as {:?}, {}", kept.how, why_not(&bytes, &before, &after)));
            }
            if words_of(&back) != words_of(&after) {
                say("other words".into());
            }
            if let Err(e) = roxmltree::Document::parse(&main) {
                say(format!("no XML: {e}"));
            }
            for mark in ["<w:sectPr", "headerReference", "footerReference", "<w:txbxContent"] {
                if main.matches(mark).count() != old.matches(mark).count() {
                    say(format!("{mark} {} of {}", main.matches(mark).count(), old.matches(mark).count()));
                }
            }
            if fields_nest(&main) != fields_nest(&old) {
                say("the fields".into());
            }
            for (start, end) in [("<w:bookmarkStart", "<w:bookmarkEnd"), ("<w:commentRangeStart", "<w:commentRangeEnd")] {
                if main.matches(start).count() != main.matches(end).count() {
                    say(start.into());
                }
            }
            for (mark, feature) in [("footnoteReference ", Feature::Notes), ("endnoteReference ", Feature::Notes), ("commentReference ", Feature::Comments), ("<w:sdt>", Feature::ContentControls), ("instrText", Feature::Fields)] {
                if main.matches(mark).count() < old.matches(mark).count() && kept.lost.count(feature) == 0 {
                    say(format!("{mark} went without a word"));
                }
            }
            let cmp = patch::compare(&bytes, &kept.bytes).expect("two packages");
            if !cmp.missing.is_empty() {
                say(format!("{cmp:?}"));
            }
            if seed <= 12 {
                std::fs::write(format!("{to}/{name}-{seed}.docx"), &kept.bytes).expect("written");
                std::fs::write(format!("{to}/{name}-{seed}.want"), words_of(&after).join("\n")).expect("written");
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
}

// ---- what the reviews attacked ----

/// `bytes` with more parts, relationships of the main part and content types.
fn with_parts(bytes: &[u8], parts: &[(&str, &[u8])], rels: &str, types: &str) -> Vec<u8> {
    let info = patch::listing(bytes).expect("a package");
    let mut set = patch::Patch::default();
    for (name, content) in parts {
        set.set(name, content.to_vec(), &info);
    }
    for (name, end, more) in [("word/_rels/document.xml.rels", "</Relationships>", rels), ("[Content_Types].xml", "</Types>", types)] {
        let old = String::from_utf8(read_part(bytes, name, 1 << 24).expect("a part")).expect("UTF-8");
        set.set(name, old.replace(end, &format!("{more}{end}")).into_bytes(), &info);
    }
    patch::apply(bytes, &set).expect("a file")
}

fn p(text: &str) -> String {
    format!(r#"<w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#)
}

fn tc(pr: &str, inner: &str) -> String {
    format!(r#"<w:tc><w:tcPr><w:tcW w:w="2222" w:type="dxa"/>{pr}</w:tcPr>{inner}</w:tc>"#)
}

fn tr(cells: &[String]) -> String {
    format!("<w:tr>{}</w:tr>", cells.concat())
}

fn tbl(pr: &str, columns: usize, rows: &[String]) -> String {
    format!(r#"<w:tbl><w:tblPr><w:tblStyle w:val="Tabellenraster"/><w:tblW w:w="0" w:type="auto"/>{pr}</w:tblPr><w:tblGrid>{}</w:tblGrid>{}</w:tbl>"#, r#"<w:gridCol w:w="2222"/>"#.repeat(columns), rows.concat())
}

const NOTE: &str = r#"<w:p><w:r><w:t>A paragraph with a note</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r></w:p>"#;

/// Saves and gives what came out, without an opinion.
fn save_of(bytes: &[u8], change: impl FnOnce(&mut Document)) -> (Kept, String, Document) {
    let before = opened(bytes);
    let mut after = before.clone();
    change(&mut after);
    let kept = save(bytes, &before, &after, &STANDARD).expect("a save");
    let main = main_of(&kept.bytes);
    (kept, main, after)
}

#[test]
fn attack_a_row_in_a_content_control_goes() {
    // a repeating section of Word: every row in a control of its own
    let row = |t: &str| tr(&[tc("", &p(t)), tc("", &p("x"))]);
    let held = |t: &str| format!(r#"<w:sdt><w:sdtPr><w:id w:val="77"/></w:sdtPr><w:sdtContent>{}</w:sdtContent></w:sdt>"#, row(t));
    let bytes = package_of(&format!("{NOTE}{}{}", tbl("", 2, &[row("head"), held("one"), row("two")]), p("End")));
    let (kept, main, _) = save_of(&bytes, |d| drop(table_of(d).rows.remove(1)));
    assert_eq!((kept.how, main.contains("footnoteReference")), (How::Changed, true), "lost: {:?}", kept.lost);
}

#[test]
fn attack_a_line_like_the_caption_of_the_table_is_typed_above_it() {
    let table = tbl(r#"<w:tblCaption w:val="Revenue 2025"/>"#, 2, &[tr(&[tc("", &p("a")), tc("", &p("b"))])]);
    let bytes = package_of(&format!("{NOTE}{table}{}", p("End")));
    let (kept, main, _) = save_of(&bytes, |d| {
        let i = find(d, "a\nb");
        d.blocks.insert(i, paragraph("Revenue 2025"));
    });
    assert_eq!((kept.how, main.contains("footnoteReference")), (How::Changed, true), "lost: {:?}", kept.lost);
}

#[test]
fn attack_a_pasted_control_character_does_not_cost_the_file() {
    let mut wrong = Vec::new();
    for c in ['\u{b}', '\u{c}', '\u{1}', '\u{FFFE}', '\r'] {
        let (kept, main, _) = save_of(&file(), |d| retype(d, "The very last", &format!("line one{c}line two The very last")));
        if kept.how != How::Changed || !main.contains("footnoteReference") {
            wrong.push(format!("{c:?}: {:?}, {} kinds of things lost", kept.how, kept.lost.dropped.len()));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("; "));
}

/// A table whose second row has things in it that no editor cell shows, and a first row with the cell `odd`.
fn table_with(odd: &str) -> String {
    let nested = tbl("", 1, &[tr(&[tc("", &p("NESTED WORDS"))])]);
    let rows = [
        tr(&[tc("", odd), tc("", &p("plain"))]),
        tr(&[tc(r#"<w:shd w:val="clear" w:color="auto" w:fill="ABCDEF"/>"#, &format!("{}{nested}<w:p/>", p("beside it"))), tc("", &p("other"))]),
    ];
    format!("{}{}{}", p("Start"), tbl("", 2, &rows), p("End"))
}

/// Types into the first cell of the first table and looks at the rest of the table.
fn odd_cell(name: &str, odd: &str, typed: &str) -> Vec<String> {
    let bytes = package_of(&table_with(odd));
    let mut shown = String::new();
    let (kept, main, _) = save_of(&bytes, |d| {
        shown = table_of(d).rows[0][0].clone();
        table_of(d).rows[0][0] = if typed.is_empty() { format!("{shown} more") } else { typed.to_string() };
    });
    let mut wrong = Vec::new();
    for (what, there) in [("the nested table", main.contains("NESTED WORDS")), ("the shading of another cell", main.contains("ABCDEF")), ("the widths", main.contains("2222")), ("a hidden line", !odd.contains("SUB ITEM") || main.contains("SUB ITEM"))] {
        if !there {
            wrong.push(what);
        }
    }
    if wrong.is_empty() {
        return Vec::new();
    }
    vec![format!("{name}: shown {shown:?}, {:?}, gone: {}, lost says {:?}", kept.how, wrong.join(", "), kept.lost.dropped)]
}

#[test]
fn attack_a_cell_the_reader_shows_in_another_way_costs_the_table() {
    let item = |level: u8, t: &str| format!(r#"<w:p><w:pPr><w:pStyle w:val="Listenabsatz"/><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="3"/></w:numPr></w:pPr><w:r><w:t>{t}</w:t></w:r></w:p>"#);
    let ff = |data: &str, code: &str| format!(r#"<w:p><w:r><w:fldChar w:fldCharType="begin"><w:ffData><w:name w:val="F"/><w:enabled/>{data}</w:ffData></w:fldChar></w:r><w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t xml:space="preserve"> label</w:t></w:r></w:p>"#);
    let mut wrong = Vec::new();
    wrong.extend(odd_cell("two list levels", &format!("{}{}", item(0, "Top item"), item(1, "SUB ITEM")), ""));
    wrong.extend(odd_cell("a tick from Insert > Symbol", r#"<w:p><w:r><w:sym w:font="Wingdings" w:char="F0FC"/></w:r></w:p>"#, "no"));
    wrong.extend(odd_cell("a tick and a word", r#"<w:p><w:r><w:sym w:font="Wingdings" w:char="F0FC"/></w:r><w:r><w:t xml:space="preserve"> done</w:t></w:r></w:p>"#, ""));
    wrong.extend(odd_cell("a letter in the Symbol font", "<w:p><w:r><w:rPr><w:rFonts w:ascii=\"Symbol\" w:hAnsi=\"Symbol\"/></w:rPr><w:t>\u{F06D}</w:t></w:r><w:r><w:t>m</w:t></w:r></w:p>", ""));
    wrong.extend(odd_cell("a check box of a form", &ff(r#"<w:checkBox><w:sizeAuto/><w:default w:val="1"/></w:checkBox>"#, "FORMCHECKBOX"), ""));
    wrong.extend(odd_cell("a list of a form", &ff(r#"<w:ddList><w:listEntry w:val="Red"/><w:listEntry w:val="Blue"/></w:ddList>"#, "FORMDROPDOWN"), ""));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn attack_one_cell_of_a_table_with_a_row_that_begins_later() {
    // gridBefore, and a merge downwards in the columns behind it
    let before = |cells: &[String]| format!(r#"<w:tr><w:trPr><w:gridBefore w:val="1"/><w:wBefore w:w="2222" w:type="dxa"/></w:trPr>{}</w:tr>"#, cells.concat());
    let rows = [
        before(&[tc(r#"<w:vMerge w:val="restart"/>"#, &p("tall")), tc("", &p("right"))]),
        tr(&[tc("", &p("left")), tc("<w:vMerge/>", "<w:p/>"), tc(r#"<w:shd w:val="clear" w:color="auto" w:fill="ABCDEF"/>"#, NOTE)]),
    ];
    let bytes = package_of(&format!("{}{}{}", p("Start"), tbl("", 3, &rows), p("End")));
    let mut shown = Vec::new();
    let (kept, main, _) = save_of(&bytes, |d| {
        shown = table_of(d).rows.clone();
        let cell = table_of(d).rows.iter_mut().flatten().find(|c| *c == "right").expect("a cell");
        *cell = "right side".into();
    });
    assert!(main.contains("vMerge") && main.contains("ABCDEF") && main.contains("footnoteReference"), "shown {shown:?} how {:?} lost {:?}", kept.how, kept.lost);
}

#[test]
fn attack_much_is_written_into_a_document_with_two_sections() {
    let mut b = String::new();
    for n in 0..20 {
        b.push_str(&p(&format!("Old paragraph alpha{n} of the template")));
        if n == 9 {
            b.push_str(&format!(r#"<w:p><w:pPr>{}</w:pPr><w:r><w:t>Last of the first section</w:t></w:r></w:p>"#, SECT.replace("rId4", "rId9")));
            b.push_str(&format!(r#"<w:sdt><w:sdtPr><w:id w:val="78"/></w:sdtPr><w:sdtContent>{}</w:sdtContent></w:sdt>"#, p("Words in a control")));
        }
    }
    let bytes = package_of(&b);
    let (kept, main, after) = save_of(&bytes, |d| {
        let mut out = Vec::new();
        for (i, block) in d.blocks.drain(..).enumerate() {
            out.push(block);
            for k in 0..100 {
                out.push(paragraph(&format!("New words number{i}x{k} that were typed")));
            }
        }
        d.blocks = out;
    });
    assert_eq!(kept.how, How::Changed);
    assert_eq!(shape(&opened(&kept.bytes)), shape(&after));
    let at = |t: &str| main.find(t).unwrap_or_else(|| panic!("{t} is gone"));
    assert!(at("alpha9 of") < at("rId9") && at("rId9") < at("alpha10 of"), "the section ends where it ended: alpha9 {} section {} alpha10 {}", at("alpha9 of"), at("rId9"), at("alpha10 of"));
    let control = &main[at("<w:id w:val=\"78\"/>")..at("</w:sdtContent>")];
    assert!(control.contains("Words in a control"), "the control has its text: {control}");
}

#[test]
fn attack_a_chart_that_goes_with_the_body_is_named() {
    // the way that writes the body new: here because of the caption
    let chart = r#"<w:p><w:r><w:t>The chart</w:t></w:r><w:r><w:drawing><wp:inline><wp:extent cx="9525" cy="9525"/><wp:docPr id="50" name="Chart"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="rId70"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#;
    let nested = tbl("", 1, &[tr(&[tc("", &p("NESTED WORDS"))])]);
    let table = tbl(r#"<w:tblCaption w:val="Revenue 2025"/>"#, 2, &[tr(&[tc("", &format!("{}{nested}<w:p/>", p("a"))), tc("", &p("b"))])]);
    let bytes = with_parts(
        &package_of(&format!("{chart}{table}{}", p("End"))),
        &[("word/charts/chart1.xml", br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"/>"#)],
        r#"<Relationship Id="rId70" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="charts/chart1.xml"/>"#,
        r#"<Override PartName="/word/charts/chart1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/>"#,
    );
    let (kept, main, _) = save_of(&bytes, |d| {
        let i = find(d, "a\nb");
        d.blocks.insert(i, paragraph("Revenue 2025"));
    });
    assert!(main.contains("c:chart ") || kept.lost.count(Feature::Charts) > 0, "how {:?}, the chart is gone, lost says {:?}, nested table there: {}", kept.how, kept.lost, main.contains("NESTED WORDS"));
}

#[test]
fn attack_what_a_row_had_and_no_cell_showed_is_named() {
    let nested = tbl("", 1, &[tr(&[tc("", &p("NESTED WORDS"))])]);
    let bytes = package_of(&format!("{}{}{}", p("Start"), tbl("", 2, &[tr(&[tc("", &p("a")), tc("", &p("b"))]), tr(&[tc("", &format!("{nested}<w:p/>")), tc("", "<w:p/>")]), tr(&[tc("", &p("c")), tc("", &p("d"))])]), p("End")));
    let (kept, main, _) = save_of(&bytes, |d| {
        assert_eq!(table_of(d).rows[1], ["", ""], "the row looks empty");
        table_of(d).rows.remove(1);
    });
    assert!(main.contains("NESTED WORDS") || !kept.lost.is_empty(), "how {:?}, words the person never saw are gone and lost says nothing", kept.how);
}

#[test]
fn attack_a_list_item_with_a_blank_behind_an_empty_paragraph() {
    let item = |t: &str| format!(r#"<w:p><w:pPr><w:pStyle w:val="Listenabsatz"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="3"/></w:numPr></w:pPr><w:r><w:t xml:space="preserve">{t}</w:t></w:r></w:p>"#);
    let bytes = package_of(&format!("{}<w:p/>{}{}{}", p("Who was there"), item(" "), item("Somebody"), p("End")));
    let (kept, _, after) = save_of(&bytes, |d| {
        let i = d.blocks.iter().position(|b| matches!(b.kind, Kind::Numbered(_))).expect("an item");
        d.blocks[i].runs = vec![Run::plain("Ada")];
    });
    assert_eq!(shape(&opened(&kept.bytes)).into_iter().map(without_depth).collect::<Vec<_>>(), shape(&after).into_iter().map(without_depth).collect::<Vec<_>>());
}

#[test]
fn attack_another_prefix_and_a_comment_goes() {
    let bytes = file();
    let info = patch::listing(&bytes).expect("a package");
    let mut set = patch::Patch::default();
    let main = main_of(&bytes).replace("<w:", "<ns0:").replace("</w:", "</ns0:").replace(" w:", " ns0:").replace("xmlns:w=", "xmlns:ns0=");
    set.set("word/document.xml", main.into_bytes(), &info);
    let bytes = patch::apply(&bytes, &set).expect("a file");
    let (kept, main, after) = save_of(&bytes, |d| {
        let i = find(d, "Somebody said");
        d.blocks.remove(i);
        d.blocks.push(paragraph("typed at the end"));
    });
    assert_eq!(kept.how, How::Changed);
    assert_eq!(shape(&opened(&kept.bytes)), shape(&after));
    assert!(main.contains("commentReference") || kept.lost.count(Feature::Comments) == 1, "the comment is gone and lost says {:?}", kept.lost);
}

#[test]
fn attack_a_cell_of_lines_in_a_document_opened_again() {
    // the document is kept as Markdown: a cell is one line without blanks at its ends
    let cell = format!("{}{}<w:p/>", p("Strom"), p("und Wasser"));
    let bytes = package_of(&format!("{}{}{}", p("Start"), tbl("", 2, &[tr(&[tc("", &cell), tc("", &p("b"))])]), p("End")));
    let mut before = opened(&bytes);
    for c in table_of(&mut before).rows.iter_mut().flatten() {
        *c = c.replace('\n', " ").trim().to_string();
    }
    let mut after = before.clone();
    table_of(&mut after).rows[0][0] = "Strom und Warmwasser".into();
    let kept = save(&bytes, &before, &after, &STANDARD).expect("a save");
    let got = table_of(&mut opened(&kept.bytes)).rows[0][0].clone();
    assert_eq!((kept.how, got.trim_end()), (How::Changed, "Strom\nund Warmwasser"));
}

#[test]
fn attack_a_paragraph_of_ornaments_goes_or_changes() {
    let sym = r#"<w:r><w:sym w:font="Wingdings" w:char="F076"/></w:r>"#;
    let bytes = package_of(&format!("{}<w:p>{sym}{sym}{sym}</w:p>{}", p("Before"), p("After")));
    let shown = shape(&opened(&bytes));
    assert_eq!(shown.len(), 3, "{shown:?}");
    let (kept, _, after) = save_of(&bytes, |d| drop(d.blocks.remove(1)));
    assert_eq!(shape(&opened(&kept.bytes)), shape(&after), "deleted");
    let (kept, _, after) = save_of(&bytes, |d| d.blocks[1].runs = vec![Run::plain("* * *")]);
    assert_eq!(shape(&opened(&kept.bytes)), shape(&after), "typed over");
}

#[test]
fn attack_hidden_text_by_a_style_in_a_cell() {
    let bytes = package_of(&table_with(r#"<w:p><w:r><w:t>seen</w:t></w:r><w:r><w:rPr><w:rStyle w:val="Hid"/></w:rPr><w:t xml:space="preserve"> SECRET</w:t></w:r></w:p>"#));
    let info = patch::listing(&bytes).expect("a package");
    let mut set = patch::Patch::default();
    let styles = String::from_utf8(read_part(&bytes, "word/styles.xml", 1 << 20).expect("styles")).expect("UTF-8");
    set.set("word/styles.xml", styles.replace("</w:styles>", r#"<w:style w:type="character" w:styleId="Hid"><w:name w:val="Hid"/><w:rPr><w:vanish/></w:rPr></w:style></w:styles>"#).into_bytes(), &info);
    let bytes = patch::apply(&bytes, &set).expect("a file");
    let mut shown = String::new();
    let (kept, main, _) = save_of(&bytes, |d| {
        shown = table_of(d).rows[0][0].clone();
        table_of(d).rows[0][0].push_str(" more");
    });
    assert!(main.contains("SECRET") && main.contains("NESTED WORDS") && main.contains("ABCDEF"), "shown {shown:?} {:?} lost {:?}", kept.how, kept.lost);
}

/// Every range that begins ends, and the other way round; every comment that has a range has its mark.
fn ranges_whole(main: &str) -> Vec<String> {
    let ids = |name: &str| -> Vec<String> {
        let mut out: Vec<String> = main.split(&format!("<w:{name} ")).skip(1).map(|x| wml::attr_in(&format!("<w:{name} {}", &x[..=x.find('>').expect("a tag")]).replace("/>", ">").replace('>', "/>"), "id").unwrap_or_default()).collect();
        out.sort();
        out
    };
    let mut wrong = Vec::new();
    for (a, b) in [("bookmarkStart", "bookmarkEnd"), ("commentRangeStart", "commentRangeEnd"), ("moveToRangeStart", "moveToRangeEnd"), ("moveFromRangeStart", "moveFromRangeEnd")] {
        if ids(a) != ids(b) {
            wrong.push(format!("{a} {:?} {b} {:?}", ids(a), ids(b)));
        }
    }
    if ids("commentRangeEnd") != ids("commentReference") {
        wrong.push(format!("comments {:?} marks {:?}", ids("commentRangeEnd"), ids("commentReference")));
    }
    wrong
}

/// A comment and a bookmark over three paragraphs, a second comment inside, a field over two paragraphs, a moved paragraph.
fn ranged() -> String {
    let mark = |id: u32| format!(r#"<w:commentRangeEnd w:id="{id}"/><w:r><w:commentReference w:id="{id}"/></w:r>"#);
    [
        p("Before all of it"),
        format!(r#"<w:p><w:r><w:t xml:space="preserve">First has </w:t></w:r><w:commentRangeStart w:id="1"/><w:bookmarkStart w:id="4" w:name="over"/><w:r><w:t>the beginning</w:t></w:r></w:p>"#),
        format!(r#"<w:p><w:r><w:t xml:space="preserve">Second has </w:t></w:r><w:commentRangeStart w:id="2"/><w:r><w:t>a remark of its own</w:t></w:r>{}<w:r><w:t xml:space="preserve"> inside</w:t></w:r></w:p>"#, mark(2)),
        format!(r#"<w:p><w:r><w:t>Third ends it</w:t></w:r><w:bookmarkEnd w:id="4"/>{}<w:r><w:t xml:space="preserve"> and goes on</w:t></w:r></w:p>"#, mark(1)),
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> INDEX \c 2 </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Apple, 1</w:t></w:r></w:p>"#.to_string(),
        r#"<w:p><w:r><w:t>Banana, 2</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#.to_string(),
        r#"<w:p><w:r><w:t xml:space="preserve">Dear </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> IF </w:instrText></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> MERGEFIELD Sex </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>f</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:instrText xml:space="preserve"> = "f" "Madam" "Sir" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Madam</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t xml:space="preserve"> Smith</w:t></w:r></w:p>"#.to_string(),
        r#"<w:moveToRangeStart w:id="20" w:author="A" w:name="move1"/><w:p><w:pPr><w:rPr><w:moveTo w:id="21" w:author="A"/></w:rPr></w:pPr><w:moveTo w:id="22" w:author="A"><w:r><w:t>Moved to here</w:t></w:r></w:moveTo></w:p><w:moveToRangeEnd w:id="20"/>"#.to_string(),
        p("Between the places"),
        r#"<w:moveFromRangeStart w:id="23" w:author="A" w:name="move1"/><w:p><w:pPr><w:rPr><w:moveFrom w:id="24" w:author="A"/></w:rPr></w:pPr><w:moveFrom w:id="25" w:author="A"><w:r><w:t>Moved to here</w:t></w:r></w:moveFrom></w:p><w:moveFromRangeEnd w:id="23"/>"#.to_string(),
        format!(r#"<w:p><w:pPr><w:pStyle w:val="Listenabsatz"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="3"/></w:numPr></w:pPr><w:r><w:br w:type="page"/><w:t>Item on a new page</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r><w:r>{}</w:r></w:p>"#, drawing("rId7", 3)),
        r#"<w:p><w:pPr><w:pStyle w:val="berschrift1"/></w:pPr><w:r><w:br w:type="page"/><w:t>Head on a new page</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r></w:p>"#.to_string(),
        format!(r#"<w:p><w:pPr>{}</w:pPr><w:r><w:t>Ends section one</w:t></w:r></w:p>"#, SECT.replace("rId4", "rId9")),
        p("Middle section text"),
        format!(r#"<w:p><w:pPr>{}</w:pPr></w:p>"#, SECT.replace("rId4", "rId9").replace("16838", "16839")),
        p("Same text"), p("Same text"), p("Same text"),
        p("The end of it"),
    ]
    .concat()
}

#[test]
fn attack_random_edits_of_ranges_fields_and_sections() {
    let bytes = package_of(&ranged());
    let before = opened(&bytes);
    let old = main_of(&bytes);
    assert!(ranges_whole(&old).is_empty());
    let mut wrong: Vec<String> = Vec::new();
    let mut dice = Dice(0x1234_5678_9ABC_DEF1);
    for round in 0..rounds(700) {
        let mut after = before.clone();
        for n in 0..1 + dice.below(5) {
            anything(&mut after, &mut dice, n);
        }
        let kept = save(&bytes, &before, &after, &STANDARD).expect("a save");
        let main = main_of(&kept.bytes);
        let mut say = Vec::new();
        if matches!(kept.how, How::Body | How::New) {
            let made = change(&bytes, &before, &after, &docx_read::read(&bytes, &STANDARD).expect("read").document.images, How::Changed);
            let detail = match made {
                Ok(made) => {
                    let (got, want) = (shape(&opened(&made.0)), shape(&after));
                    let at = got.iter().zip(&want).position(|(a, b)| a != b).unwrap_or(0);
                    format!("got {:?} want {:?}", &got[at.saturating_sub(2)..(at + 4).min(got.len())], &want[at.saturating_sub(2)..(at + 4).min(want.len())])
                }
                Err(e) => format!("{e:?}"),
            };
            say.push(format!("{:?}: {detail}", kept.how));
        } else {
            say.extend(ranges_whole(&main));
            say.extend(refused_by_word(&main));
            let (got, want): (Vec<String>, Vec<String>) = (shape(&opened(&kept.bytes)).into_iter().map(without_depth).collect(), shape(&after).into_iter().filter(|l| !matches!(l.trim(), "Paragraph" | "Heading(1)" | "Heading(2)" | "Heading(4)" | "Bullet(0)" | "Numbered(0)" | "Numbered(1)")).map(without_depth).collect());
            let shown = want.iter().filter(|l| *l == "picture").count();
            let got: Vec<String> = if got.iter().filter(|l| *l == "picture").count() > shown && shown == 0 { got.into_iter().filter(|l| l != "picture").collect() } else { got };
            let no_break = |l: &Vec<String>| l.iter().filter(|x| *x != "break").cloned().collect::<Vec<_>>();
            if no_break(&got) != no_break(&want) {
                say.push(format!("other text:\n got {got:?}\nwant {want:?}"));
            }
            if main.matches("<w:sectPr").count() != 3 {
                say.push("a section".into());
            }
            if fields_nest(&main) != fields_nest(&old) {
                say.push("fields".into());
            }
        }
        if !say.is_empty() {
            wrong.push(format!("round {round}: {}", say.join(" | ")));
        }
    }
    assert!(wrong.is_empty(), "{} of 700\n{}", wrong.len(), wrong.iter().take(6).map(|w| w.chars().take(1200).collect::<String>()).collect::<Vec<_>>().join("\n"));
}

/// A table of rows of other widths, merges in both directions, a nested table, controls around a cell and two rows, a note.
fn hard_table(row_held: bool) -> String {
    let held = |id: u32, inner: &str| if id == 90 && !row_held { inner.to_string() } else { format!(r#"<w:sdt><w:sdtPr><w:id w:val="{id}"/></w:sdtPr><w:sdtContent>{inner}</w:sdtContent></w:sdt>"#) };
    let nested = tbl("", 1, &[tr(&[tc("", &p("NESTED WORDS"))])]);
    let shade = |c: &str| format!(r#"<w:shd w:val="clear" w:color="auto" w:fill="{c}"/>"#);
    tbl(
        "",
        4,
        &[
            tr(&[tc(&shade("AAAAAA"), &p("h1")), tc(&shade("AAAAAA"), &p("h2")), tc(&shade("AAAAAA"), &p("h3")), tc(&shade("AAAAAA"), &p("h4"))]),
            tr(&[tc(r#"<w:vMerge w:val="restart"/>"#, &p("tall")), tc(r#"<w:gridSpan w:val="2"/>"#, &p("wide")), tc("", &format!("{}{nested}<w:p/>", p("holds")))]),
            held(90, &tr(&[tc("<w:vMerge/>", "<w:p/>"), held(91, &tc("", &p("held"))), tc("", NOTE), tc("", &format!("{}{}", p("line one"), p("line two")))])),
            tr(&[tc("<w:vMerge/>", "<w:p/>"), tc("", &p("b2")), tc("", &p("b3")), tc("", &p("b4"))]),
            tr(&[tc(r#"<w:gridSpan w:val="3"/><w:vMerge w:val="restart"/>"#, &p("block")), tc("", &p("c4"))]),
            tr(&[tc(r#"<w:gridSpan w:val="3"/><w:vMerge/>"#, "<w:p/>"), tc("", &p("d4"))]),
            tr(&[tc("", &p("short"))]),
        ],
    )
}

#[test]
fn attack_random_edits_of_a_hard_table() {
    random_table_edits(false);
}

#[test]
fn attack_random_edits_of_a_hard_table_with_a_row_in_a_control() {
    random_table_edits(true);
}

fn random_table_edits(row_held: bool) {
    let bytes = package_of(&format!("{}{}{}", p("Start"), hard_table(row_held), p("End")));
    let before = opened(&bytes);
    let mut wrong: Vec<String> = Vec::new();
    let mut dice = Dice(0x0F0F_1234_5678_9ABD);
    for round in 0..rounds(700) {
        let mut after = before.clone();
        let (mut removed, mut did) = (false, Vec::new());
        let t = table_of(&mut after);
        let width = t.rows.iter().map(Vec::len).max().unwrap_or(0);
        for r in &mut t.rows {
            if dice.below(2) == 0 {
                r.resize(width, String::new());
            }
        }
        for n in 0..1 + dice.below(4) {
            let (rows, width) = (t.rows.len(), t.rows.iter().map(Vec::len).max().unwrap_or(0));
            let r = dice.below(rows);
            match dice.below(7) {
                0 if rows > 1 => {
                    drop(t.rows.remove(r));
                    removed = true;
                    did.push(format!("row {r} removed"));
                }
                1 => {
                    t.rows.insert(r, (0..width).map(|c| format!("n{n}r{c}")).collect());
                    did.push(format!("row at {r}"));
                }
                2 if width > 1 => {
                    let c = dice.below(width);
                    t.rows.iter_mut().filter(|x| x.len() > c).for_each(|x| drop(x.remove(c)));
                    removed = true;
                    did.push(format!("column {c} removed"));
                }
                3 => {
                    let c = dice.below(width + 1);
                    t.rows.iter_mut().enumerate().for_each(|(i, x)| if x.len() >= c { x.insert(c, format!("n{n}c{i}")) });
                    did.push(format!("column at {c}"));
                }
                4 if rows > 1 => {
                    let row = t.rows.remove(r);
                    let to = dice.below(rows);
                    t.rows.insert(to.min(rows - 1), row);
                    removed = true;
                    did.push(format!("row {r} to {to}"));
                }
                _ => {
                    let c = dice.below(t.rows[r].len().max(1));
                    if let Some(cell) = t.rows[r].get_mut(c) {
                        *cell = format!("{cell} t{n}t").trim().to_string();
                        did.push(format!("typed at {r},{c}"));
                    }
                }
            }
        }
        if t.rows.iter().all(Vec::is_empty) {
            continue;
        }
        let kept = save(&bytes, &before, &after, &STANDARD).expect("a save");
        let main = main_of(&kept.bytes);
        let mut say = Vec::new();
        if matches!(kept.how, How::Body | How::New) {
            say.push(format!("{:?}: {}", kept.how, why_not(&bytes, &before, &after).lines().next().unwrap_or_default()));
        }
        say.extend(refused_by_word(&main));
        let full = |d: &mut Document| -> Vec<Vec<String>> {
            let rows = &table_of(d).rows;
            let w = rows.iter().map(Vec::len).max().unwrap_or(0);
            rows.iter().map(|r| (0..w).map(|c| r.get(c).cloned().unwrap_or_default().trim().to_string()).collect()).collect()
        };
        let (got, want) = (full(&mut opened(&kept.bytes)), full(&mut after));
        if got.iter().flatten().filter(|c| !c.is_empty()).collect::<Vec<_>>() != want.iter().flatten().filter(|c| !c.is_empty()).collect::<Vec<_>>() {
            say.push(format!("other cells\n got {got:?}\nwant {want:?}"));
        }
        if !removed && !(main.contains("NESTED WORDS") && main.contains("footnoteReference") && main.contains(r#"<w:id w:val="91"/>"#)) {
            say.push(format!("nothing was removed and hidden things are gone, lost {:?}", kept.lost.dropped));
        }
        if !say.is_empty() {
            wrong.push(format!("round {round} ({}): {}", did.join(", "), say.join(" | ")));
        }
    }
    let count = wrong.len();
    let broken = wrong.iter().filter(|w| w.contains("Malformed")).count();
    wrong.sort_by_key(|w| w.contains("Malformed"));
    assert!(wrong.is_empty(), "{count} of 700, {broken} of them because the XML was broken\n{}", wrong.iter().take(8).map(|w| w.chars().take(1100).collect::<String>()).collect::<Vec<_>>().join("\n"));
}

#[test]
fn attack_a_block_of_another_file_in_the_document() {
    // altChunk: a report generator puts the text into a part of its own, and Word takes it in when it opens the file
    let bytes = with_parts(
        &package_of(&format!(r#"{}<w:altChunk r:id="rId80"/>{}"#, p("Before the piece"), p("After the piece"))),
        &[("word/piece.txt", b"Words from the piece")],
        r#"<Relationship Id="rId80" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="piece.txt"/>"#,
        r#"<Default Extension="txt" ContentType="text/plain"/>"#,
    );
    let shown = shape(&opened(&bytes));
    let Some(i) = shown.iter().position(|l| l.contains("from the piece")) else { return };
    let (kept, _, after) = save_of(&bytes, |d| d.blocks[i].runs = vec![Run::plain("Words changed in the piece")]);
    assert_eq!(shape(&opened(&kept.bytes)), shape(&after), "changed");
    let (kept, _, after) = save_of(&bytes, |d| drop(d.blocks.remove(i)));
    assert_eq!(shape(&opened(&kept.bytes)), shape(&after), "deleted");
}

#[test]
fn attack_backspace_before_text_that_begins_with_a_break() {
    // Ctrl+Enter in Word puts the page break into the heading or the list item behind it: the editor does not show it there
    let head = r#"<w:p><w:pPr><w:pStyle w:val="berschrift1"/></w:pPr><w:r><w:br w:type="page"/></w:r><w:r><w:t>Chapter two</w:t></w:r></w:p>"#;
    let item = r#"<w:p><w:pPr><w:pStyle w:val="Listenabsatz"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="3"/></w:numPr></w:pPr><w:r><w:br w:type="page"/><w:t>Chapter two</w:t></w:r></w:p>"#;
    let column = r#"<w:p><w:r><w:t>The left column</w:t></w:r><w:r><w:br w:type="column"/></w:r><w:r><w:t>Chapter two</w:t></w:r></w:p>"#;
    let mut wrong = Vec::new();
    for (name, xml) in [("a heading", head), ("a list item", item), ("a column", column)] {
        let bytes = package_of(&format!("{NOTE}{xml}{}", p("End")));
        let (kept, main, _) = save_of(&bytes, |d| {
            let i = find(d, "Chapter two");
            let next = d.blocks.remove(i);
            d.blocks[i - 1].runs.extend(next.runs);
        });
        if kept.how != How::Changed || !main.contains("footnoteReference") {
            wrong.push(format!("{name}: {:?}, lost {:?}", kept.how, kept.lost.dropped));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("; "));
}

#[test]
fn attack_a_thousand_paragraphs_change_and_a_section_is_between_them() {
    // a name that is replaced everywhere, or a year of work on one file: more than MAX_STEPS steps
    let mut b = String::new();
    for n in 0..1_200 {
        b.push_str(&if n % 10 == 0 { p(&format!("Chapter number{n}")) } else { p(&format!("Then Anna{} said sentence{n} of the book", "")) });
        if n == 600 {
            b.push_str(&format!(r#"<w:p><w:pPr>{}</w:pPr><w:r><w:t>Last of part one</w:t></w:r></w:p>"#, SECT.replace("rId4", "rId9")));
        }
        if n % 100 == 55 {
            b.push_str(&NOTE.replace("A paragraph", &format!("A paragraph{n}")));
        }
    }
    let bytes = package_of(&b);
    let (kept, main, after) = save_of(&bytes, |d| {
        for r in d.blocks.iter_mut().flat_map(|b| b.runs.iter_mut()) {
            r.text = r.text.replace("Anna", "Eva");
        }
    });
    assert_eq!(kept.how, How::Changed);
    assert_eq!(shape(&opened(&kept.bytes)), shape(&after));
    let at = |t: &str| main.find(t).unwrap_or_else(|| panic!("{t} is gone"));
    assert!(at("sentence599 ") < at("rId9") && at("rId9") < at("sentence601 "), "the section ends where it ended: {} {} {}", at("sentence599 "), at("rId9"), at("sentence601 "));
}

/// What makes Word say that a file has unreadable content: a row without a cell, a cell that does not end with a paragraph, a table without a
/// row, a control without content, an id that is there twice.
fn refused_by_word(main: &str) -> Vec<String> {
    let doc = roxmltree::Document::parse(main).expect("well-formed");
    let mut out = Vec::new();
    let name = |n: &roxmltree::Node<'_, '_>| n.tag_name().name().to_string();
    // the elements in a holder, through controls
    fn held<'a>(n: roxmltree::Node<'a, 'a>) -> Vec<roxmltree::Node<'a, 'a>> {
        n.children().filter(roxmltree::Node::is_element).flat_map(|c| if matches!(c.tag_name().name(), "sdt" | "sdtContent" | "customXml" | "ins") { held(c) } else { vec![c] }).filter(|c| !matches!(c.tag_name().name(), "sdtPr" | "sdtEndPr" | "bookmarkStart" | "bookmarkEnd" | "commentRangeStart" | "commentRangeEnd")).collect()
    }
    let mut ids = HashSet::new();
    for n in doc.descendants().filter(roxmltree::Node::is_element) {
        let inside = held(n);
        match name(&n).as_str() {
            "tr" if !inside.iter().any(|c| name(c) == "tc") => out.push("a row without a cell".to_string()),
            "tc" if inside.last().is_none_or(|c| name(c) != "p") => out.push("a cell that does not end with a paragraph".into()),
            "tbl" if !inside.iter().any(|c| name(c) == "tr") => out.push("a table without a row".into()),
            "body" if inside.iter().rev().find(|c| name(c) != "sectPr").is_some_and(|c| name(c) == "tbl") => out.push("a body that ends with a table".into()),
            "sdtContent" if !n.children().any(|c| c.is_element()) => out.push("a control without content".into()),
            "bookmarkStart" | "sdtPr" | "bookmarkEnd" => {
                let own = if name(&n) == "sdtPr" { n.children().find(|c| name(c) == "id") } else { Some(n) };
                let id = own.and_then(|o| o.attributes().find(|a| matches!(a.name(), "id" | "val")).map(|a| a.value().to_string()));
                if let Some(id) = id {
                    if !ids.insert((name(&n), id.clone())) {
                        out.push(format!("the id {id} of {} twice", name(&n)));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

#[test]
fn attack_the_only_cell_of_a_short_row_goes_with_its_column() {
    let bytes = package_of(&format!("{}{}{}", p("Start"), tbl("", 3, &[tr(&[tc("", &p("a")), tc("", &p("b")), tc("", &p("c"))]), tr(&[tc("", &p("short"))])]), p("End")));
    let (kept, main, _) = save_of(&bytes, |d| table_of(d).rows.iter_mut().for_each(|r| drop(r.remove(0))));
    assert_eq!((kept.how, refused_by_word(&main)), (How::Changed, Vec::<String>::new()), "{}", &main[main.find("<w:tbl>").unwrap_or(0)..]);
}

/// Everything in a paragraph that the editor does not show or shows as text.
fn rich() -> String {
    let link = |t: &str, u: &str| format!(r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> HYPERLINK "{u}" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:rPr><w:rStyle w:val="Hyperlink"/></w:rPr><w:t>{t}</w:t></w:r><w:r><w:rPr><w:b/><w:rStyle w:val="Hyperlink"/></w:rPr><w:t xml:space="preserve"> bold</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#);
    let t = |t: &str| format!(r#"<w:r><w:t xml:space="preserve">{t}</w:t></w:r>"#);
    [
        format!("<w:p>{}{}{}</w:p>", t("Read "), link("the manual", "https://example.org/a b"), t(" today")),
        format!(r#"<w:p><w:hyperlink w:anchor="_Toc9"><w:r><w:t>Entry</w:t></w:r><w:r><w:tab/></w:r>{}</w:hyperlink></w:p>"#, field("PAGEREF _Toc9 \\h", "44")),
        format!(r#"<w:p>{}<w:sdt><w:sdtPr><w:id w:val="201"/></w:sdtPr><w:sdtContent>{}<w:sdt><w:sdtPr><w:id w:val="202"/></w:sdtPr><w:sdtContent>{}</w:sdtContent></w:sdt>{}</w:sdtContent></w:sdt>{}</w:p>"#, t("Outer "), t("one "), t("inner"), t(" two"), t(" after")),
        format!(r#"<w:p>{}<w:ins w:id="210" w:author="A"><w:hyperlink r:id="rId6">{}</w:hyperlink></w:ins><w:del w:id="211" w:author="A"><w:r><w:delText>GONE TEXT</w:delText></w:r></w:del>{}<w:r><w:br/></w:r>{}</w:p>"#, t("In a change "), t("a link"), t(" before the line end"), t("second line")),
        format!(r#"<w:p>{}<m:oMath><m:r><m:t>a+b</m:t></m:r></m:oMath>{}<w:r><w:sym w:font="Wingdings" w:char="F0FC"/></w:r>{}<w:r><w:noBreakHyphen/></w:r>{}<w:r><w:softHyphen/></w:r>{}</w:p>"#, t("Since "), t(" is "), t(" true"), t("non"), t("sense")),
        format!(r#"<w:p>{}<w:r>{}</w:r>{}<w:r>{}</w:r>{}</w:p>"#, t("Text around "), drawing("rId7", 31), t("a picture and "), drawing("rId8", 32), t("another")),
        format!(r#"<w:p><w:pPr><w:pageBreakBefore/><w:pBdr><w:bottom w:val="single"/></w:pBdr></w:pPr>{}<w:bookmarkStart w:id="220" w:name="spot"/><w:bookmarkEnd w:id="220"/>{}</w:p>"#, t("New page "), t("with a spot")),
        format!(r#"<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/><w:lang w:bidi="he-IL"/></w:rPr><w:t>שלום עולם</w:t></w:r><w:commentRangeStart w:id="1"/><w:r><w:rPr><w:rtl/></w:rPr><w:t xml:space="preserve"> טוב</w:t></w:r><w:commentRangeEnd w:id="1"/><w:r><w:commentReference w:id="1"/></w:r></w:p>"#),
        format!("<w:p>{}</w:p>", t("Cafe\u{301} \u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467} \u{20000} 漢字かな")),
        TEXT_BOX.replace("<w:r><mc", "<w:p><w:r><mc").replace("</mc:AlternateContent></w:r>", "</mc:AlternateContent></w:r><w:r><w:t>Text beside the box</w:t></w:r><w:r><w:footnoteReference w:id=\"2\"/></w:r></w:p>"),
        p("The end"),
    ]
    .concat()
}

/// The things of [`rich`] that must be there as often as before.
static HIDDEN: [&str; 22] = [
    "HYPERLINK", "PAGEREF", "w:val=\"201\"", "w:val=\"202\"", "GONE TEXT", "oMath>", "w:char=\"F0FC\"", "<w:noBreakHyphen/>", "<w:softHyphen/>", "rId7\"", "rId8\"", "w:name=\"spot\"",
    "bookmarkEnd ", "commentRangeStart ", "commentRangeEnd ", "commentReference ", "txbxContent>", "footnoteReference ", "<w:headerReference", "fldCharType=\"begin\"", "fldCharType=\"end\"", "<w:pBdr>",
];

/// Typing, Enter, Backspace, moving, formatting and new paragraphs take nothing away.
fn harmless(doc: &mut Document, dice: &mut Dice, n: usize) -> String {
    let i = dice.below(doc.blocks.len());
    let len = doc.blocks.len();
    match dice.below(8) {
        0 => {
            let b = doc.blocks.remove(i);
            let to = dice.below(len);
            doc.blocks.insert(to.min(len - 1), b);
            format!("move {i} to {to}")
        }
        1 => {
            doc.blocks.insert(i, paragraph(&format!("fresh{n}")));
            format!("new at {i}")
        }
        2 if is_text_kind(&doc.blocks[i].kind) && i + 1 < len && is_text_kind(&doc.blocks[i + 1].kind) => {
            let next = doc.blocks.remove(i + 1);
            doc.blocks[i].runs.extend(next.runs);
            format!("join {i}")
        }
        3 if is_text_kind(&doc.blocks[i].kind) => {
            let cut = dice.below(doc.blocks[i].text().chars().count() + 1);
            let mut second = doc.blocks[i].clone();
            let (mut at, mut left, mut right) = (0, Vec::new(), Vec::new());
            for run in doc.blocks[i].runs.clone() {
                let chars: Vec<char> = run.text.chars().collect();
                let here = cut.saturating_sub(at).min(chars.len());
                left.push(Run { text: chars[..here].iter().collect(), ..run.clone() });
                right.push(Run { text: chars[here..].iter().collect(), ..run });
                at += chars.len();
            }
            doc.blocks[i].runs = left.into_iter().filter(|r| !r.text.is_empty()).collect();
            second.runs = right.into_iter().filter(|r| !r.text.is_empty()).collect();
            doc.blocks.insert(i + 1, second);
            format!("split {i} at {cut}")
        }
        4 if is_text_kind(&doc.blocks[i].kind) => {
            for r in &mut doc.blocks[i].runs {
                r.italic = !r.italic;
            }
            format!("italic {i}")
        }
        _ if is_text_kind(&doc.blocks[i].kind) && !doc.blocks[i].runs.is_empty() => {
            // behind a word, so that no field is typed into: at the end of a run
            let r = dice.below(doc.blocks[i].runs.len());
            doc.blocks[i].runs[r].text.push_str(&format!(" t{n}t"));
            format!("type behind run {r} of {i}")
        }
        _ => String::new(),
    }
}

fn harmless_edits(again: bool) {
    let bytes = package_of(&rich());
    let old = main_of(&bytes);
    let mut before = opened(&bytes);
    if again {
        before = as_markdown_has_it(before);
    }
    let mut wrong: Vec<String> = Vec::new();
    let mut dice = Dice(0x7777_1234_ABCD_0F0F);
    for round in 0..rounds(700) {
        let mut after = before.clone();
        let did: Vec<String> = (0..1 + dice.below(4)).map(|n| harmless(&mut after, &mut dice, n)).collect();
        let kept = save(&bytes, &before, &after, &STANDARD).expect("a save");
        let main = main_of(&kept.bytes);
        let mut say = Vec::new();
        if matches!(kept.how, How::Body | How::New) {
            say.push(format!("{:?}: {}", kept.how, why_not(&bytes, &before, &after).lines().next().unwrap_or_default()));
        } else {
            // an equation that is cut in two is its text
            let cut = !after.blocks.iter().any(|b| b.text().contains("a+b"));
            for thing in HIDDEN.into_iter().filter(|x| !(cut && x.contains("oMath"))) {
                let (had, has) = (old.matches(thing).count(), main.matches(thing).count());
                let field = matches!(thing, "HYPERLINK" | "PAGEREF" | "fldCharType=\"begin\"" | "fldCharType=\"end\"");
                if has < had && !(field && kept.lost.count(Feature::Fields) > 0) {
                    say.push(format!("{thing} {had} -> {has}, lost {:?}", kept.lost.dropped));
                }
            }
            say.extend(ranges_whole(&main));
            say.extend(refused_by_word(&main));
            let text = |d: &Document| d.blocks.iter().filter(|b| is_text_kind(&b.kind)).map(|b| bare(&b.text())).filter(|t| !t.is_empty()).collect::<Vec<_>>();
            let (got, want) = (text(&opened(&kept.bytes)), text(&after));
            if got != want {
                let at = got.iter().zip(&want).position(|(a, b)| a != b).unwrap_or(0);
                say.push(format!("text: got {:?} want {:?}", got.get(at), want.get(at)));
            }
        }
        if !say.is_empty() {
            wrong.push(format!("round {round} ({}): {}", did.join(", "), say.join(" | ")));
        }
    }
    wrong.sort_by_key(String::len);
    assert!(wrong.is_empty(), "{} of 700\n{}", wrong.len(), wrong.iter().take(14).map(|w| w.chars().take(600).collect::<String>()).collect::<Vec<_>>().join("\n"));
}

#[test]
fn attack_harmless_edits_take_nothing_away() {
    harmless_edits(false);
}

/// The document as it is when it was opened again: it was kept as Markdown (layout/src/widgets/rich_text/markdown.rs).
fn as_markdown_has_it(mut doc: Document) -> Document {
    doc.blocks.retain(|b| !(b.kind == Kind::Paragraph && b.text().trim().is_empty()));
    for b in &mut doc.blocks {
        if let Kind::Table(t) = &mut b.kind {
            for c in t.rows.iter_mut().flatten() {
                *c = c.replace('\n', " ").trim().to_string();
            }
        }
        if !matches!(b.kind, Kind::Paragraph | Kind::Heading(_)) {
            b.align = Align::Left;
        }
        if matches!(b.kind, Kind::Heading(_)) {
            b.runs.iter_mut().for_each(|r| r.text = r.text.replace('\n', " "));
        }
        if let Some(r) = b.runs.first_mut() {
            r.text = r.text.trim_start_matches([' ', '\t']).to_string();
        }
        if let Some(r) = b.runs.last_mut() {
            r.text = r.text.trim_end().to_string();
        }
        b.runs.retain(|r| !r.text.is_empty());
    }
    doc
}

#[test]
fn attack_harmless_edits_of_a_document_opened_again() {
    harmless_edits(true);
}

#[test]
#[cfg_attr(not(feature = "slow-tests"), ignore = "takes minutes in a debug build")]
fn attack_a_paragraph_is_added_to_a_document_over_the_block_limit() {
    let mut b = String::with_capacity(8 << 20);
    b.push_str(NOTE);
    for n in 0..docx_read::MAX_BLOCKS + 5 {
        b.push_str(&format!("<w:p><w:r><w:t>q{n}</w:t></w:r></w:p>"));
    }
    let bytes = package_of(&b);
    let (kept, main, _) = save_of(&bytes, |d| d.blocks.insert(1, paragraph("typed")));
    let last = format!("q{}<", docx_read::MAX_BLOCKS + 4);
    assert!(kept.how == How::Changed && main.contains(&last), "{:?}, the text behind the limit is there: {}, lost {:?}", kept.how, main.contains(&last), kept.lost);
}

#[test]
fn attack_a_word_is_typed_at_the_end_of_a_column() {
    let bytes = package_of(&format!(r#"{NOTE}<w:p><w:r><w:t>Left column</w:t></w:r><w:r><w:br w:type="column"/></w:r><w:r><w:t>right column</w:t></w:r></w:p>{}"#, p("End")));
    let (kept, main, after) = save_of(&bytes, |d| retype(d, "Left column", "Left column ends"));
    assert_eq!((kept.how, main.contains("footnoteReference")), (How::Changed, true), "lost: {:?}", kept.lost);
    assert_eq!(shape(&opened(&kept.bytes)), shape(&after));
}

#[test]
fn attack_a_letter_is_typed_at_the_end_of_a_list_item_before_a_page_break() {
    let item = r#"<w:p><w:pPr><w:pStyle w:val="Listenabsatz"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="3"/></w:numPr></w:pPr><w:r><w:t>Last apple</w:t></w:r><w:r><w:br w:type="page"/></w:r></w:p>"#;
    let bytes = package_of(&format!("{NOTE}{item}{}", p("End")));
    let (kept, main, _) = save_of(&bytes, |d| retype(d, "Last apple", "Last apples"));
    let page = main.find(r#"w:type="page""#).expect("the break");
    assert!(kept.how == How::Changed && main[..page].contains("apples"), "{:?}, the letter stands on the next page: {}", kept.how, &main[main.find("Last").unwrap_or(0)..(page + 120).min(main.len())]);
}

// ---- attacks of the second look ----

#[test]
fn look2_the_read_back_sees_that_a_paragraph_is_gone() {
    // the file has each of these once, the document has more: something did not land
    let one = package_of(&p("Alpha beta gamma"));
    let boxed = package_of(&format!("{}{}", p("Other words"), tbl("", 1, &[tr(&[tc("", &format!("{}{}", tbl("", 1, &[tr(&[tc("", &p("Alpha beta gamma"))])]), "<w:p/>"))])])));
    let doc = |texts: &[&str]| Document { blocks: texts.iter().map(|t| paragraph(t)).collect(), ..Document::default() };
    let mut wrong = Vec::new();
    for (name, bytes, doc) in [
        ("the same paragraph twice", &one, doc(&["Alpha beta gamma", "Alpha beta gamma"])),
        ("a paragraph of words that are there", &one, doc(&["Alpha beta gamma", "beta alpha", "gamma beta"])),
        ("a paragraph whose words only a hidden table has", &boxed, doc(&["Other words", "Alpha beta gamma"])),
    ] {
        if holds(bytes, bytes, &opened(bytes), &doc, 0, &STANDARD) {
            wrong.push(name);
        }
    }
    assert!(wrong.is_empty(), "accepted: {wrong:?}");
}

const CHUNK_RELS: &str = r#"<Relationship Id="rId80" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="piece.docx"/><Relationship Id="rId81" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="piece.txt"/><Relationship Id="rId70" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="charts/chart1.xml"/>"#;
const CHUNK_TYPES: &str = r#"<Default Extension="txt" ContentType="text/plain"/><Default Extension="docx" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document"/><Override PartName="/word/charts/chart1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/>"#;

#[test]
fn look2_a_word_document_in_the_document_that_the_editor_does_not_show_stays() {
    // a merged report: a whole .docx taken in by altChunk (the reader gives nothing of it), and text the reader gives beside it
    let inner = package_of(&p("The whole annex"));
    let two = with_parts(
        &package_of(&format!(r#"{}<w:altChunk r:id="rId80"/><w:altChunk r:id="rId81"/>{}"#, p("Before"), p("After"))),
        &[("word/piece.docx", &inner), ("word/piece.txt", b"Words from the piece")],
        CHUNK_RELS,
        CHUNK_TYPES,
    );
    let chart = r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="9525" cy="9525"/><wp:docPr id="50" name="Chart"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="rId70"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#;
    let beside = with_parts(
        &package_of(&format!(r#"{}{chart}<w:altChunk r:id="rId80"/>{}"#, p("Before"), p("After"))),
        &[("word/piece.docx", &inner), ("word/charts/chart1.xml", br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:title><c:tx><c:rich><a:p><a:r><a:t>Sales by month</a:t></a:r></a:p></c:rich></c:tx></c:title></c:chart></c:chartSpace>"#)],
        CHUNK_RELS,
        CHUNK_TYPES,
    );
    let mut wrong = Vec::new();
    for (name, bytes, word) in [("text beside it", &two, "Words from the piece"), ("a chart beside it", &beside, "Sales by month")] {
        let shown = shape(&opened(bytes));
        let Some(i) = shown.iter().position(|l| l.contains(word)) else {
            wrong.push(format!("{name}: not shown at all: {shown:?}"));
            continue;
        };
        let (kept, main, after) = save_of(bytes, |d| d.blocks[i].runs = vec![Run::plain(&format!("{word} changed"))]);
        if !main.contains("rId80") {
            wrong.push(format!("{name}: the annex is gone, lost {:?}", kept.lost.dropped));
        }
        let back = shape(&opened(&kept.bytes));
        if back.iter().filter(|l| l.contains(word)).count() != shape(&after).iter().filter(|l| l.contains(word)).count() && name == "text beside it" {
            wrong.push(format!("{name}: {back:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn look2_only_the_word_file_has_arrived_and_one_word_changes() {
    // the writer has no `imported.markdown`: it reads the file again (`as_reopened`), while the document itself came from Markdown
    let cell = format!("{}{}", p("Strom"), p("und Wasser"));
    let list = r#"<w:p><w:pPr><w:pStyle w:val="Listenabsatz"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="3"/></w:numPr><w:jc w:val="center"/></w:pPr><w:r><w:t>Centred item</w:t></w:r></w:p>"#;
    let head = r#"<w:p><w:pPr><w:pStyle w:val="berschrift1"/></w:pPr><w:r><w:t>Head line</w:t></w:r><w:r><w:br/></w:r><w:r><w:t>and more</w:t></w:r></w:p>"#;
    let bytes = package_of(&format!("{head}{list}{}{}", tbl("", 2, &[tr(&[tc("", &cell), tc("", &p("b"))])]), p("The end")));
    let before = as_reopened(&bytes, &STANDARD).expect("read");
    let mut after = as_markdown_has_it(opened(&bytes));
    retype(&mut after, "The end", "The very end");
    let kept = save(&bytes, &before, &after, &STANDARD).expect("a save");
    let (old, new) = (main_of(&bytes), main_of(&kept.bytes));
    let same = old.find("The end").expect("there");
    let start = old[..same].rfind("<w:p>").expect("a paragraph");
    assert!(new.starts_with(&old[..start]), "nothing before the last paragraph was changed by the person:\n{}", &new[HEAD.len()..]);
}

#[test]
fn look2_a_table_with_an_empty_head_in_a_document_opened_again() {
    // Markdown has no empty head: reading it back drops the row (layout/src/widgets/rich_text/markdown.rs, End(Table))
    let head = format!(r#"<w:tr><w:trPr><w:tblHeader/></w:trPr>{}{}</w:tr>"#, tc(r#"<w:shd w:val="clear" w:color="auto" w:fill="ABCDEF"/>"#, &format!("<w:p><w:r>{}</w:r></w:p>", drawing("rId7", 3))), tc("", "<w:p/>"));
    let bytes = package_of(&format!("{}{}{}", p("Start"), tbl("", 2, &[head, tr(&[tc("", &p("a")), tc("", &p("b"))])]), p("End")));
    let mut before = as_markdown_has_it(opened(&bytes));
    let t = table_of(&mut before);
    assert!(t.header && t.rows[0].iter().all(String::is_empty));
    t.rows.remove(0);
    t.header = false;
    let mut after = before.clone();
    table_of(&mut after).rows[0][0] = "a and more".into();
    let kept = save(&bytes, &before, &after, &STANDARD).expect("a save");
    let main = main_of(&kept.bytes);
    assert!(main.contains("ABCDEF") && main.contains("rId7") && main.contains("2222"), "{:?}, lost {:?}", kept.how, kept.lost);
}

/// A cell of lines from a few words, so that lines repeat: some blank, some with a line break, a sign, hidden words or a table between them.
fn cell_of_lines(dice: &mut Dice, odd: bool) -> String {
    let words = ["aa", "bb", "aa bb", "cc", "", "", "aa aa", "x1 y2"];
    let mut out = String::new();
    for _ in 0..1 + dice.below(5) {
        let word = words[dice.below(words.len())];
        out.push_str(&match dice.below(if odd { 9 } else { 5 }) {
            0 => format!(r#"<w:p><w:r><w:t>{word}</w:t></w:r><w:r><w:br/></w:r><w:r><w:t>{}</w:t></w:r></w:p>"#, words[dice.below(4)]),
            5 => format!(r#"<w:p><w:r><w:sym w:font="Wingdings" w:char="F0FC"/></w:r><w:r><w:t xml:space="preserve"> {word}</w:t></w:r></w:p>"#),
            6 => format!(r#"<w:p><w:r><w:t>{word}</w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:t>HIDE</w:t></w:r></w:p>"#),
            7 => format!("{}{}", tbl("", 1, &[tr(&[tc("", &p("INNER"))])]), p(word)),
            8 => format!(r#"<w:p><w:r><w:t>{word}</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r></w:p>"#),
            _ => p(word),
        });
    }
    out
}

fn random_cells(odd: bool, again: bool) {
    let mut wrong: Vec<String> = Vec::new();
    let mut dice = Dice(0x5555_AAAA_1234_0001 + u64::from(odd) * 77 + u64::from(again) * 7);
    for round in 0..rounds(900) {
        let inner = cell_of_lines(&mut dice, odd);
        let bytes = package_of(&format!("{}{}{}", p("Start"), tbl("", 2, &[tr(&[tc("", &inner), tc("", &p("other"))])]), p("End")));
        let mut before = opened(&bytes);
        if again {
            before = as_markdown_has_it(before);
        }
        let mut after = before.clone();
        let old = table_of(&mut after).rows[0][0].clone();
        let mut lines: Vec<String> = old.split('\n').map(str::to_string).collect();
        let (mut did, mut removed) = (Vec::new(), false);
        for n in 0..1 + dice.below(3) {
            let i = dice.below(lines.len());
            match dice.below(if again { 3 } else { 7 }) {
                0 => lines[i].push_str(&format!(" n{n}n")),
                1 => lines[i] = format!("n{n}n {}", lines[i]),
                2 if lines[i].contains(' ') => {
                    lines[i] = lines[i].replacen(' ', &format!(" n{n}n "), 1);
                }
                3 => lines.insert(i, String::new()),
                4 => lines.insert(i, format!("n{n}n")),
                5 if lines.len() > 1 => {
                    lines.remove(i);
                    removed = true;
                }
                6 => {
                    let copy = lines[i].clone();
                    lines.insert(i, copy);
                }
                _ => {}
            }
            did.push(i);
        }
        let new = lines.join("\n");
        if new == old {
            continue;
        }
        table_of(&mut after).rows[0][0].clone_from(&new);
        let kept = save(&bytes, &before, &after, &STANDARD).expect("a save");
        let main = main_of(&kept.bytes);
        let got = table_of(&mut opened(&kept.bytes)).rows[0][0].clone();
        let mut say = Vec::new();
        let flat = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
        // behind a table in the cell a paragraph has to stay when its line goes
        let full = |t: &str| t.split('\n').filter(|l| !l.trim().is_empty()).map(str::to_string).collect::<Vec<_>>();
        let needed = removed && inner.contains("INNER") && full(&got) == full(&new);
        if !needed && if again { flat(&got) != flat(&new) } else { got != new } {
            say.push(format!("got {got:?}"));
        }
        let source = main_of(&bytes);
        for thing in ["HIDE", "INNER", "F0FC", "footnoteReference "] {
            if !removed && main.matches(thing).count() != source.matches(thing).count() {
                say.push(format!("{thing} {} -> {}", source.matches(thing).count(), main.matches(thing).count()));
            }
        }
        if again && got.matches('\n').count() != table_of(&mut opened(&bytes)).rows[0][0].matches('\n').count() {
            say.push(format!("other lines: {got:?} from {:?}", table_of(&mut opened(&bytes)).rows[0][0]));
        }
        say.extend(refused_by_word(&main));
        if !removed && kept.lost.count(Feature::UnseenWords) > 0 {
            say.push(format!("lost {:?}", kept.lost.dropped));
        }
        if !say.is_empty() {
            wrong.push(format!("round {round}: old {old:?} new {new:?}: {}", say.join(" | ")));
        }
    }
    let count = wrong.len();
    wrong.sort_by_key(String::len);
    assert!(wrong.is_empty(), "{count} of 900\n{}", wrong.iter().take(12).map(|w| w.chars().take(500).collect::<String>()).collect::<Vec<_>>().join("\n"));
}

#[test]
fn look2_random_cells_of_lines() {
    random_cells(false, false);
}

#[test]
fn look2_random_cells_with_things_that_are_not_shown() {
    random_cells(true, false);
}

#[test]
fn look2_random_cells_of_a_document_opened_again() {
    random_cells(false, true);
}

/// Some of the items in wrappers, one in the other.
fn wrapped(items: &[String], dice: &mut Dice, id: &mut u32, depth: usize) -> String {
    let mut out = String::new();
    let mut n = 0;
    while n < items.len() {
        let many = 1 + dice.below((items.len() - n).min(3));
        let kind = dice.below(if depth > 2 { 4 } else { 9 });
        let inner = if kind >= 4 && kind < 8 { wrapped(&items[n..n + many], dice, id, depth + 1) } else { String::new() };
        *id += 1;
        out.push_str(&match kind {
            4 | 5 => format!(r#"<w:sdt><w:sdtPr><w:id w:val="{id}"/></w:sdtPr><w:sdtEndPr/><w:sdtContent>{inner}</w:sdtContent></w:sdt>"#),
            6 => format!(r#"<w:customXml w:element="e{id}"><w:customXmlPr><w:attr w:name="a" w:val="b"/></w:customXmlPr>{inner}</w:customXml>"#),
            7 => format!(r#"<w:ins w:id="{id}" w:author="A">{inner}</w:ins>"#),
            8 => {
                n += 1;
                format!(r#"<w:bookmarkStart w:id="{id}" w:name="b{id}"/>{}<w:bookmarkEnd w:id="{id}"/>"#, items[n - 1])
            }
            _ => {
                n += 1;
                items[n - 1].clone()
            }
        });
        if kind >= 4 && kind < 8 {
            n += many;
        }
    }
    out
}

/// A table of any shape: wide cells, merges downwards (some from nowhere), rows that begin later, deleted cells, wrappers around rows and cells.
fn any_table(dice: &mut Dice, plain: bool) -> String {
    let width = 2 + dice.below(3);
    let mut id = 1_000u32;
    let mut above: Vec<Option<usize>> = vec![None; width];
    let mut rows = Vec::new();
    for r in 0..2 + dice.below(5) {
        let before = usize::from(!plain && dice.below(8) == 0);
        let (mut c, mut cells, mut here) = (before, Vec::new(), vec![None; width]);
        while c < width {
            let span = if dice.below(4) == 0 { 2.min(width - c) } else { 1 };
            let grid = if span > 1 { format!(r#"<w:gridSpan w:val="{span}"/>"#) } else { String::new() };
            let text = if dice.below(6) == 0 { "<w:p/>".to_string() } else { p(&format!("r{r}c{c}")) };
            cells.push(match dice.below(6) {
                0 => {
                    here[c] = Some(span);
                    tc(&format!(r#"{grid}<w:vMerge w:val="restart"/>"#), &text)
                }
                1 | 2 if above[c] == Some(span) => {
                    here[c] = Some(span);
                    tc(&format!("{grid}<w:vMerge/>"), "<w:p/>")
                }
                3 if !plain && dice.below(5) == 0 => tc(&format!("{grid}<w:vMerge/>"), "<w:p/>"),
                4 if !plain && dice.below(5) == 0 => tc(&format!(r#"{grid}<w:cellDel w:id="{}" w:author="A"/>"#, 5_000 + c), "<w:p/>"),
                _ => tc(&grid, &text),
            });
            c += span;
            if dice.below(12) == 0 {
                break;
            }
        }
        above = here;
        let pr = if before > 0 { r#"<w:trPr><w:gridBefore w:val="1"/></w:trPr>"# } else { "" };
        rows.push(format!("<w:tr>{pr}{}</w:tr>", wrapped(&cells, dice, &mut id, 0)));
    }
    let inner = wrapped(&rows, dice, &mut id, 0);
    tbl("", width, &[inner])
}

fn random_shapes(plain: bool) {
    let mut wrong: Vec<String> = Vec::new();
    let mut dice = Dice(0x0101_9876_5432_1001 + u64::from(plain));
    let mut done = 0;
    for round in 0..rounds(1_500) {
        let table = any_table(&mut dice, plain);
        let bytes = package_of(&format!("{}{table}{}", p("Start"), p("End")));
        let before = opened(&bytes);
        if !before.blocks.iter().any(|b| matches!(b.kind, Kind::Table(_))) {
            continue;
        }
        let mut after = before.clone();
        let (mut did, mut removed) = (Vec::new(), false);
        let t = table_of(&mut after);
        for n in 0..1 + dice.below(3) {
            let (rows, width) = (t.rows.len(), t.rows.iter().map(Vec::len).max().unwrap_or(0));
            let r = dice.below(rows);
            match dice.below(7) {
                0 if rows > 1 => {
                    drop(t.rows.remove(r));
                    removed = true;
                    did.push(format!("row {r} removed"));
                }
                1 => {
                    t.rows.insert(r, (0..width).map(|c| format!("n{n}r{c}")).collect());
                    did.push(format!("row at {r}"));
                }
                2 if width > 1 => {
                    let c = dice.below(width);
                    t.rows.iter_mut().filter(|x| x.len() > c).for_each(|x| drop(x.remove(c)));
                    removed = true;
                    did.push(format!("column {c} removed"));
                }
                3 => {
                    let c = dice.below(width + 1);
                    t.rows.iter_mut().enumerate().for_each(|(i, x)| if x.len() >= c { x.insert(c, format!("n{n}c{i}")) });
                    did.push(format!("column at {c}"));
                }
                4 if rows > 1 => {
                    let row = t.rows.remove(r);
                    let to = dice.below(rows);
                    t.rows.insert(to.min(rows - 1), row);
                    removed = true;
                    did.push(format!("row {r} to {to}"));
                }
                _ => {
                    let c = dice.below(t.rows[r].len().max(1));
                    if let Some(cell) = t.rows[r].get_mut(c) {
                        *cell = format!("{cell} t{n}t").trim().to_string();
                        did.push(format!("typed at {r},{c}"));
                    }
                }
            }
        }
        if t.rows.iter().all(Vec::is_empty) || did.is_empty() || after.blocks == before.blocks {
            continue;
        }
        done += 1;
        let kept = save(&bytes, &before, &after, &STANDARD).expect("a save");
        let main = main_of(&kept.bytes);
        let mut say = Vec::new();
        if matches!(kept.how, How::Body | How::New) {
            say.push(format!("{:?}: {}", kept.how, why_not(&bytes, &before, &after).lines().next().unwrap_or_default()));
        }
        if !main.contains("Tabellenraster\"/><w:tblW w:w=\"0\" w:type=\"auto\"/></w:tblPr>") {
            say.push("a new table".into());
        }
        let source = main_of(&bytes);
        let was: HashSet<String> = refused_by_word(&source).into_iter().collect();
        say.extend(refused_by_word(&main).into_iter().filter(|w| !was.contains(w)));
        let rows = |d: &mut Document| -> Vec<Vec<String>> { table_of(d).rows.iter().map(|r| r.iter().map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect()).collect() };
        let (got, want) = (rows(&mut opened(&kept.bytes)), rows(&mut after));
        if got != want {
            say.push(format!("got {got:?} want {want:?}"));
        }
        for thing in ["<w:sdt>", "<w:customXml ", "<w:ins ", "bookmarkStart ", "cellDel "] {
            if !removed && main.matches(thing).count() != source.matches(thing).count() {
                say.push(format!("{thing} {} -> {}", source.matches(thing).count(), main.matches(thing).count()));
            }
        }
        if !say.is_empty() {
            wrong.push(format!("round {round} ({}) of {:?}: {}", did.join(", "), table_of(&mut before.clone()).rows, say.join(" | ")));
        }
    }
    let count = wrong.len();
    wrong.sort_by_key(String::len);
    assert!(wrong.is_empty(), "{count} of {done}\n{}", wrong.iter().take(14).map(|w| w.chars().take(700).collect::<String>()).collect::<Vec<_>>().join("\n"));
}

#[test]
fn look2_random_edits_of_tables_of_random_shapes() {
    random_shapes(true);
}

#[test]
fn look2_random_edits_of_tables_of_odd_shapes() {
    random_shapes(false);
}

/// Breaks at every place: between texts, before and behind them, in heads and items, where the editor shows them and where not.
fn broken() -> String {
    let t = |t: &str| format!(r#"<w:r><w:t xml:space="preserve">{t}</w:t></w:r>"#);
    let (page, column) = (r#"<w:r><w:br w:type="page"/></w:r>"#, r#"<w:r><w:br w:type="column"/></w:r>"#);
    let item = |inner: &str| format!(r#"<w:p><w:pPr><w:pStyle w:val="Listenabsatz"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="3"/></w:numPr></w:pPr>{inner}</w:p>"#);
    let head = |inner: &str| format!(r#"<w:p><w:pPr><w:pStyle w:val="berschrift1"/></w:pPr>{inner}</w:p>"#);
    [
        format!("<w:p>{}{column}{}{column}{}</w:p>", t("first column"), t("second column"), t("third column")),
        format!("<w:p>{}{page}{}</w:p>", t("before the page"), t("behind the page")),
        head(&format!("{page}{}", t("Head one"))),
        p("plain words"),
        item(&format!("{page}{}{page}", t("item one"))),
        item(&t("item two")),
        format!("<w:p>{}{page}</w:p>", t("ends a page")),
        format!("<w:p>{column}{}</w:p>", t("starts a column")),
        format!("<w:p>{page}{column}{}</w:p>", t("starts both")),
        head(&format!("{}{page}{}", t("Head"), t(" two"))),
        format!(r#"<w:p>{}<w:r><w:t>one</w:t><w:br w:type="column"/><w:t>run</w:t></w:r></w:p>"#, t("in ")),
        p("the end"),
    ]
    .concat()
}

#[test]
fn look2_harmless_edits_beside_breaks() {
    let bytes = package_of(&broken());
    let before = opened(&bytes);
    let mut wrong: Vec<String> = Vec::new();
    let mut dice = Dice(0x3141_5926_5358_9793);
    for round in 0..rounds(900) {
        let mut after = before.clone();
        let mut did: Vec<String> = Vec::new();
        for n in 0..1 + dice.below(3) {
            // letters right behind and right before what is there, too
            let i = dice.below(after.blocks.len());
            if dice.below(3) == 0 && is_text_kind(&after.blocks[i].kind) && !after.blocks[i].runs.is_empty() {
                let last = after.blocks[i].runs.len() - 1;
                if dice.below(2) == 0 {
                    after.blocks[i].runs[last].text.push_str(&format!("z{n}"));
                    did.push(format!("letters at the end of {i}"));
                } else {
                    after.blocks[i].runs[0].text.insert_str(0, &format!("z{n}"));
                    did.push(format!("letters at the start of {i}"));
                }
            } else {
                did.push(harmless(&mut after, &mut dice, n));
            }
        }
        let kept = save(&bytes, &before, &after, &STANDARD).expect("a save");
        let mut say = Vec::new();
        if matches!(kept.how, How::Body | How::New) {
            say.push(format!("{:?}: {}", kept.how, why_not(&bytes, &before, &after).lines().next().unwrap_or_default()));
        }
        // a break that was hidden may show now; no break the person had may go, and no text may stand on another side of it
        let lines = |d: &Document| -> Vec<String> { d.blocks.iter().map(|b| if b.kind == Kind::PageBreak { "|".to_string() } else { bare(&b.text()) }).filter(|l| !l.is_empty()).collect() };
        let (got, want) = (lines(&opened(&kept.bytes)), lines(&after));
        let texts = |l: &[String]| l.iter().filter(|x| *x != "|").cloned().collect::<Vec<_>>();
        let mut rest = got.iter();
        if texts(&got) != texts(&want) || !want.iter().all(|w| rest.any(|g| g == w)) {
            say.push(format!("got {got:?} want {want:?}"));
        }
        if kept.lost.count(Feature::UnseenWords) > 0 {
            say.push(format!("lost {:?}", kept.lost.dropped));
        }
        if !say.is_empty() {
            wrong.push(format!("round {round} ({}): {}", did.join(", "), say.join(" | ")));
        }
    }
    let count = wrong.len();
    wrong.sort_by_key(String::len);
    assert!(wrong.is_empty(), "{count} of 900\n{}", wrong.iter().take(10).map(|w| w.chars().take(1100).collect::<String>()).collect::<Vec<_>>().join("\n"));
}

#[test]
fn look2_harmless_edits_name_no_words() {
    let bytes = package_of(&rich());
    let before = opened(&bytes);
    let mut dice = Dice(0x2718_2818_2845_9045);
    let mut wrong = Vec::new();
    for round in 0..rounds(500) {
        let mut after = before.clone();
        let did: Vec<String> = (0..1 + dice.below(3)).map(|n| harmless(&mut after, &mut dice, n)).collect();
        let kept = save(&bytes, &before, &after, &STANDARD).expect("a save");
        if kept.lost.count(Feature::UnseenWords) > 0 {
            wrong.push(format!("round {round} ({}): {:?}", did.join(", "), kept.lost.dropped));
        }
    }
    wrong.sort_by_key(String::len);
    assert!(wrong.is_empty(), "{} of 500\n{}", wrong.len(), wrong.iter().take(8).cloned().collect::<Vec<_>>().join("\n"));
}

#[test]
fn look2_the_script_is_a_way_from_one_list_to_the_other() {
    let mut dice = Dice(0x1357_2468_9ABC_0001);
    for round in 0..120 {
        let kinds = [3usize, 40, 100_000][dice.below(3)];
        let a: Vec<u32> = (0..dice.below(1_500)).map(|_| dice.below(kinds) as u32).collect();
        let mut b = a.clone();
        for _ in 0..dice.below(900) {
            let at = dice.below(b.len() + 1);
            match dice.below(4) {
                0 if at < b.len() => drop(b.remove(at)),
                1 if b.len() > 400 => {
                    // a chapter goes to another place
                    let cut: Vec<u32> = b.drain(..200).collect();
                    b.extend(cut);
                }
                _ => b.insert(at, dice.below(kinds) as u32),
            }
        }
        let (mut i, mut k) = (0, 0);
        for op in keep_diff::script(&a, &b) {
            match op {
                keep_diff::Op::Keep(x, y) => {
                    assert_eq!((x, y, a[x]), (i, k, b[y]), "round {round}");
                    i += 1;
                    k += 1;
                }
                keep_diff::Op::Del(x) => {
                    assert_eq!(x, i, "round {round}");
                    i += 1;
                }
                keep_diff::Op::Ins(y) => {
                    assert_eq!(y, k, "round {round}");
                    k += 1;
                }
            }
        }
        assert_eq!((i, k), (a.len(), b.len()), "round {round}");
    }
}

#[test]
fn look2_long_answers_in_a_form_of_the_same_lines() {
    // an interview: "Question:" and "Answer:" again and again, two parts with a section end of its own between them, much text typed
    let mut b = String::new();
    for part in 0..2 {
        for _ in 0..60 {
            b.push_str(&p("Question:"));
            b.push_str(&p("Answer:"));
        }
        if part == 0 {
            b.push_str(&format!(r#"<w:p><w:pPr>{}</w:pPr></w:p>"#, SECT.replace("rId4", "rId9")));
        }
    }
    let bytes = package_of(&b);
    let (kept, main, after) = save_of(&bytes, |d| {
        let mut out = Vec::new();
        for (i, block) in d.blocks.drain(..).enumerate() {
            out.push(block);
            for k in 0..10 {
                out.push(paragraph(&format!("Typed text number{i}x{k} of it")));
            }
        }
        d.blocks = out;
    });
    assert_eq!(kept.how, How::Changed);
    assert_eq!(shape(&opened(&kept.bytes)), shape(&after));
    let at = |t: &str| main.find(t).unwrap_or_else(|| panic!("{t} is gone"));
    assert!(at("number119x") < at("rId9") && at("rId9") < at("number125x"), "the section ends at {}, the first part ends at {}, the second begins at {}", at("rId9"), at("number119x"), at("number125x"));
}

#[test]
fn look2_many_random_edits_of_a_long_document() {
    let mut dice = Dice(0x7070_1212_3434_5656);
    for round in 0..4 {
        let mut b = String::new();
        for n in 0..900 {
            let text = match dice.below(4) {
                0 => "Yes, she said.".to_string(),
                1 => format!("Chapter{n} begins here"),
                _ => format!("Some words of sentence{} in the book", dice.below(500)),
            };
            b.push_str(&if n % 60 == 30 { NOTE.replace("A paragraph with", &format!("Note{n} is with")) } else { p(&text) });
            if n == 300 || n == 600 {
                b.push_str(&format!(r#"<w:p><w:pPr>{}</w:pPr><w:r><w:t>Part {n} ends</w:t></w:r></w:p>"#, SECT.replace("rId4", "rId9").replace("16838", &format!("1683{}", n / 300))));
            }
        }
        let bytes = package_of(&b);
        let begin = std::time::Instant::now();
        let (kept, main, after) = save_of(&bytes, |d| {
            for n in 0..1_400 {
                let i = dice.below(d.blocks.len());
                match dice.below(6) {
                    0 if !d.blocks[i].text().starts_with("Note") && !d.blocks[i].text().starts_with("Part") => drop(d.blocks.remove(i)),
                    1 => {
                        if let Some(r) = d.blocks[i].runs.first_mut() {
                            r.text.push_str(&format!(" more{n}"));
                        }
                    }
                    _ => d.blocks.insert(i, paragraph(&format!("New words number{n} of the book"))),
                }
            }
        });
        assert_eq!(kept.how, How::Changed, "round {round}");
        assert_eq!(shape(&opened(&kept.bytes)), shape(&after), "round {round}");
        assert_eq!(main.matches("footnoteReference ").count(), 15, "round {round}: lost {:?}", kept.lost);
        let text: Vec<&str> = main.split("<w:p>").collect();
        for n in [300, 600] {
            let section = text.iter().position(|x| x.contains(&format!("1683{}", n / 300))).expect("a section");
            assert!(text[section].contains(&format!("Part {n} ends")), "round {round}: the section of part {n} stands in {}", text[section]);
        }
        assert!(begin.elapsed().as_secs() < 60, "{:?}", begin.elapsed());
    }
}

#[test]
fn look2_the_text_before_a_column_break_becomes_a_head_or_an_item() {
    let bytes = package_of(&format!(r#"{}<w:p><w:r><w:t>Left column</w:t></w:r><w:r><w:br w:type="column"/></w:r><w:r><w:t>right column</w:t></w:r></w:p>{}"#, p("Start"), p("End")));
    let mut wrong = Vec::new();
    for (which, kind) in [("Left column", Kind::Heading(1)), ("Left column", Kind::Bullet(0)), ("Left column", Kind::Numbered(0)), ("right column", Kind::Heading(1)), ("right column", Kind::Bullet(0))] {
        let (kept, _, after) = save_of(&bytes, |d| {
            let i = find(d, which);
            d.blocks[i].kind = kind.clone();
        });
        let (got, want) = (shape(&opened(&kept.bytes)), shape(&after));
        if got != want {
            wrong.push(format!("{which} as {kind:?}: got {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn look2_any_edits_beside_breaks() {
    let bytes = package_of(&broken());
    let before = opened(&bytes);
    let mut wrong: Vec<String> = Vec::new();
    let mut dice = Dice(0x1618_0339_8874_9895);
    for round in 0..rounds(900) {
        let mut after = before.clone();
        for n in 0..1 + dice.below(4) {
            anything(&mut after, &mut dice, n);
        }
        let kept = save(&bytes, &before, &after, &STANDARD).expect("a save");
        let mut say = Vec::new();
        if matches!(kept.how, How::Body | How::New) {
            say.push(format!("{:?}: {}", kept.how, why_not(&bytes, &before, &after).lines().next().unwrap_or_default()));
        }
        let lines = |d: &Document| -> Vec<String> { d.blocks.iter().filter(|b| is_text_kind(&b.kind)).map(|b| bare(&b.text())).filter(|l| !l.is_empty()).collect() };
        let (got, want) = (lines(&opened(&kept.bytes)), lines(&after));
        if got != want {
            let at = got.iter().zip(&want).position(|(a, b)| a != b).unwrap_or(0);
            say.push(format!("got {:?} want {:?}", &got[at.saturating_sub(1)..(at + 3).min(got.len())], &want[at.saturating_sub(1)..(at + 3).min(want.len())]));
        }
        if !say.is_empty() {
            wrong.push(format!("round {round}: {}", say.join(" | ")));
        }
    }
    let count = wrong.len();
    wrong.sort_by_key(String::len);
    assert!(wrong.is_empty(), "{count} of 900\n{}", wrong.iter().take(12).map(|w| w.chars().take(600).collect::<String>()).collect::<Vec<_>>().join("\n"));
}

// ---- the third look ----

const PIECE_TYPES: &str = r#"<Default Extension="html" ContentType="text/html"/><Default Extension="mht" ContentType="message/rfc822"/><Override PartName="/word/charts/chart1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/>"#;

#[test]
fn look3_one_line_of_a_web_piece_changes_and_another_has_an_entity() {
    // the reader decodes &nbsp; and leaves &#8217; as it is; `piece_text` does it the other way round
    let mut wrong = Vec::new();
    for (name, line) in [("&nbsp;", "Total:&nbsp;12 pieces"), ("&#8217;", "It&#8217;s the second"), ("&uuml;", "Zw&uuml;rich"), ("a tag in a word", "The sec<b>ond</b> line")] {
        let html = format!("<html><body><p>First line</p><p>{line}</p></body></html>");
        let bytes = with_parts(
            &package_of(&format!(r#"{NOTE}<w:altChunk r:id="rId82"/>{}"#, p("After"))),
            &[("word/piece.html", html.as_bytes())],
            r#"<Relationship Id="rId82" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="piece.html"/>"#,
            PIECE_TYPES,
        );
        for typed in ["First line", "second one"] {
            let (kept, main, after) = save_of(&bytes, |d| {
                let i = find(d, "First line") + usize::from(typed != "First line");
                d.blocks[i].runs = vec![Run::plain("Typed anew")];
            });
            let (got, want) = (shape(&opened(&kept.bytes)), shape(&after));
            if kept.how != How::Changed || got != want || !main.contains("footnoteReference") {
                wrong.push(format!("{name}, {typed} changed: {:?}, lost {:?}, got {got:?}", kept.how, kept.lost.dropped));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn look3_a_piece_the_reader_cannot_read_stays_when_a_chart_beside_it_has_words_of_it() {
    let chart = r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="9525" cy="9525"/><wp:docPr id="50" name="Chart"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="rId70"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#;
    let bytes = with_parts(
        &package_of(&format!(r#"{}{chart}<w:altChunk r:id="rId83"/>{}"#, p("Before"), p("After"))),
        &[("word/piece.mht", b"MIME-Version: 1.0\r\nContent-Type: text/html\r\n\r\n<html><body><p>The annex of 2025 with everything</p></body></html>"), ("word/charts/chart1.xml", br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:title><c:tx><c:rich><a:p><a:r><a:t>2025</a:t></a:r></a:p></c:rich></c:tx></c:title></c:chart></c:chartSpace>"#)],
        r#"<Relationship Id="rId83" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="piece.mht"/><Relationship Id="rId70" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="charts/chart1.xml"/>"#,
        PIECE_TYPES,
    );
    let shown = shape(&opened(&bytes));
    let i = shown.iter().position(|l| l.contains("2025")).expect("the title of the chart is shown");
    assert!(!shown.iter().any(|l| l.contains("annex")), "the piece is not shown: {shown:?}");
    let (kept, main, _) = save_of(&bytes, |d| drop(d.blocks.remove(i)));
    assert!(main.contains("rId83"), "{:?}, the annex is gone, lost {:?}", kept.how, kept.lost.dropped);
    let own = Parts::of(&bytes, patch::listing(&bytes).expect("a package"), "word/document.xml").piece_text("rId83");
    assert_eq!(own, None, "a piece without blocks has no text: the chart shows {:?}", shown[i]);
}

#[test]
fn look3_a_table_without_a_head_whose_first_row_is_empty() {
    // Markdown writes an empty head of its own for a table without one, so this empty row is still there when it is read back
    let bytes = package_of(&format!("{}{}{}", p("Start"), tbl("", 2, &[tr(&[tc("", "<w:p/>"), tc("", "<w:p/>")]), tr(&[tc("", &p("a")), tc("", &p("b"))])]), p("End")));
    let before = as_reopened(&bytes, &STANDARD).expect("read");
    let mut after = as_markdown_has_it(opened(&bytes));
    retype(&mut after, "End", "The end");
    let kept = save(&bytes, &before, &after, &STANDARD).expect("a save");
    assert_eq!(main_of(&kept.bytes).matches("<w:tr>").count(), 2, "{:?}", table_of(&mut opened(&kept.bytes)).rows);
}

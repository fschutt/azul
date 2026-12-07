use super::*;
use crate::{
    docx::Kind,
    odf::odf_test::{odf_zip, tiny_png, NAMESPACES},
    package::STANDARD,
};

const MIME: &str = "application/vnd.oasis.opendocument.text";

/// An OpenDocument text file: `auto` is the automatic styles, `named` the named ones, `body` the content of `office:text`.
fn odt(auto: &str, named: &str, body: &str, extra: &[(&str, &[u8])]) -> Vec<u8> {
    let content = format!(
        r#"<office:document-content {NAMESPACES}><office:automatic-styles>{auto}</office:automatic-styles><office:body><office:text>{body}</office:text></office:body></office:document-content>"#
    );
    let styles = format!(r#"<office:document-styles {NAMESPACES}><office:styles>{named}</office:styles></office:document-styles>"#);
    let mut parts: Vec<(&str, &[u8])> = vec![("content.xml", content.as_bytes()), ("styles.xml", styles.as_bytes())];
    parts.extend_from_slice(extra);
    odf_zip(MIME, &parts)
}

fn texts(document: &Document) -> Vec<String> {
    document.blocks.iter().map(Block::text).collect()
}

#[test]
fn headings_paragraphs_spans_lists_and_tables_are_read_with_their_looks() {
    let auto = r##"
        <style:style style:name="T1" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style>
        <style:style style:name="T2" style:family="text"><style:text-properties fo:font-style="italic" fo:color="#cc0000"/></style:style>
        <style:style style:name="P1" style:family="paragraph"><style:paragraph-properties fo:text-align="center"/></style:style>
        <style:style style:name="P2" style:family="paragraph"><style:paragraph-properties fo:break-before="page"/></style:style>
        <text:list-style style:name="L1"><text:list-level-style-bullet text:level="1"/><text:list-level-style-number text:level="2"/></text:list-style>"##;
    let body = r#"
        <text:h text:outline-level="1">The   Plan</text:h>
        <text:p text:style-name="P1">Plain <text:span text:style-name="T1">bold</text:span> and <text:span text:style-name="T2">red italic</text:span>.</text:p>
        <text:p>a<text:s text:c="2"/>b<text:tab/>c<text:line-break/>d <text:a xlink:href="https://example.org/">link</text:a></text:p>
        <text:p text:style-name="P2">New page</text:p>
        <text:list text:style-name="L1">
          <text:list-item><text:p>one</text:p><text:list><text:list-item><text:p>one-a</text:p></text:list-item></text:list></text:list-item>
          <text:list-item><text:p>two</text:p></text:list-item>
        </text:list>
        <table:table>
          <table:table-header-rows><table:table-row><table:table-cell><text:p>Name</text:p></table:table-cell><table:table-cell><text:p>Qty</text:p></table:table-cell></table:table-row></table:table-header-rows>
          <table:table-row><table:table-cell><text:p>Apples</text:p></table:table-cell><table:table-cell table:number-columns-repeated="2"><text:p>3</text:p></table:table-cell></table:table-row>
        </table:table>"#;
    let document = read(&odt(auto, "", body, &[]), &STANDARD).expect("reads");
    let kinds: Vec<&Kind> = document.blocks.iter().map(|b| &b.kind).collect();
    assert_eq!(
        kinds,
        [
            &Kind::Heading(1),
            &Kind::Paragraph,
            &Kind::Paragraph,
            &Kind::PageBreak,
            &Kind::Paragraph,
            &Kind::Bullet(0),
            &Kind::Numbered(1),
            &Kind::Bullet(0),
            &Kind::Table(Table { rows: vec![vec!["Name".into(), "Qty".into(), String::new()], vec!["Apples".into(), "3".into(), "3".into()]], header: true }),
        ]
    );
    assert_eq!(document.blocks[0].text(), "The Plan", "white space folds into one space");
    let styled = &document.blocks[1];
    assert_eq!(styled.align, Align::Center);
    let looks: Vec<(&str, bool, bool, Option<[u8; 3]>)> = styled.runs.iter().map(|r| (r.text.as_str(), r.bold, r.italic, r.color)).collect();
    assert_eq!(
        looks,
        [("Plain ", false, false, None), ("bold", true, false, None), (" and ", false, false, None), ("red italic", false, true, Some([0xCC, 0, 0])), (".", false, false, None)]
    );
    let spaced = &document.blocks[2];
    assert_eq!(spaced.runs[0].text, "a  b\tc\nd ", "a space the file wrote is kept, a tab and a line break are characters");
    assert_eq!((spaced.runs[1].text.as_str(), spaced.runs[1].link.as_deref()), ("link", Some("https://example.org/")));
    assert_eq!(document.blocks[4].text(), "New page");
    assert_eq!((document.blocks[5].text(), document.blocks[6].text(), document.blocks[7].text()), ("one".into(), "one-a".into(), "two".into()));
}

#[test]
fn a_style_by_name_makes_a_heading_a_listing_or_a_quote() {
    let named = r#"
        <style:style style:name="Standard" style:family="paragraph"/>
        <style:style style:name="Title" style:family="paragraph" style:parent-style-name="Standard"/>
        <style:style style:name="Heading_20_2" style:display-name="Heading 2" style:family="paragraph" style:parent-style-name="Standard"/>
        <style:style style:name="Preformatted_20_Text" style:display-name="Preformatted Text" style:family="paragraph"/>
        <style:style style:name="Quotations" style:family="paragraph"/>
        <style:style style:name="Mine" style:family="paragraph" style:parent-style-name="Quotations"/>"#;
    let body = r#"
        <text:p text:style-name="Title">Report</text:p>
        <text:p text:style-name="Heading_20_2">Part</text:p>
        <text:p text:style-name="Preformatted_20_Text">let a = 1;</text:p>
        <text:p text:style-name="Preformatted_20_Text">let b = 2;</text:p>
        <text:p text:style-name="Mine">said</text:p>
        <text:p>after</text:p>"#;
    let document = read(&odt("", named, body, &[]), &STANDARD).expect("reads");
    let kinds: Vec<&Kind> = document.blocks.iter().map(|b| &b.kind).collect();
    assert_eq!(kinds, [&Kind::Heading(1), &Kind::Heading(2), &Kind::Code, &Kind::Paragraph, &Kind::Paragraph]);
    assert_eq!(document.blocks[2].text(), "let a = 1;\nlet b = 2;", "the lines of one listing are one block");
    assert!(document.blocks[2].runs.iter().all(|r| r.code));
    assert_eq!(document.blocks[3].quote_depth, 1, "a style that has Quotations as its parent is a quote");
    assert_eq!(document.blocks[4].quote_depth, 0);
}

#[test]
fn a_picture_is_a_block_and_the_same_file_is_one_picture() {
    let png = tiny_png();
    let body = r#"
        <text:p><draw:frame draw:name="logo" svg:width="2cm" svg:height="1cm"><draw:image xlink:href="Pictures/a.png"/><svg:title>The logo</svg:title></draw:frame></text:p>
        <text:p>Caption <draw:frame svg:width="1cm" svg:height="1cm"><draw:image xlink:href="Pictures/a.png"/></draw:frame></text:p>
        <text:p><draw:frame><draw:image xlink:href="Pictures/gone.png"/></draw:frame></text:p>"#;
    let document = read(&odt("", "", body, &[("Pictures/a.png", &png)]), &STANDARD).expect("reads");
    assert_eq!(document.images.len(), 1);
    // the paragraph that holds only a picture is the picture; the caption stays a paragraph, then its picture; a picture that is gone is nothing
    assert_eq!(document.blocks.len(), 3, "{:?}", document.blocks.iter().map(|b| &b.kind).collect::<Vec<_>>());
    assert_eq!(document.blocks[0].kind, Kind::Image { index: 0, alt: "The logo".to_string(), width_px: 76, height_px: 38 });
    assert_eq!(document.blocks[1].text(), "Caption");
    assert!(matches!(document.blocks[2].kind, Kind::Image { index: 0, width_px: 38, height_px: 38, .. }));
}

#[test]
fn the_text_of_a_text_box_stays_and_notes_and_changes_do_not() {
    let body = r#"
        <text:tracked-changes><text:changed-region><text:deletion><text:p>deleted words</text:p></text:deletion></text:changed-region></text:tracked-changes>
        <text:p>Body<text:note text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p>footnote words</text:p></text:note-body></text:note> text<office:annotation><text:p>comment words</text:p></office:annotation>.</text:p>
        <text:p><draw:frame><draw:text-box><text:p>inside a box</text:p></draw:text-box></draw:frame></text:p>
        <text:section text:name="S1"><text:p>in a section</text:p></text:section>"#;
    let document = read(&odt("", "", body, &[]), &STANDARD).expect("reads");
    assert_eq!(texts(&document), ["Body text.", "inside a box", "in a section"]);
}

#[test]
fn the_font_and_size_most_text_has_are_the_body_and_are_not_kept() {
    let auto = r#"
        <style:style style:name="P1" style:family="paragraph"><style:text-properties style:font-name="Liberation Serif" fo:font-size="12pt"/></style:style>
        <style:style style:name="T1" style:family="text"><style:text-properties style:font-name="Arial" fo:font-size="20pt"/></style:style>
        <style:style style:name="T2" style:family="text"><style:text-properties style:font-name="Courier New"/></style:style>"#;
    let body = r#"<text:p text:style-name="P1">The body text of the document <text:span text:style-name="T1">loud</text:span> and <text:span text:style-name="T2">code()</text:span>.</text:p>"#;
    let document = read(&odt(auto, "", body, &[]), &STANDARD).expect("reads");
    let runs = &document.blocks[0].runs;
    let seen: Vec<(&str, Option<&str>, u16, bool)> = runs.iter().map(|r| (r.text.as_str(), r.family.as_deref(), r.half_points, r.code)).collect();
    assert_eq!(
        seen,
        [("The body text of the document ", None, 0, false), ("loud", Some("Arial"), 40, false), (" and ", None, 0, false), ("code()", None, 0, true), (".", None, 0, false)]
    );
}

#[test]
fn an_empty_paragraph_is_kept_and_an_empty_table_is_not() {
    let body = r#"<text:p>a</text:p><text:p/><table:table/><text:p>b</text:p>"#;
    let document = read(&odt("", "", body, &[]), &STANDARD).expect("reads");
    assert_eq!(texts(&document), ["a", "", "b"]);
}

#[test]
fn a_file_with_no_text_or_a_broken_part_is_refused() {
    let no_content = odf_zip(MIME, &[("styles.xml", b"<a/>")]);
    assert!(matches!(read(&no_content, &STANDARD), Err(Refusal::Unreadable(why)) if why.contains("content.xml")));
    let content = format!(r#"<office:document-content {NAMESPACES}><office:body><office:spreadsheet/></office:body></office:document-content>"#);
    let sheet = odf_zip(MIME, &[("content.xml", content.as_bytes())]);
    assert!(matches!(read(&sheet, &STANDARD), Err(Refusal::Unreadable(why)) if why.contains("no text")));
    let broken = odf_zip(MIME, &[("content.xml", b"<office:document-content>")]);
    assert!(matches!(read(&broken, &STANDARD), Err(Refusal::Unreadable(_))));
}

#[test]
fn a_deep_nest_and_a_long_list_end_and_do_not_overflow_the_stack() {
    let depth = 5_000;
    let spans = format!("{}x{}", "<text:span>".repeat(depth), "</text:span>".repeat(depth));
    let lists = format!("{}<text:p>deep</text:p>{}", "<text:list><text:list-item>".repeat(depth), "</text:list-item></text:list>".repeat(depth));
    for body in [format!("<text:p>{spans}</text:p>"), lists] {
        let file = odt("", "", &body, &[]);
        // either the parser's own limit or the walker's: a refusal or a document, never a crash
        let _ = read(&file, &STANDARD);
    }
}

#[test]
fn a_converted_file_is_a_word_package_that_opens_as_one() {
    let body = r#"<text:h text:outline-level="1">Title</text:h><text:p>Some <text:span text:style-name="T1">words</text:span>.</text:p>"#;
    let auto = r#"<style:style style:name="T1" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style>"#;
    let file = odt(auto, "", body, &[("meta.xml", format!(r#"<office:document-meta {NAMESPACES}><office:meta><dc:title>Hello</dc:title></office:meta></office:document-meta>"#).as_bytes())]);
    let made = convert(&file, &STANDARD).expect("converts");
    let info = package::open(&made, &STANDARD).expect("a package");
    assert_eq!(info.kind(), package::Kind::Docx);
    let back = package::read_part(&made, "word/document.xml", 1 << 20).map(|b| String::from_utf8_lossy(&b).into_owned()).expect("the main part");
    assert!(back.contains("Title") && back.contains("words"), "{back}");
    assert!(package::read_part(&made, "docProps/core.xml", 1 << 16).is_some_and(|b| String::from_utf8_lossy(&b).contains("<dc:title>Hello</dc:title>")));
}

#[cfg(all(feature = "odf", feature = "docx"))]
#[test]
fn the_opener_converts_an_odt_and_the_word_reader_reads_the_result() {
    use crate::open::{open, Family, Origin};
    let body = r#"<text:h text:outline-level="2">Heading</text:h><text:p>Hello world</text:p>"#;
    let file = odt("", "", body, &[]);
    let opened = open(&file, &STANDARD, None).expect("opens");
    assert_eq!((opened.family, opened.origin), (Family::Word, Origin::Legacy));
    let read = crate::docx_read::read(&opened.package, &STANDARD).expect("the Word reader reads it");
    let texts: Vec<String> = read.document.blocks.iter().map(Block::text).collect();
    assert_eq!(texts, ["Heading", "Hello world"]);
    assert_eq!(read.document.blocks[0].kind, Kind::Heading(2));
}

#[test]
fn a_file_cut_or_bent_anywhere_is_a_document_or_a_refusal_never_a_panic() {
    let auto = r#"<style:style style:name="T1" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style>"#;
    let body = r#"<text:h text:outline-level="1">T</text:h><text:p>a <text:span text:style-name="T1">b</text:span></text:p><table:table><table:table-row><table:table-cell><text:p>c</text:p></table:table-cell></table:table-row></table:table>"#;
    let file = odt(auto, "", body, &[("Pictures/a.png", &tiny_png())]);
    for cut in (0..file.len()).step_by(7) {
        let _ = convert(&file[..cut], &STANDARD);
    }
    for at in (0..file.len()).step_by(5) {
        let mut bent = file.clone();
        bent[at] ^= 0x55;
        let _ = convert(&bent, &STANDARD);
    }
}

use super::*;
use crate::{
    odf::odf_test::{odf_zip, tiny_png, NAMESPACES},
    package::STANDARD,
};

const MIME: &str = "application/vnd.oasis.opendocument.presentation";

const CONTENT: &str = r##"
 <office:automatic-styles>
   <style:style style:name="dp1" style:family="drawing-page"><style:drawing-page-properties draw:fill="solid" draw:fill-color="#ffeecc"/></style:style>
   <style:style style:name="dp2" style:family="drawing-page"><style:drawing-page-properties presentation:visibility="hidden"/></style:style>
   <style:style style:name="gr1" style:family="graphic"><style:graphic-properties draw:fill="solid" draw:fill-color="#336699" draw:stroke="solid" svg:stroke-color="#000000" svg:stroke-width="0.05cm" draw:textarea-vertical-align="middle"/></style:style>
   <style:style style:name="P1" style:family="paragraph"><style:paragraph-properties fo:text-align="center"/><style:text-properties fo:font-size="32pt" fo:font-weight="bold"/></style:style>
   <style:style style:name="T1" style:family="text"><style:text-properties fo:color="#ff0000"/></style:style>
 </office:automatic-styles>
 <office:body><office:presentation>
  <draw:page draw:name="page1" draw:style-name="dp1" draw:master-page-name="Default">
    <draw:frame presentation:class="title" svg:x="1cm" svg:y="1cm" svg:width="20cm" svg:height="3cm"><draw:text-box><text:p text:style-name="P1">Hello <text:span text:style-name="T1">world</text:span></text:p></draw:text-box></draw:frame>
    <draw:frame presentation:class="outline"><draw:text-box><text:list><text:list-item><text:p>first</text:p><text:list><text:list-item><text:p>nested</text:p></text:list-item></text:list></text:list-item><text:list-item><text:p>second</text:p></text:list-item></text:list></draw:text-box></draw:frame>
    <draw:frame svg:x="2cm" svg:y="10cm" svg:width="2cm" svg:height="1cm"><draw:image xlink:href="Pictures/a.png"/></draw:frame>
    <draw:custom-shape draw:style-name="gr1" svg:x="5cm" svg:y="5cm" svg:width="4cm" svg:height="2cm"><text:p>in a shape</text:p><draw:enhanced-geometry draw:type="ellipse"/></draw:custom-shape>
    <draw:line svg:x1="1cm" svg:y1="1cm" svg:x2="3cm" svg:y2="0.5cm"/>
    <draw:g><draw:rect svg:x="1cm" svg:y="1cm" svg:width="1cm" svg:height="1cm"/><draw:ellipse svg:x="3cm" svg:y="3cm" svg:width="2cm" svg:height="2cm"/></draw:g>
    <draw:frame svg:x="0cm" svg:y="14cm" svg:width="10cm" svg:height="2cm"><table:table><table:table-row><table:table-cell><text:p>a</text:p></table:table-cell><table:table-cell><text:p>b</text:p></table:table-cell></table:table-row></table:table></draw:frame>
    <draw:frame presentation:class="footer" svg:x="0cm" svg:y="15cm" svg:width="5cm" svg:height="1cm"><draw:text-box><text:p>footer</text:p></draw:text-box></draw:frame>
    <presentation:notes><draw:frame presentation:class="notes"><draw:text-box><text:p>Say this</text:p><text:p>and that</text:p></draw:text-box></draw:frame></presentation:notes>
  </draw:page>
  <draw:page draw:name="page2" draw:style-name="dp2" draw:master-page-name="Default"/>
 </office:presentation></office:body>"##;

const STYLES: &str = r#"
 <office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="28cm" fo:page-height="15.75cm"/></style:page-layout></office:automatic-styles>
 <office:master-styles><style:master-page style:name="Default" style:page-layout-name="pm1">
   <draw:frame presentation:class="title" svg:x="1cm" svg:y="0.5cm" svg:width="26cm" svg:height="2cm"/>
   <draw:frame presentation:class="outline" svg:x="1cm" svg:y="3cm" svg:width="26cm" svg:height="10cm"/>
 </style:master-page></office:master-styles>"#;

fn odp(content: &str, styles: &str) -> Vec<u8> {
    let content = format!(r#"<office:document-content {NAMESPACES}>{content}</office:document-content>"#);
    let styles = format!(r#"<office:document-styles {NAMESPACES}>{styles}</office:document-styles>"#);
    odf_zip(MIME, &[("content.xml", content.as_bytes()), ("styles.xml", styles.as_bytes()), ("Pictures/a.png", &tiny_png())])
}

#[test]
fn the_slides_of_a_presentation_are_read_with_their_size_background_and_notes() {
    let deck = read(&odp(CONTENT, STYLES), &STANDARD).expect("reads");
    assert_eq!((deck.width, deck.height), (10_080_000, 5_670_000), "the size of the master page's layout");
    assert_eq!(deck.slides.len(), 2);
    let first = &deck.slides[0];
    assert_eq!(first.background, Some([0xFF, 0xEE, 0xCC]));
    assert!(!first.hidden);
    assert_eq!(first.notes, "Say this\nand that");
    assert!(deck.slides[1].hidden && deck.slides[1].shapes.is_empty());
    assert_eq!(deck.images.len(), 1);
    // the footer is left out; the others stay in the order of the file
    assert_eq!(first.shapes.len(), 7, "{:?}", first.shapes.iter().map(|s| &s.kind).collect::<Vec<_>>());
}

#[test]
fn a_title_has_its_text_its_looks_and_its_place() {
    let deck = read(&odp(CONTENT, STYLES), &STANDARD).expect("reads");
    let title = &deck.slides[0].shapes[0];
    assert_eq!((title.x, title.y, title.w, title.h, title.role), (360_000, 360_000, 7_200_000, 1_080_000, Some(Role::Title)));
    let ShapeKind::Text(body) = &title.kind else { panic!("{:?}", title.kind) };
    assert_eq!(body.paragraphs.len(), 1);
    let paragraph = &body.paragraphs[0];
    assert_eq!(paragraph.align, Align::Center);
    let runs: Vec<(&str, bool, u32, Option<[u8; 3]>)> = paragraph.runs.iter().map(|r| (r.text.as_str(), r.bold, r.size, r.color)).collect();
    assert_eq!(runs, [("Hello ", true, 3_200, None), ("world", true, 3_200, Some([255, 0, 0]))]);
}

#[test]
fn a_placeholder_with_no_place_takes_the_place_of_its_master() {
    let deck = read(&odp(CONTENT, STYLES), &STANDARD).expect("reads");
    let outline = &deck.slides[0].shapes[1];
    assert_eq!((outline.x, outline.y, outline.w, outline.h, outline.role), (360_000, 1_080_000, 9_360_000, 3_600_000, Some(Role::Body)));
    let ShapeKind::Text(body) = &outline.kind else { panic!("{:?}", outline.kind) };
    let items: Vec<(String, bool, u8)> = body.paragraphs.iter().map(|p| (p.text(), p.bullet, p.level)).collect();
    assert_eq!(items, [("first".to_string(), true, 0), ("nested".to_string(), true, 1), ("second".to_string(), true, 0)]);
    // a placeholder with no place anywhere is no shape
    let no_master = CONTENT.replace(r#"draw:master-page-name="Default""#, "");
    assert_eq!(read(&odp(&no_master, STYLES), &STANDARD).expect("reads").slides[0].shapes.len(), 6);
}

#[test]
fn pictures_tables_shapes_lines_and_groups_are_shapes_of_the_model() {
    let deck = read(&odp(CONTENT, STYLES), &STANDARD).expect("reads");
    let shapes = &deck.slides[0].shapes;
    assert!(matches!(&shapes[2].kind, ShapeKind::Picture { image: 0, alt } if alt.is_empty()));
    assert_eq!((shapes[2].x, shapes[2].y, shapes[2].w, shapes[2].h), (720_000, 3_600_000, 720_000, 360_000));
    let ShapeKind::Geometry { preset, fill, stroke, stroke_emu, text } = &shapes[3].kind else { panic!("{:?}", shapes[3].kind) };
    assert_eq!((preset, *fill, *stroke, *stroke_emu), (&Preset::Ellipse, Some([0x33, 0x66, 0x99]), Some([0, 0, 0]), 18_000));
    assert_eq!((text.text().as_str(), text.valign), ("in a shape", VAlign::Middle));
    let ShapeKind::Geometry { preset, .. } = &shapes[4].kind else { panic!("{:?}", shapes[4].kind) };
    assert_eq!((preset, shapes[4].x, shapes[4].y, shapes[4].w, shapes[4].h), (&Preset::Line, 360_000, 180_000, 720_000, 180_000), "the box around both ends");
    let ShapeKind::Group(children) = &shapes[5].kind else { panic!("{:?}", shapes[5].kind) };
    assert_eq!(children.len(), 2);
    assert_eq!((shapes[5].x, shapes[5].y, shapes[5].w, shapes[5].h), (360_000, 360_000, 1_440_000, 1_440_000), "the box around the children");
    assert!(matches!(&shapes[6].kind, ShapeKind::Table { rows, header: false } if rows == &vec![vec!["a".to_string(), "b".to_string()]]));
}

#[test]
fn a_file_with_no_slides_or_a_broken_part_is_refused() {
    let none = odf_zip(MIME, &[("styles.xml", b"<a/>")]);
    assert!(matches!(read(&none, &STANDARD), Err(Refusal::Unreadable(why)) if why.contains("content.xml")));
    let text = odf_zip(MIME, &[("content.xml", format!(r#"<office:document-content {NAMESPACES}><office:body><office:text/></office:body></office:document-content>"#).as_bytes())]);
    assert!(matches!(read(&text, &STANDARD), Err(Refusal::Unreadable(why)) if why.contains("no slides")));
    let broken = odf_zip(MIME, &[("content.xml", b"<office:document-content>")]);
    assert!(matches!(read(&broken, &STANDARD), Err(Refusal::Unreadable(_))));
}

#[test]
fn a_deck_with_no_master_has_the_size_of_a_standard_slide() {
    let deck = read(&odp(CONTENT, ""), &STANDARD).expect("reads");
    assert_eq!((deck.width, deck.height), pptx::STANDARD);
}

#[test]
fn a_converted_file_is_a_powerpoint_package() {
    let made = convert(&odp(CONTENT, STYLES), &STANDARD).expect("converts");
    let info = package::open(&made, &STANDARD).expect("a package");
    assert_eq!(info.kind(), package::Kind::Pptx);
    assert!(info.has("ppt/slides/slide1.xml") && info.has("ppt/slides/slide2.xml"));
    let slide = package::read_part(&made, "ppt/slides/slide1.xml", 1 << 20).map(|b| String::from_utf8_lossy(&b).into_owned()).expect("a slide");
    assert!(slide.contains("Hello") && slide.contains("world") && slide.contains("in a shape"), "{slide}");
}

#[cfg(all(feature = "odf", feature = "pptx"))]
#[test]
fn the_opener_converts_an_odp_and_the_deck_reader_reads_the_result() {
    use crate::open::{open, Family, Origin};
    let opened = open(&odp(CONTENT, STYLES), &STANDARD, None).expect("opens");
    assert_eq!((opened.family, opened.origin), (Family::PowerPoint, Origin::Legacy));
    let read = crate::pptx_read::read(&opened.package, &STANDARD).expect("the deck reader reads it");
    assert_eq!(read.deck.slides.len(), 2);
    assert!(read.deck.slides[0].shapes.len() >= 5);
}

#[test]
fn a_file_cut_or_bent_anywhere_is_a_deck_or_a_refusal_never_a_panic() {
    let file = odp(CONTENT, STYLES);
    for cut in (0..file.len()).step_by(11) {
        let _ = convert(&file[..cut], &STANDARD);
    }
    for at in (0..file.len()).step_by(9) {
        let mut bent = file.clone();
        bent[at] ^= 0x55;
        let _ = convert(&bent, &STANDARD);
    }
    // groups in groups, deeper than the walker follows
    let depth = 3_000;
    let nested = format!("<office:body><office:presentation><draw:page>{}<draw:rect svg:width=\"1cm\" svg:height=\"1cm\"/>{}</draw:page></office:presentation></office:body>", "<draw:g>".repeat(depth), "</draw:g>".repeat(depth));
    let _ = convert(&odp(&nested, ""), &STANDARD);
}

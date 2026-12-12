use super::*;
use crate::docx::{Image, ImageFormat};
use crate::package::{open, read_part, Kind as PackageKind, STANDARD as LIMITS};

fn tiny_png() -> Vec<u8> {
    let mut b = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
    b.extend_from_slice(&2u32.to_be_bytes());
    b.extend_from_slice(&1u32.to_be_bytes());
    b.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    b
}

fn body(lines: &[&str]) -> TextBody {
    TextBody { paragraphs: lines.iter().map(|l| Paragraph::plain(l)).collect(), valign: VAlign::Top }
}

fn sample() -> Deck {
    let loud = Run { text: "loud".into(), bold: true, italic: true, underline: true, strike: true, size: 2800, color: Some([204, 0, 0]), font: Some("EB Garamond".into()) };
    let mut title = Shape::new(609_600, 457_200, 10_972_800, 1_143_000, ShapeKind::Text(body(&["Quarterly <review> & plans"])));
    title.role = Some(Role::Title);
    let bullets = TextBody {
        paragraphs: vec![
            Paragraph { runs: vec![Run::plain("first point")], bullet: true, ..Paragraph::default() },
            Paragraph { runs: vec![Run::plain("nested "), loud], bullet: true, level: 1, align: Align::Center },
        ],
        valign: VAlign::Middle,
    };
    let mut rotated = Shape::new(1_000_000, 3_000_000, 2_000_000, 1_000_000, ShapeKind::Geometry { preset: Preset::RoundRect, fill: Some([68, 114, 196]), stroke: Some([0, 0, 0]), stroke_emu: 12_700, text: body(&["in a shape"]) });
    rotated.rotation = 15.0;
    Deck {
        title: "Quarterly & <review>".into(),
        modified_unix: 1_765_000_000,
        images: vec![Image { bytes: tiny_png(), format: ImageFormat::Png }],
        slides: vec![
            Slide {
                shapes: vec![
                    title,
                    Shape::new(609_600, 1_800_000, 10_972_800, 3_000_000, ShapeKind::Text(bullets)),
                    rotated,
                    Shape::new(8_000_000, 3_000_000, 3_000_000, 1_500_000, ShapeKind::Picture { image: 0, alt: "a \"tiny\" picture".into() }),
                    Shape::new(0, 5_000_000, 6_000_000, 1_000_000, ShapeKind::Table { rows: vec![vec!["a".into(), "b".into()], vec!["c".into()]], header: true }),
                    Shape::new(100, 100, 3_000_000, 10, ShapeKind::Geometry { preset: Preset::LineArrow, fill: None, stroke: Some([0, 0, 0]), stroke_emu: 0, text: TextBody::default() }),
                    Shape::new(0, 0, 5_000_000, 5_000_000, ShapeKind::Group(vec![Shape::new(10, 10, 1000, 1000, ShapeKind::Text(body(&["in a group"])))])),
                ],
                notes: "Say this first.\nThen this & that.".into(),
                background: Some([250, 250, 240]),
                hidden: false,
                transition: None,
            },
            Slide { hidden: true, transition: Some(Transition { kind: TransitionKind::Push, duration_ms: 800 }), ..Slide::default() },
        ],
        ..Deck::default()
    }
}

fn part(file: &[u8], name: &str) -> String {
    String::from_utf8(read_part(file, name, 1 << 24).unwrap_or_else(|| panic!("no part {name}"))).unwrap()
}

#[test]
fn the_written_file_is_a_package_of_well_formed_parts() {
    let file = write(&sample()).unwrap();
    let package = open(&file, &LIMITS).unwrap();
    assert_eq!(package.kind(), PackageKind::Pptx);
    for name in ["ppt/presentation.xml", "ppt/slideMasters/slideMaster1.xml", "ppt/slideLayouts/slideLayout1.xml", "ppt/theme/theme1.xml", "ppt/slides/slide1.xml", "ppt/slides/slide2.xml", "ppt/notesSlides/notesSlide1.xml", "ppt/notesMasters/notesMaster1.xml", "ppt/media/image1.png"] {
        assert!(package.has(name), "{name}");
    }
    assert!(!package.has("ppt/notesSlides/notesSlide2.xml"), "a slide without notes has no notes page");
    for entry in &package.entries {
        if entry.name.ends_with(".xml") || entry.name.ends_with(".rels") {
            roxmltree::Document::parse(&part(&file, &entry.name)).unwrap_or_else(|e| panic!("{} is no XML: {e}", entry.name));
        }
    }
}

#[test]
fn every_relationship_target_is_a_part_of_the_package() {
    let file = write(&sample()).unwrap();
    let package = open(&file, &LIMITS).unwrap();
    for entry in package.entries.iter().filter(|e| e.name.ends_with(".rels")) {
        let base = entry.name.replace("_rels/", "").trim_end_matches(".rels").to_string();
        let folder = base.rsplit_once('/').map_or("", |(f, _)| f).to_string();
        let xml = part(&file, &entry.name);
        let doc = roxmltree::Document::parse(&xml).unwrap();
        for rel in doc.descendants().filter(|n| n.has_tag_name("Relationship")) {
            let target = rel.attribute("Target").unwrap();
            if rel.attribute("TargetMode") == Some("External") {
                continue;
            }
            // resolve ../ against the folder of the part the relationships belong to
            let mut parts: Vec<&str> = if target.starts_with('/') { Vec::new() } else { folder.split('/').filter(|s| !s.is_empty()).collect() };
            for seg in target.trim_start_matches('/').split('/') {
                match seg {
                    ".." => {
                        parts.pop();
                    }
                    "." | "" => {}
                    s => parts.push(s),
                }
            }
            let resolved = parts.join("/");
            assert!(package.has(&resolved), "{} points to {resolved}, which is not in the package", entry.name);
        }
    }
}

#[test]
fn the_slides_carry_their_shapes_places_and_text() {
    let file = write(&sample()).unwrap();
    let s1 = part(&file, "ppt/slides/slide1.xml");
    assert!(s1.contains("<p:ph type=\"title\"/>"));
    assert!(s1.contains("<a:t>Quarterly &lt;review&gt; &amp; plans</a:t>"));
    assert!(s1.contains("<a:off x=\"609600\" y=\"457200\"/><a:ext cx=\"10972800\" cy=\"1143000\"/>"));
    assert!(s1.contains("rot=\"900000\""), "15 degrees are 900 000 sixtieths");
    assert!(s1.contains("<p:bgPr><a:solidFill><a:srgbClr val=\"FAFAF0\"/>"));
    assert!(s1.contains(" sz=\"2800\" b=\"1\" i=\"1\" u=\"sng\" strike=\"sngStrike\""));
    assert!(s1.contains("<a:srgbClr val=\"CC0000\"/></a:solidFill><a:latin typeface=\"EB Garamond\"/>"));
    assert!(s1.contains("<a:buChar char=\"&#8226;\"/>") && s1.contains("lvl=\"1\""));
    assert!(s1.contains("anchor=\"ctr\"") && s1.contains("algn=\"ctr\""));
    assert!(s1.contains("prst=\"roundRect\"") && s1.contains("<a:tailEnd type=\"triangle\"/>"));
    assert!(s1.contains("<p:grpSp>") && s1.contains("<a:t>in a group</a:t>"));
    assert!(s1.contains("<a:tblPr firstRow=\"1\"/>") && s1.contains("<a:gridCol w=\"3000000\"/>"));
    assert!(s1.contains("descr=\"a &quot;tiny&quot; picture\"") && s1.contains("<a:blip r:embed=\"rId10\"/>"));
    let s2 = part(&file, "ppt/slides/slide2.xml");
    assert!(s2.contains("show=\"0\""), "a hidden slide");
    assert!(s2.ends_with("</p:clrMapOvr><p:transition spd=\"med\"><p:push dir=\"l\"/></p:transition></p:sld>"), "{s2}");
    assert_eq!(transition_in(s2.as_bytes()), Some(Transition { kind: TransitionKind::Push, duration_ms: 750 }));
    assert_eq!(transition_in(s1.as_bytes()), None);
    assert!(!s1.contains("show=\"0\""));
}

#[test]
fn shape_ids_are_unique_on_a_slide() {
    let file = write(&sample()).unwrap();
    let xml = part(&file, "ppt/slides/slide1.xml");
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let mut ids: Vec<&str> = doc.descendants().filter(|n| n.has_tag_name("cNvPr")).filter_map(|n| n.attribute("id")).collect();
    let total = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), total);
}

#[test]
fn the_notes_the_pictures_and_the_size_are_in_their_places() {
    let file = write(&sample()).unwrap();
    let notes = part(&file, "ppt/notesSlides/notesSlide1.xml");
    assert!(notes.contains("<a:t>Say this first.</a:t>") && notes.contains("<a:t>Then this &amp; that.</a:t>"));
    let rels = part(&file, "ppt/slides/_rels/slide1.xml.rels");
    assert!(rels.contains("Target=\"../media/image1.png\"") && rels.contains("Target=\"../notesSlides/notesSlide1.xml\""));
    assert!(!part(&file, "ppt/slides/_rels/slide2.xml.rels").contains("notesSlide"));
    let pres = part(&file, "ppt/presentation.xml");
    assert!(pres.contains("<p:sldSz cx=\"12192000\" cy=\"6858000\"/>"));
    assert!(pres.contains("<p:sldId id=\"256\" r:id=\"rId2\"/><p:sldId id=\"257\" r:id=\"rId3\"/>"));
    assert!(pres.contains("<p:notesMasterId r:id=\"rId4\"/>"));
    assert!(part(&file, "docProps/core.xml").contains("<dc:title>Quarterly &amp; &lt;review&gt;</dc:title>"));
    let standard = write(&Deck { width: STANDARD.0, height: STANDARD.1, ..Deck::default() }).unwrap();
    assert!(part(&standard, "ppt/presentation.xml").contains("<p:sldSz cx=\"9144000\" cy=\"6858000\"/>"));
}

#[test]
fn an_empty_deck_and_a_missing_picture_still_make_a_file() {
    let file = write(&Deck::default()).unwrap();
    assert!(open(&file, &LIMITS).is_ok());
    assert!(!part(&file, "ppt/presentation.xml").contains("sldIdLst"));
    let deck = Deck { slides: vec![Slide { shapes: vec![Shape::new(0, 0, 10, 10, ShapeKind::Picture { image: 5, alt: String::new() })], ..Slide::default() }], ..Deck::default() };
    let slide = part(&write(&deck).unwrap(), "ppt/slides/slide1.xml");
    assert!(!slide.contains("<p:pic>"));
}

#[test]
fn a_shape_off_the_slide_or_absurdly_large_is_written_as_it_is_but_never_negative_in_size() {
    let deck = Deck { slides: vec![Slide { shapes: vec![Shape::new(-5_000_000, i64::MAX / 4, -10, i64::MIN / 4, ShapeKind::Text(body(&["x"])))], ..Slide::default() }], ..Deck::default() };
    let slide = part(&write(&deck).unwrap(), "ppt/slides/slide1.xml");
    assert!(slide.contains("<a:ext cx=\"0\" cy=\"0\"/>"));
    roxmltree::Document::parse(&slide).unwrap();
}

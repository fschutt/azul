use super::*;
use crate::{
    docx::{Document, Image, ImageFormat},
    package::{self, read_part, STANDARD},
    pptx::{write, Deck, Paragraph, Role, Run, Shape, ShapeKind, Slide, TextBody, VAlign},
};

/// A PNG header of this width and a height of one pixel: enough for the readers to take it for a picture.
fn png(width: u32) -> Vec<u8> {
    let mut b = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
    b.extend_from_slice(&width.to_be_bytes());
    b.extend_from_slice(&1_u32.to_be_bytes());
    b.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    b
}

fn body(lines: &[String]) -> TextBody {
    TextBody { paragraphs: lines.iter().map(|l| Paragraph::plain(l)).collect(), valign: VAlign::Top }
}

/// Slide `n` of `total`: a title and two bullets. Slide 2 shows the first picture, slide 30 the second, slide 3 has a table.
/// Slides 3, 5 and 30 have notes.
fn slide(n: usize, total: usize) -> Slide {
    let mut title = Shape::new(609_600, 457_200, 10_972_800, 1_143_000, ShapeKind::Text(body(&[format!("Slide {n} of {total}")])));
    title.role = Some(Role::Title);
    let bullets = TextBody {
        paragraphs: vec![
            Paragraph { runs: vec![Run::plain(&format!("first point of slide {n}"))], bullet: true, ..Paragraph::default() },
            Paragraph { runs: vec![Run::plain(&format!("second point of slide {n}"))], bullet: true, ..Paragraph::default() },
        ],
        valign: VAlign::Top,
    };
    let mut shapes = vec![title, Shape::new(609_600, 1_800_000, 10_972_800, 3_000_000, ShapeKind::Text(bullets))];
    match n {
        2 => shapes.push(Shape::new(8_000_000, 3_000_000, 3_000_000, 1_500_000, ShapeKind::Picture { image: 0, alt: "first".into() })),
        3 => shapes.push(Shape::new(0, 5_000_000, 6_000_000, 1_000_000, ShapeKind::Table { rows: vec![vec!["a".into(), "b".into()], vec!["c".into(), "d".into()]], header: true })),
        30 => shapes.push(Shape::new(8_000_000, 3_000_000, 3_000_000, 1_500_000, ShapeKind::Picture { image: 1, alt: "second".into() })),
        _ => {}
    }
    let notes = if matches!(n, 3 | 5 | 30) { format!("Notes of slide {n}") } else { String::new() };
    Slide { shapes, notes, ..Slide::default() }
}

fn deck(total: usize) -> Deck {
    Deck {
        title: "A long deck".into(),
        images: vec![Image { bytes: png(2), format: ImageFormat::Png }, Image { bytes: png(3), format: ImageFormat::Png }],
        slides: (1..=total).map(|n| slide(n, total)).collect(),
        ..Deck::default()
    }
}

fn part(file: &[u8], name: &str) -> String {
    String::from_utf8(read_part(file, name, 1 << 24).unwrap_or_else(|| panic!("no part {name}"))).unwrap()
}

/// Every part is well-formed XML, and every relationship target inside the package is a part of it.
fn assert_closed(file: &[u8]) {
    let package = package::open(file, &STANDARD).unwrap();
    for entry in &package.entries {
        if entry.name.ends_with(".xml") || entry.name.ends_with(".rels") {
            roxmltree::Document::parse(&part(file, &entry.name)).unwrap_or_else(|e| panic!("{} is no XML: {e}", entry.name));
        }
    }
    for entry in package.entries.iter().filter(|e| e.name.ends_with(".rels")) {
        let base = entry.name.replace("_rels/", "").trim_end_matches(".rels").to_string();
        let text = part(file, &entry.name);
        let doc = roxmltree::Document::parse(&text).unwrap();
        for rel in doc.descendants().filter(|n| n.has_tag_name("Relationship")) {
            if rel.attribute("TargetMode") == Some("External") {
                continue;
            }
            let resolved = resolve(&base, rel.attribute("Target").unwrap());
            assert!(package.has(&resolved), "{} points to {resolved}, which is not in the package", entry.name);
        }
    }
}

#[test]
fn the_first_slides_of_a_deck_are_what_the_full_read_gives() {
    let file = write(&deck(40)).unwrap();
    let full = pptx_read::read(&file, &STANDARD).unwrap();
    assert_eq!(full.deck.slides.len(), 40);
    let peek = first_slides(&file, &STANDARD, 3).unwrap();
    assert!(peek.more);
    assert_eq!(peek.slide_count_total, 40);
    assert_eq!(peek.read.deck.slides.len(), 3);
    assert_eq!(peek.read.deck.slides.as_slice(), &full.deck.slides[..3]);
    assert_eq!((peek.read.deck.width, peek.read.deck.height), (full.deck.width, full.deck.height));
    assert_eq!(peek.read.deck.images.len(), 1, "the picture of slide 2 is there, the one of slide 30 is not");
    assert_eq!(full.deck.images.len(), 2);
    assert!(peek.read.deck.slides[2].notes.contains("Notes of slide 3"));
    let inflated: u64 = package::open(&file, &STANDARD).unwrap().entries.iter().map(|e| e.bytes).sum();
    assert!(peek.bytes_read > 0);
    assert!(peek.bytes_read * 2 < inflated, "{} of {inflated} bytes inflated", peek.bytes_read);
}

#[test]
fn every_wish_gives_the_first_slides_of_the_full_read() {
    let file = write(&deck(12)).unwrap();
    let full = pptx_read::read(&file, &STANDARD).unwrap();
    for want in [1, 2, 3, 5, 11] {
        let peek = first_slides(&file, &STANDARD, want).unwrap();
        assert_eq!(peek.read.deck.slides.as_slice(), &full.deck.slides[..want], "the wish of {want}");
        assert!(peek.more);
        assert_eq!(peek.slide_count_total, 12);
    }
    assert_eq!(first_slides(&file, &STANDARD, 0).unwrap().read.deck.slides.len(), 1, "a wish of nothing is a wish of one slide");
    let all = first_slides(&file, &STANDARD, 12).unwrap();
    assert!(!all.more);
    assert_eq!(all.read.deck.slides, full.deck.slides);
}

#[test]
fn the_package_of_the_cut_holds_only_what_the_kept_slides_use() {
    let file = write(&deck(40)).unwrap();
    let cut = cut_deck(&file, &STANDARD, 3).unwrap();
    assert!(cut.more);
    assert_eq!(cut.total, 40);
    let package = package::open(&cut.zip, &STANDARD).unwrap();
    for kept in [
        "[Content_Types].xml",
        "_rels/.rels",
        "docProps/core.xml",
        "ppt/presentation.xml",
        "ppt/_rels/presentation.xml.rels",
        "ppt/slideMasters/slideMaster1.xml",
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        "ppt/slideLayouts/slideLayout1.xml",
        "ppt/theme/theme1.xml",
        "ppt/theme/theme2.xml",
        "ppt/notesMasters/notesMaster1.xml",
        "ppt/slides/slide1.xml",
        "ppt/slides/slide3.xml",
        "ppt/slides/_rels/slide3.xml.rels",
        "ppt/notesSlides/notesSlide3.xml",
        "ppt/notesSlides/_rels/notesSlide3.xml.rels",
        "ppt/media/image1.png",
    ] {
        assert!(package.has(kept), "{kept}");
    }
    for left_out in [
        "ppt/slides/slide4.xml",
        "ppt/slides/slide40.xml",
        "ppt/slides/_rels/slide4.xml.rels",
        "ppt/notesSlides/notesSlide5.xml",
        "ppt/notesSlides/_rels/notesSlide5.xml.rels",
        "ppt/notesSlides/notesSlide30.xml",
        "ppt/media/image2.png",
    ] {
        assert!(!package.has(left_out), "{left_out}");
    }
    let presentation = part(&cut.zip, "ppt/presentation.xml");
    assert_eq!(presentation.matches("<p:sldId ").count(), 3);
    assert!(presentation.contains("<p:sldId id=\"258\" r:id=\"rId4\"/></p:sldIdLst>"), "{presentation}");
    let rels = part(&cut.zip, "ppt/_rels/presentation.xml.rels");
    assert!(rels.contains("Target=\"slides/slide3.xml\"") && !rels.contains("slides/slide4.xml"));
    assert!(rels.contains("notesMasters/notesMaster1.xml") && rels.contains("slideMasters/slideMaster1.xml"));
    let types = part(&cut.zip, "[Content_Types].xml");
    assert!(types.contains("/ppt/slides/slide3.xml") && types.contains("/ppt/notesSlides/notesSlide3.xml") && types.contains("/ppt/presentation.xml"));
    assert!(!types.contains("/ppt/slides/slide4.xml") && !types.contains("/ppt/notesSlides/notesSlide5.xml"));
    assert!(types.contains("/docProps/core.xml") && types.contains("Extension=\"png\""));
    assert_closed(&cut.zip);
    assert_closed(&file);
}

#[test]
fn a_deck_with_fewer_slides_is_read_whole() {
    let file = write(&deck(2)).unwrap();
    let full = pptx_read::read(&file, &STANDARD).unwrap();
    let peek = first_slides(&file, &STANDARD, 5).unwrap();
    assert!(!peek.more);
    assert_eq!(peek.slide_count_total, 2);
    assert_eq!(peek.read.deck, full.deck);
    assert_closed(&cut_deck(&file, &STANDARD, 5).unwrap().zip);
}

#[test]
fn a_picture_only_a_dropped_slide_uses_is_left_out_and_the_first_slide_needs_none() {
    let file = write(&deck(40)).unwrap();
    let peek = first_slides(&file, &STANDARD, 1).unwrap();
    assert_eq!(peek.read.deck.slides.len(), 1);
    assert!(peek.read.deck.images.is_empty());
    let cut = cut_deck(&file, &STANDARD, 1).unwrap();
    let package = package::open(&cut.zip, &STANDARD).unwrap();
    assert!(!package.has("ppt/media/image1.png") && !package.has("ppt/media/image2.png"));
    assert!(package.has("ppt/slides/slide1.xml") && !package.has("ppt/slides/slide2.xml"));
    assert_closed(&cut.zip);
}

#[test]
fn files_that_are_no_deck_are_refused_with_a_reason() {
    assert_eq!(first_slides(b"", &STANDARD, 3).unwrap_err(), Refusal::Empty);
    assert_eq!(first_slides(b"plain text", &STANDARD, 3).unwrap_err(), Refusal::NotAZip);
    let word = crate::docx::write(&Document::default()).unwrap();
    assert_eq!(first_slides(&word, &STANDARD, 3).unwrap_err(), Refusal::WrongKind { found: PackageKind::Docx });
    let file = write(&deck(3)).unwrap();
    let tight = Limits { max_file_bytes: 100, ..STANDARD };
    assert!(matches!(first_slides(&file, &tight, 3).unwrap_err(), Refusal::FileTooLarge { max: 100, .. }));
}

const PRESENTATION_XML: &str = "<?xml version=\"1.0\"?><p:presentation xmlns:p=\"urn:p\" xmlns:r=\"urn:r\"><p:sldMasterIdLst><p:sldMasterId id=\"1\" r:id=\"rId1\"/></p:sldMasterIdLst>\
    <p:sldIdLst><p:sldId id=\"256\" r:id=\"rId2\"/><p:sldId id=\"257\" r:id=\"rId3\"></p:sldId><p:sldId id=\"258\" r:id=\"rId4\"/></p:sldIdLst>\
    <p:extLst><p:ext><p14:sectionLst xmlns:p14=\"urn:p14\"><p14:section><p14:sldIdLst><p14:sldId id=\"256\"/><p14:sldId id=\"257\"/></p14:sldIdLst></p14:section></p14:sectionLst></p:ext></p:extLst></p:presentation>";

#[test]
fn the_slides_are_the_presentations_own_list_and_not_a_sections() {
    let entries = slide_entries(PRESENTATION_XML);
    let ids: Vec<Option<&str>> = entries.iter().map(|e| e.rid.as_deref()).collect();
    assert_eq!(ids, vec![Some("rId2"), Some("rId3"), Some("rId4")]);
    assert_eq!(&PRESENTATION_XML[entries[1].start..entries[1].end], "<p:sldId id=\"257\" r:id=\"rId3\"></p:sldId>", "a whole element");
    assert!(slide_entries("<p:presentation/>").is_empty());
    assert!(slide_entries("<p:presentation><p:sldIdLst/></p:presentation>").is_empty());
    assert!(slide_entries("not xml at all").is_empty());
}

#[test]
fn cutting_entries_out_leaves_well_formed_text() {
    let entries = slide_entries(PRESENTATION_XML);
    let ranges: Vec<(usize, usize)> = entries[1..].iter().map(|e| (e.start, e.end)).collect();
    let cut = without(PRESENTATION_XML, &ranges);
    assert!(roxmltree::Document::parse(&cut).is_ok(), "{cut}");
    assert!(cut.contains("rId2") && !cut.contains("rId3") && !cut.contains("rId4"));
    assert!(cut.contains("p14:sldId id=\"257\""), "the section list is not touched");
    assert_eq!(without("abc", &[]), "abc");
    assert_eq!(without("abcdef", &[(1, 3), (4, 5)]), "adf");
    assert_eq!(without("abc", &[(2, 9)]), "ab", "a range past the end ends the text");
    let rels = "<Relationships><Relationship Id=\"rId1\" Target=\"a\"/><Relationship Id=\"rId2\" Target=\"b\"></Relationship><Relationship Id=\"rId3\" Target=\"c\"/></Relationships>";
    let kept = without_elements(rels, "Relationship", |tag| attr_text(tag, "Id").is_some_and(|id| id == "rId2"));
    assert_eq!(kept, "<Relationships><Relationship Id=\"rId1\" Target=\"a\"/><Relationship Id=\"rId3\" Target=\"c\"/></Relationships>");
}

#[test]
fn targets_are_resolved_from_the_part_that_names_them() {
    assert_eq!(resolve("ppt/slides/slide1.xml", "../media/image1.png"), "ppt/media/image1.png");
    assert_eq!(resolve("ppt/presentation.xml", "slides/slide1.xml"), "ppt/slides/slide1.xml");
    assert_eq!(resolve("ppt/slides/slide1.xml", "/ppt/theme/theme1.xml"), "ppt/theme/theme1.xml");
    assert_eq!(resolve("", "ppt/presentation.xml"), "ppt/presentation.xml");
    assert_eq!(resolve("ppt/slides/slide1.xml", "../../../../x.xml"), "x.xml", "steps above the root stop at the root");
    assert_eq!(resolve("ppt/slides/slide1.xml", "slide2.xml#top"), "ppt/slides/slide2.xml");
    assert_eq!(percent_decode("my%20pic%2Epng"), "my pic.png");
    assert_eq!(percent_decode("100%"), "100%");
    assert_eq!(percent_decode("%zz%4"), "%zz%4");
    assert_eq!(rels_of("ppt/slides/slide1.xml"), "ppt/slides/_rels/slide1.xml.rels");
    assert_eq!(rels_of("presentation.xml"), "_rels/presentation.xml.rels");

    let rels = "<Relationships><Relationship Id=\"rId1\" Type=\"http://x/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/>\
        <Relationship Id=\"rId2\" Type=\"http://x/slide\" Target=\"slide9.xml\"/>\
        <Relationship Id=\"rId3\" Type=\"http://x/hyperlink\" Target=\"https://example.org/\" TargetMode=\"External\"/>\
        <Relationship Id=\"rId4\" Type=\"http://x/image\" Target=\"../media/my%20pic.png\"/></Relationships>";
    assert_eq!(targets(rels, "ppt/slides/slide1.xml", false), vec!["ppt/slideLayouts/slideLayout1.xml", "ppt/media/my pic.png", "ppt/media/my%20pic.png"]);
    assert!(targets(rels, "ppt/presentation.xml", true).contains(&"ppt/slide9.xml".to_string()), "the presentation follows its slides");
}

#[test]
fn parts_of_slides_are_kept_only_when_a_kept_part_names_them() {
    let reached: HashSet<String> = ["ppt/slides/slide1.xml", "ppt/media/image1.png"].iter().map(|s| (*s).to_string()).collect();
    let mut budget = 1_000;
    assert!(keeps("ppt/slides/slide1.xml", 500, 100, &reached, &mut budget));
    assert_eq!(budget, 900, "a part of a slide is counted by its stored bytes");
    assert!(!keeps("ppt/slides/slide2.xml", 500, 100, &reached, &mut budget), "nothing names it");
    assert!(keeps("ppt/media/image1.png", 5_000, 400, &reached, &mut budget));
    assert!(!keeps("ppt/media/image1.png", 5_000, 4_000, &reached, &mut budget), "the budget is spent");
    let mut none = 0;
    assert!(keeps("ppt/slideMasters/slideMaster1.xml", 100_000, 9_000, &reached, &mut none), "masters are needed and never counted");
    assert!(keeps("ppt/theme/theme1.xml", COPY_XML_BYTES, 1, &reached, &mut none));
    assert!(!keeps("ppt/theme/theme1.xml", COPY_XML_BYTES + 1, 1, &reached, &mut none));
    assert!(!keeps("ppt/fonts/font1.fntdata", COPY_SMALL_BYTES + 1, 1, &reached, &mut budget), "a big font is left to the full import");
    assert!(!keeps("ppt/media/image1.png", MEDIA_BYTES + 1, 1, &reached, &mut budget), "a big picture is left to the full import");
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
    let file = write(&deck(12)).unwrap();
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
        match first_slides(&bytes, &STANDARD, 3) {
            Ok(_) => read_ok += 1,
            Err(Refusal::Unreadable(why)) if why.contains("stopped on this file") => panic!("the reader panicked on round {round}"),
            Err(_) => refused += 1,
        }
    }
    assert!(read_ok > 0 && refused > 0, "some flips are harmless and some are refused: {read_ok} read, {refused} refused");
}

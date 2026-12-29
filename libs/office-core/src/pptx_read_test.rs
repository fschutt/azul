use super::*;
use crate::{
    docx::ImageFormat,
    package::STANDARD,
    pptx::{self, TransitionKind},
};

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

/// What our writer makes, read by the viewer's parser: the shapes come back where they were put.
fn written() -> Deck {
    let loud = Run { text: "loud".into(), bold: true, italic: true, underline: true, size: 2800, color: Some([204, 0, 0]), font: Some("Georgia".into()), ..Run::default() };
    let mut title = Shape::new(609_600, 457_200, 10_972_800, 1_143_000, ShapeKind::Text(body(&["Quarterly review"])));
    title.role = Some(Role::Title);
    let bullets = TextBody {
        paragraphs: vec![
            Paragraph { runs: vec![Run::plain("first point")], bullet: true, ..Paragraph::default() },
            Paragraph { runs: vec![Run::plain("nested "), loud], bullet: true, level: 1, align: Align::Center },
        ],
        valign: VAlign::Middle,
    };
    Deck {
        title: "Quarterly review".into(),
        images: vec![Image { bytes: tiny_png(), format: ImageFormat::Png }],
        slides: vec![
            Slide {
                shapes: vec![
                    title,
                    Shape::new(609_600, 1_800_000, 10_972_800, 3_000_000, ShapeKind::Text(bullets)),
                    Shape::new(1_000_000, 5_000_000, 2_000_000, 1_000_000, ShapeKind::Geometry { preset: Preset::Ellipse, fill: Some([68, 114, 196]), stroke: Some([0, 0, 0]), stroke_emu: 12_700, text: body(&["in a shape"]) }),
                    Shape::new(8_000_000, 5_000_000, 3_000_000, 1_500_000, ShapeKind::Picture { image: 0, alt: String::new() }),
                    Shape::new(100_000, 100_000, 5_000_000, 700_000, ShapeKind::Table { rows: vec![vec!["a".into(), "b".into()], vec!["c".into(), "d".into()]], header: true }),
                ],
                notes: "Say this first.\nThen this.".into(),
                background: Some([250, 250, 240]),
                hidden: false,
                transition: Some(pptx::Transition { kind: TransitionKind::Fade, duration_ms: 500 }),
            },
            Slide { hidden: true, ..Slide::default() },
        ],
        ..Deck::default()
    }
}

fn shape_text(shape: &Shape) -> String {
    match &shape.kind {
        ShapeKind::Text(t) | ShapeKind::Geometry { text: t, .. } => t.text(),
        _ => String::new(),
    }
}

#[test]
fn what_the_writer_makes_the_parser_reads_back_in_place() {
    let file = pptx::write(&written()).unwrap();
    let read = read(&file, &STANDARD).unwrap();
    let deck = &read.deck;
    assert_eq!((deck.width, deck.height), (12_192_000, 6_858_000));
    assert_eq!(deck.slides.len(), 2);
    let first = &deck.slides[0];
    assert_eq!(first.notes.trim(), "Say this first.\nThen this.");
    assert_eq!(first.background, Some([250, 250, 240]));
    assert_eq!(first.transition, Some(pptx::Transition { kind: TransitionKind::Fade, duration_ms: 500 }));
    assert!(!first.hidden && deck.slides[1].hidden);
    let title = first.shapes.iter().find(|s| s.role == Some(Role::Title)).expect("the title placeholder");
    assert_eq!(shape_text(title), "Quarterly review");
    assert_eq!((title.x, title.y, title.w, title.h), (609_600, 457_200, 10_972_800, 1_143_000));
    let list = first.shapes.iter().find(|s| shape_text(s).starts_with("first point")).expect("the bullets");
    let ShapeKind::Text(text) = &list.kind else { panic!("a text box") };
    assert!(text.paragraphs.iter().all(|p| p.bullet), "{text:?}");
    assert_eq!(text.paragraphs[1].level, 1);
    assert_eq!(text.paragraphs[1].align, Align::Center);
    let loud = text.paragraphs[1].runs.iter().find(|r| r.text == "loud").expect("the loud run");
    assert!(loud.bold && loud.italic && loud.underline);
    assert_eq!((loud.size, loud.color, loud.font.as_deref()), (2800, Some([204, 0, 0]), Some("Georgia")));
    let shape = first.shapes.iter().find(|s| matches!(&s.kind, ShapeKind::Geometry { .. })).expect("the ellipse");
    let ShapeKind::Geometry { preset, fill, stroke, .. } = &shape.kind else { unreachable!() };
    assert_eq!((preset, *fill, *stroke), (&Preset::Ellipse, Some([68, 114, 196]), Some([0, 0, 0])));
    assert_eq!(shape_text(shape), "in a shape");
    assert_eq!(deck.images.len(), 1);
    assert!(first.shapes.iter().any(|s| matches!(&s.kind, ShapeKind::Picture { .. })));
    let table = first.shapes.iter().find_map(|s| if let ShapeKind::Table { rows, .. } = &s.kind { Some(rows) } else { None }).expect("the table");
    assert_eq!(table, &vec![vec!["a".to_string(), "b".to_string()], vec!["c".to_string(), "d".to_string()]]);
}

#[test]
fn the_report_counts_what_the_deck_does_not_hold() {
    let file = pptx::write(&written()).unwrap();
    let read = read(&file, &STANDARD).unwrap();
    assert!(read.report.is_empty(), "{:?}: a fade is kept and the master's look is applied", read.report);
}

#[test]
fn a_file_that_is_no_deck_is_refused_with_a_reason() {
    assert_eq!(read(b"", &STANDARD).unwrap_err(), Refusal::Empty);
    assert_eq!(read(b"plain text", &STANDARD).unwrap_err(), Refusal::NotAZip);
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
    let file = pptx::write(&written()).unwrap();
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

/// A presentation of a stranger names a colour of six bytes that are five letters.
#[test]
fn a_colour_with_a_letter_of_two_bytes_is_no_colour() {
    assert_eq!(color_of("aé123"), None);
    assert_eq!(color_of("#12é45"), None);
    assert_eq!(color_of("12"), None);
    assert_eq!(color_of("#0C0D0E80"), Some([0x0c, 0x0d, 0x0e]));
}

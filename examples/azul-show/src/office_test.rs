use super::*;

fn text_of(slide: &Slide, role: PlaceholderRole) -> String {
    slide.elements.iter().find(|e| e.placeholder == Some(role)).and_then(Element::body).map(TextBody::text).unwrap_or_default()
}

fn sample() -> Deck {
    let mut deck = Deck::new("d1", "Quarterly review", Theme::office(), SlideSize::Wide);
    let first = &mut deck.slides[0];
    first.notes = "Say hello.\nThen the numbers.".to_string();
    first.hidden = false;
    for e in &mut first.elements {
        match e.placeholder {
            Some(PlaceholderRole::Title) => e.body_mut().unwrap().set_text("Quarterly review"),
            Some(PlaceholderRole::Subtitle) => e.body_mut().unwrap().set_text("Sales and plans"),
            _ => {}
        }
    }
    let id = deck.mint();
    let mut body = TextBody::plain("a bullet\nanother", 36.0);
    for para in &mut body.paragraphs {
        para.bullet = true;
    }
    body.paragraphs[0].runs[0].bold = true;
    let mut text = Element::new(id, Frame { x: 100.0, y: 700.0, w: 900.0, h: 200.0, rotation: 10.0 }, ElementKind::Text { body });
    text.placeholder = None;
    deck.slides[0].elements.push(text);
    let id = deck.mint();
    deck.slides[0].elements.push(Element::new(
        id,
        Frame::new(1200.0, 700.0, 300.0, 200.0),
        ElementKind::Shape { shape: ShapeKind::Ellipse, fill: Some(Color::rgb(68, 114, 196)), stroke: Some(Color::rgb(0, 0, 0)), stroke_width: 4.0, body: TextBody::plain("in a shape", 32.0) },
    ));
    let id = deck.mint();
    deck.slides[0].elements.push(Element::new(id, Frame::new(100.0, 950.0, 900.0, 100.0), ElementKind::Table { rows: vec![vec!["a".into(), "b".into()], vec!["c".into(), "d".into()]], header: true }));
    deck.slides[0].transition = Transition { kind: TransitionKind::Fade, duration_ms: 500 };
    let slide = deck.add_slide(1, LayoutKind::TitleAndContent);
    deck.slides[slide].background = Some(Background::Solid { color: Color::rgb(250, 250, 240) });
    deck.slides[slide].hidden = true;
    deck
}

fn names() -> impl FnMut() -> String {
    let mut n = 0;
    move || {
        n += 1;
        format!("m{n}")
    }
}

#[test]
fn a_deck_goes_out_and_comes_back_with_its_text_places_notes_and_transitions() {
    let deck = sample();
    let word = to_office(&deck, 0, &|_| None);
    assert_eq!((word.width, word.height), (12_192_000, 6_858_000), "a wide deck is PowerPoint's wide size");
    assert_eq!(word.slides.len(), 2);
    let back = from_office(&word, "d2", &mut names());
    assert_eq!(back.deck.size, SlideSize::Wide);
    assert_eq!(back.deck.title, "Quarterly review");
    let (a, b) = (&deck.slides[0], &back.deck.slides[0]);
    assert_eq!(b.layout, LayoutKind::TitleSlide);
    assert_eq!(text_of(b, PlaceholderRole::Title), "Quarterly review");
    assert_eq!(text_of(b, PlaceholderRole::Subtitle), "Sales and plans");
    assert_eq!(b.notes, a.notes);
    assert_eq!(b.transition, a.transition);
    assert_eq!(b.elements.len(), a.elements.len());
    for (x, y) in a.elements.iter().zip(&b.elements) {
        for (u, v) in [(x.frame.x, y.frame.x), (x.frame.y, y.frame.y), (x.frame.w, y.frame.w), (x.frame.h, y.frame.h), (x.frame.rotation, y.frame.rotation)] {
            assert!((u - v).abs() < 0.01, "{u} vs {v}");
        }
    }
    let text = b.elements.iter().find(|e| e.placeholder.is_none() && matches!(e.kind, ElementKind::Text { .. })).and_then(Element::body).unwrap();
    assert!(text.paragraphs.iter().all(|p| p.bullet));
    assert!(text.paragraphs[0].runs[0].bold && !text.paragraphs[1].runs[0].bold);
    assert!((text.size - 36.0).abs() < 0.01);
    assert!(b.elements.iter().any(|e| matches!(&e.kind, ElementKind::Table { rows, header: true } if rows.len() == 2)));
    assert!(b.elements.iter().any(|e| matches!(&e.kind, ElementKind::Shape { shape: ShapeKind::Ellipse, stroke_width, .. } if (*stroke_width - 4.0).abs() < 0.01)));
    let second = &back.deck.slides[1];
    assert!(second.hidden);
    assert_eq!(second.background, Some(Background::Solid { color: Color::rgb(250, 250, 240) }));
}

#[test]
fn the_themes_inks_and_fonts_are_written_into_every_run() {
    let word = to_office(&sample(), 0, &|_| None);
    let p::ShapeKind::Text(title) = &word.slides[0].shapes[0].kind else { panic!("the title is text") };
    let run = &title.paragraphs[0].runs[0];
    assert_eq!(run.color, Some([0x1f, 0x1f, 0x1f]), "the title ink of the Office theme");
    assert_eq!(run.font.as_deref(), Some("Helvetica Neue"));
    assert_eq!(run.size, 4400, "the title of a title slide is 88 units, 44 points");
    assert_eq!(word.slides[1].background, Some([250, 250, 240]));
}

#[test]
fn a_four_to_three_deck_is_standard_and_other_ratios_are_scaled_onto_the_canvas() {
    let mut deck = Deck::new("d", "T", Theme::office(), SlideSize::Standard);
    deck.slides[0].elements.clear();
    let word = to_office(&deck, 0, &|_| None);
    assert_eq!((word.width, word.height), (9_144_000, 6_858_000));
    assert_eq!(from_office(&word, "x", &mut names()).deck.size, SlideSize::Standard);
    let mut a4 = word.clone();
    a4.width = 10_692_000;
    a4.height = 7_560_000;
    a4.slides[0].shapes.push(p::Shape::new(0, 0, 5_346_000, 3_780_000, p::ShapeKind::Text(p::TextBody::default())));
    let back = from_office(&a4, "x", &mut names());
    assert_eq!(back.deck.size, SlideSize::Standard, "ratio 1.41");
    let frame = back.deck.slides[0].elements.last().unwrap().frame;
    assert!((frame.w - 720.0).abs() < 0.01 && (frame.h - 540.0).abs() < 0.01, "half of the canvas in each direction: {frame:?}");
}

#[test]
fn pictures_that_the_deck_has_travel_and_pictures_it_lacks_are_left_out() {
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
    png.extend_from_slice(&[0, 0, 0, 2, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0, 0, 0, 0]);
    let mut deck = Deck::new("d", "T", Theme::office(), SlideSize::Wide);
    for key in ["media/a.png", "media/missing.png"] {
        let id = deck.mint();
        deck.slides[0].elements.push(Element::new(id, Frame::new(0.0, 0.0, 100.0, 100.0), ElementKind::Image { media: key.to_string(), fit: ImageFit::Contain }));
    }
    let bytes = png.clone();
    let word = to_office(&deck, 0, &move |key| (key == "media/a.png").then(|| bytes.clone()));
    assert_eq!(word.images.len(), 1);
    let back = from_office(&word, "d2", &mut names());
    assert_eq!(back.media, vec![("media/m1.png".to_string(), png)]);
    assert!(back.deck.slides[0].elements.iter().any(|e| matches!(&e.kind, ElementKind::Image { media, .. } if media == "media/m1.png")));
}

#[test]
fn more_slides_than_the_deck_takes_are_cut_and_counted() {
    let word = p::Deck { slides: (0..limits::MAX_SLIDES + 5).map(|_| p::Slide::default()).collect(), ..p::Deck::default() };
    let back = from_office(&word, "x", &mut names());
    assert_eq!(back.deck.slides.len(), limits::MAX_SLIDES);
    assert_eq!(back.slides_cut, 5);
    assert_eq!(from_office(&p::Deck::default(), "x", &mut names()).deck.slides.len(), 1, "an empty file is a deck of one title slide");
}

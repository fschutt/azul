//! What a deck file must be to be read: a stranger's file never reaches the editor with no slide,
//! or with more than the cap.

use super::*;

fn json_of(deck: &Deck) -> String {
    deck.to_json()
}

#[test]
fn a_deck_with_slides_reads_back() {
    let deck = sample_deck("d", Theme::office());
    let back = Deck::from_json(&json_of(&deck)).expect("a deck");
    assert_eq!(back, deck);
}

#[test]
fn a_deck_with_no_slide_is_refused_because_the_editor_indexes_the_current_slide() {
    let mut deck = sample_deck("d", Theme::office());
    deck.slides.clear();
    let said = Deck::from_json(&json_of(&deck)).expect_err("no slide");
    assert!(said.contains("at least one slide"), "{said}");
}

#[test]
fn a_deck_with_more_slides_than_the_cap_is_refused_with_both_numbers() {
    let mut deck = sample_deck("d", Theme::office());
    let first = deck.slides[0].clone();
    while deck.slides.len() <= crate::limits::MAX_SLIDES {
        deck.slides.push(first.clone());
    }
    let said = Deck::from_json(&json_of(&deck)).expect_err("too many");
    assert!(said.contains(&crate::limits::MAX_SLIDES.to_string()), "{said}");
    assert!(said.contains(&deck.slides.len().to_string()), "{said}");
}

#[test]
fn a_deck_of_exactly_the_cap_is_read() {
    let mut deck = sample_deck("d", Theme::office());
    let first = deck.slides[0].clone();
    deck.slides.truncate(1);
    while deck.slides.len() < crate::limits::MAX_SLIDES {
        deck.slides.push(first.clone());
    }
    assert!(Deck::from_json(&json_of(&deck)).is_ok());
}

#[test]
fn a_file_of_another_format_or_a_newer_version_is_still_refused() {
    let mut deck = sample_deck("d", Theme::office());
    deck.format = String::from("something.else");
    assert!(Deck::from_json(&json_of(&deck)).is_err());
    let mut newer = sample_deck("d", Theme::office());
    newer.version = DECK_VERSION + 1;
    assert!(Deck::from_json(&json_of(&newer)).is_err());
}

#[test]
fn the_showcase_deck_in_german_has_no_english_text_left() {
    let german = showcase_deck_in("showcase-1", "de-DE");
    assert_eq!((german.title.as_str(), german.slides.len()), ("Hafenlichterfest", showcase_deck("showcase-1").slides.len()));
    let (said, english) = (serde_json::to_string(&german).expect("JSON"), SHOWCASE);
    for (text, _) in crate::sample_de::GERMAN {
        assert!(english.contains(&format!("\"{text}\"")), "{text} is in the sample");
        assert!(!said.contains(&format!("\"{text}\"")), "{text} is said in German");
    }
}

#[test]
fn the_showcase_deck_reads_as_a_show_file_and_is_the_festival_plan_of_four_slides() {
    let deck = showcase_deck("showcase-1");
    assert_eq!(deck.id, "showcase-1", "it is a deck of its own, not the id of the file");
    assert_eq!(deck.title, "Harbor Lights Festival");
    let titles: Vec<String> = deck.slides.iter().map(Slide::title).collect();
    assert_eq!(
        titles,
        ["Harbor Lights Festival", "Three days on the waterfront", "The weekend schedule", "Thank you"]
    );
    assert!(Deck::from_json(SHOWCASE).is_ok(), "the file reads as any other .show file; the stand-in is for nothing");
}

/// A deck of one slide with one picture, the plain content of an older file.
fn deck_with_a_picture() -> Deck {
    let mut deck = Deck::new("d", "Picture", Theme::office(), SlideSize::Wide);
    let id = deck.mint();
    let picture = Element::new(
        id,
        Frame::new(100.0, 200.0, 300.0, 200.0),
        ElementKind::Image { media: String::from("media/a.png"), fit: ImageFit::Contain },
    );
    deck.slides[0].elements.push(picture);
    deck
}

#[test]
fn a_deck_of_the_first_version_reads_with_every_element_free_and_is_written_as_version_1() {
    let deck = deck_with_a_picture();
    let json = json_of(&deck);
    assert!(!json.contains("anchor") && !json.contains("pinned") && !json.contains("background_image"), "{json}");
    assert!(json.contains("\"version\": 1"), "{json}");
    let back = Deck::from_json(&json).expect("a deck");
    assert!(back.slides[0].elements.iter().all(|e| e.anchor.is_none() && !e.pinned));
    assert_eq!(back, deck);
    assert_eq!(deck.required_version(), DECK_BASE_VERSION);
}

#[test]
fn an_anchor_a_pin_an_embedded_block_or_a_background_picture_makes_the_file_version_2() {
    let anchored = |change: &dyn Fn(&mut Deck)| {
        let mut deck = deck_with_a_picture();
        change(&mut deck);
        deck
    };
    let decks = [
        anchored(&|d| d.slides[0].elements[2].anchor = Some(Anchor { role: PlaceholderRole::Body, after_paragraph: 1 })),
        anchored(&|d| d.slides[0].elements[2].pinned = true),
        anchored(&|d| {
            let id = d.mint();
            d.slides[0].elements.push(Element::new(
                id,
                Frame::new(0.0, 0.0, 10.0, 10.0),
                ElementKind::Embed { app: String::from("writer"), key: String::from("doc-1") },
            ));
        }),
        anchored(&|d| {
            d.slides[0].background_image = Some(BackgroundImage { media: String::from("media/bg.png"), fit: ImageFit::Cover });
        }),
    ];
    for deck in decks {
        assert_eq!(deck.required_version(), DECK_VERSION);
        let json = json_of(&deck);
        assert!(json.contains("\"version\": 2"), "{json}");
        let mut back = Deck::from_json(&json).expect("a deck");
        assert_eq!(back.version, DECK_VERSION);
        back.version = deck.version;
        assert_eq!(back, deck, "everything of version 2 is read back");
    }
}

#[test]
fn an_anchored_element_inside_a_group_counts_for_version_2() {
    let mut deck = deck_with_a_picture();
    let mut inner = deck.slides[0].elements.pop().expect("the picture");
    inner.pinned = true;
    let id = deck.mint();
    deck.slides[0].elements.push(Element::new(id, inner.frame, ElementKind::Group { children: vec![inner] }));
    assert_eq!(deck.required_version(), DECK_VERSION);
}

#[test]
fn a_newer_file_is_refused_with_its_reason_even_when_it_holds_an_element_this_app_does_not_know() {
    let json = r#"{"format": "azshow.deck", "version": 3, "id": "x", "title": "t", "slides": [{"elements": [{"type": "hologram"}]}]}"#;
    let said = Deck::from_json(json).expect_err("newer");
    assert!(said.contains("version 3") && said.contains("newer than this app reads"), "{said}");
    let said = Deck::from_json(r#"{"format": "other", "version": 1}"#).expect_err("another format");
    assert!(said.contains("not a deck file"), "{said}");
    let said = Deck::from_json("{ not json").expect_err("no json");
    assert!(said.starts_with("deck.json:"), "{said}");
}

#[test]
fn a_deck_written_as_a_newer_version_than_its_content_needs_stays_that_version() {
    let mut deck = deck_with_a_picture();
    deck.version = DECK_VERSION;
    assert!(json_of(&deck).contains("\"version\": 2"));
}

#[test]
fn switching_the_kind_keeps_the_id_the_anchor_the_pin_the_frame_and_the_animation() {
    let mut deck = deck_with_a_picture();
    let picture = deck.slides[0].elements.last_mut().expect("the picture");
    picture.anchor = Some(Anchor { role: PlaceholderRole::Body2, after_paragraph: 2 });
    picture.pinned = true;
    picture.animation = Some(Animation { effect: AnimationEffect::Fade, order: 1, duration_ms: 400 });
    let before = picture.clone();
    for to in [ObjectKind::Chart, ObjectKind::Table, ObjectKind::Embed, ObjectKind::Code, ObjectKind::Video, ObjectKind::Image] {
        assert!(picture.switch_kind(to), "{to:?}");
        assert_eq!(picture.object_kind(), Some(to));
        assert_eq!((picture.id, picture.anchor, picture.pinned), (before.id, before.anchor, before.pinned));
        assert_eq!((picture.frame, picture.animation), (before.frame, before.animation));
    }
}

#[test]
fn a_picture_and_a_video_hand_their_file_to_each_other_and_the_rest_start_empty() {
    let mut deck = deck_with_a_picture();
    let element = deck.slides[0].elements.last_mut().expect("the picture");
    assert!(element.switch_kind(ObjectKind::Video));
    assert_eq!(element.kind, ElementKind::Video { media: String::from("media/a.png") });
    assert!(element.switch_kind(ObjectKind::Image));
    assert!(matches!(&element.kind, ElementKind::Image { media, .. } if media == "media/a.png"));
    assert!(element.switch_kind(ObjectKind::Chart));
    assert!(element.switch_kind(ObjectKind::Image));
    assert!(matches!(&element.kind, ElementKind::Image { media, .. } if media.is_empty()), "the file was dropped on the way");
}

#[test]
fn text_a_shape_and_a_group_are_no_objects_and_the_kind_they_have_is_no_change() {
    let mut deck = deck_with_a_picture();
    let title = deck.slides[0].elements.first_mut().expect("the title placeholder");
    assert_eq!(title.object_kind(), None);
    let before = title.clone();
    assert!(!title.switch_kind(ObjectKind::Table));
    assert_eq!(*title, before);
    let picture = deck.slides[0].elements.last_mut().expect("the picture");
    assert!(!picture.switch_kind(ObjectKind::Image));
}

#[test]
fn every_new_object_has_the_kind_it_is_made_for() {
    for kind in ObjectKind::ALL {
        let mut element = Element::new(1, Frame::new(0.0, 0.0, 10.0, 10.0), kind.empty());
        // a block of code is a text, and a text is an object when it stands anchored
        element.anchor = Some(Anchor { role: PlaceholderRole::Body, after_paragraph: 0 });
        assert_eq!(element.object_kind(), Some(kind));
    }
}

#[test]
fn a_block_of_code_is_a_text_in_the_mono_font_that_stands_anchored() {
    let mut deck = deck_with_a_picture();
    let element = deck.slides[0].elements.last_mut().expect("the picture");
    assert!(element.switch_kind(ObjectKind::Code));
    let ElementKind::Text { body } = &element.kind else {
        panic!("a text");
    };
    assert_eq!(body.font.as_deref(), Some(CODE_FONT));
    assert_eq!(body.size, CODE_SIZE);
    assert_eq!(element.object_kind(), None, "free: no anchor, so it is a text box");
    element.anchor = Some(Anchor { role: PlaceholderRole::Body, after_paragraph: 0 });
    assert_eq!(element.object_kind(), Some(ObjectKind::Code));
    element.placeholder = Some(PlaceholderRole::Body);
    assert_eq!(element.object_kind(), None, "a placeholder is no object");
}

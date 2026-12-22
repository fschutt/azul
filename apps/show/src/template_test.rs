use super::*;
use crate::{
    limits::{MAX_TEMPLATE_BYTES, MAX_TEMPLATE_FIXED, MAX_TEMPLATE_MEDIA, MAX_TEMPLATE_PICTURE_BYTES},
    model::{Anchor, Color, ObjectKind, TextBody},
    structure::{insert_object, parts},
};

fn office() -> Theme {
    Theme::office()
}

/// A template of the code's layouts whose body text of "Title and Content" and "Comparison" stands
/// where `body` says, with an object slot of its own.
fn narrow_template() -> Template {
    let mut template = Template::from_code("narrow", "Narrow", office(), SlideSize::Wide);
    for spec in &mut template.layouts {
        for p in &mut spec.placeholders {
            if p.role == PlaceholderRole::Body {
                p.frame = Frame::new(100.0, 300.0, 900.0, 600.0);
                p.size = 30.0;
            }
        }
        for s in &mut spec.object_slots {
            if s.role == PlaceholderRole::Body {
                s.frame = Frame::new(100.0, 320.0, 900.0, 400.0);
            }
        }
    }
    template
}

/// A deck of a title slide and a content slide with text, two objects, a note and a pinned picture.
fn deck_with_content() -> Deck {
    let mut deck = Deck::new("d", "Test", office(), SlideSize::Wide);
    let slide = &mut deck.slides[0];
    for e in &mut slide.elements {
        match e.placeholder {
            Some(PlaceholderRole::Title) => e.body_mut().expect("body").set_text("Hello"),
            Some(PlaceholderRole::Subtitle) => e.body_mut().expect("body").set_text("World"),
            _ => {}
        }
    }
    let at = deck.add_slide(1, LayoutKind::TitleAndContent);
    for e in &mut deck.slides[at].elements {
        match e.placeholder {
            Some(PlaceholderRole::Title) => e.body_mut().expect("body").set_text("Content"),
            Some(PlaceholderRole::Body) => e.body_mut().expect("body").set_text("first\nsecond\nthird"),
            _ => {}
        }
    }
    deck.slides[at].notes = String::from("say it slowly");
    insert_object(&mut deck, at, Anchor { role: PlaceholderRole::Body, after_paragraph: 1 }, ObjectKind::Image).expect("a");
    insert_object(&mut deck, at, Anchor { role: PlaceholderRole::Body, after_paragraph: 3 }, ObjectKind::Table).expect("b");
    let pinned = insert_object(&mut deck, at, Anchor { role: PlaceholderRole::Body, after_paragraph: 2 }, ObjectKind::Chart)
        .expect("c");
    let element = deck.slides[at].element_mut(pinned).expect("the element");
    element.pinned = true;
    element.frame = Frame::new(1200.0, 300.0, 600.0, 400.0);
    deck
}

fn outlines(deck: &Deck) -> Vec<Vec<String>> {
    deck.slides.iter().map(|s| parts(s).iter().map(|p| p.outline()).collect()).collect()
}

fn body_frame(deck: &Deck, slide: usize) -> Frame {
    deck.slides[slide]
        .elements
        .iter()
        .find(|e| e.placeholder == Some(PlaceholderRole::Body))
        .expect("a body")
        .frame
}

fn logo() -> Element {
    Element::new(7, Frame::new(1700.0, 40.0, 160.0, 80.0), ElementKind::Image {
        media: String::from("media/logo.png"),
        fit: ImageFit::Contain,
    })
}

#[test]
fn every_built_in_template_has_the_seven_layouts_of_the_code() {
    let all = builtins(SlideSize::Wide);
    assert_eq!(all.len(), 1 + 5 * 3);
    let mut ids: Vec<&str> = all.iter().map(|t| t.id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), all.len(), "every id is its own");
    for template in &all {
        assert_eq!(template.layouts.len(), LayoutKind::ALL.len());
        for kind in LayoutKind::ALL {
            let spec = template.layout(kind).expect("a layout of every kind");
            assert_eq!(spec.placeholders, kind.placeholders(SlideSize::Wide));
            assert!(spec.fixed.is_empty() && spec.ground.is_none());
        }
        assert!(template.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'));
    }
    assert_eq!(all[0].id, "office");
    assert_eq!(all[1].name, "Stone Paper");
}

#[test]
fn a_layout_gets_a_slot_in_each_text_that_holds_objects() {
    let template = Template::from_code("t", "T", office(), SlideSize::Wide);
    let roles = |kind: LayoutKind| -> Vec<PlaceholderRole> {
        template.layout(kind).expect("layout").object_slots.iter().map(|s| s.role).collect()
    };
    assert_eq!(roles(LayoutKind::TitleAndContent), [PlaceholderRole::Body]);
    assert_eq!(roles(LayoutKind::TitleSlide), [PlaceholderRole::Subtitle]);
    assert_eq!(roles(LayoutKind::Comparison), [PlaceholderRole::Body, PlaceholderRole::Body2]);
    assert!(roles(LayoutKind::Blank).is_empty());
    // the slot is the middle of the text area, a third of its height
    let body = LayoutKind::TitleAndContent.placeholders(SlideSize::Wide).into_iter().find(|p| p.role == PlaceholderRole::Body).expect("body");
    let slot = template.layout(LayoutKind::TitleAndContent).expect("layout").object_slots[0].frame;
    assert_eq!(slot, Frame::new(body.frame.x + body.frame.w * 0.1, body.frame.y + body.frame.h * 0.3, body.frame.w * 0.8, body.frame.h * 0.4));
}

#[test]
fn a_template_comes_back_from_its_json() {
    let mut template = narrow_template();
    template.layouts[1].ground = Some(Ground::Gradient { from: Color::rgb(1, 2, 3), to: Color::rgb(4, 5, 6) });
    template.layouts[2].ground = Some(Ground::Solid { color: Color::rgb(9, 9, 9) });
    template.layouts[3].ground = Some(Ground::Image { media: String::from("media/ground.png"), fit: ImageFit::Cover });
    template.layouts[0].fixed.push(logo());
    let back = Template::from_json(&template.to_json()).expect("read");
    assert_eq!(back.diagnostics, []);
    assert_eq!(back.template, {
        let mut want = template.clone();
        want.layouts[0].fixed[0].id = 1;
        want
    });
    assert!(back.media.is_empty());
    assert!(template.to_json().contains("\"format\": \"azshow.template\""));
}

#[test]
fn a_template_file_carries_its_pictures_and_comes_back_whole() {
    let mut template = narrow_template();
    template.layouts[0].fixed.push(logo());
    template.layouts[3].ground = Some(Ground::Image { media: String::from("media/ground.png"), fit: ImageFit::Cover });
    let mut media = BTreeMap::new();
    media.insert(String::from("media/logo.png"), vec![0u8, 1, 2, 3, 255]);
    media.insert(String::from("media/ground.png"), (0..=255u8).collect::<Vec<u8>>());
    let text = write_file(&template, &media).expect("written");
    let back = read_file(&text).expect("read");
    assert_eq!(back.diagnostics, []);
    assert_eq!(back.media, media);
    assert_eq!(back.template.name, "Narrow");
    assert_eq!(back.template.layouts[3].ground, template.layouts[3].ground);
    assert_eq!(back.template.layouts[0].fixed.len(), 1);
    // a second trip writes the same text
    let again = write_file(&back.template, &back.media).expect("written");
    let twice = read_file(&again).expect("read");
    assert_eq!(twice.template, back.template);
    assert_eq!(twice.media, back.media);
    assert_eq!(TEMPLATE_EXTENSION, "azshowtpl");
}

#[test]
fn a_file_of_another_format_or_a_newer_version_is_refused_with_its_reason() {
    let template = narrow_template();
    let text = write_file(&template, &BTreeMap::new()).expect("written");
    let mut value: serde_json::Value = serde_json::from_str(&text).expect("json");
    value["version"] = 2.into();
    let newer = read_file(&value.to_string()).expect_err("a newer version");
    assert!(newer.contains("version 2") && newer.contains("up to version 1"), "{newer}");
    value["version"] = 1.into();
    value["format"] = "azshow.deck".into();
    let foreign = read_file(&value.to_string()).expect_err("another format");
    assert!(foreign.contains("azshow.deck"), "{foreign}");
    value.as_object_mut().expect("object").remove("format");
    let none = read_file(&value.to_string()).expect_err("no format");
    assert!(none.contains("no format"), "{none}");
    assert!(read_file("not json at all").is_err());
    assert!(read_file("").is_err());
    assert!(read_file("[1,2,3]").is_err());
    assert!(read_file("{\"format\":\"azshow.template\",\"version\":1}").is_err());
    // a number that is no number cannot be written and is refused when read, never a panic
    let mut nan = template.clone();
    nan.layouts[0].placeholders[0].frame.x = f32::NAN;
    assert!(read_file(&write_file(&nan, &BTreeMap::new()).expect("written")).is_err());
}

#[test]
fn a_file_over_the_cap_is_refused_in_mebibytes() {
    let big = " ".repeat(MAX_TEMPLATE_BYTES + 1);
    let refused = read_file(&big).expect_err("too big");
    assert!(refused.contains("32 MiB"), "{refused}");
    assert!(Template::from_json(&big).expect_err("too big").contains("MiB"));
    let mut media = BTreeMap::new();
    media.insert(String::from("media/a.png"), vec![0u8; MAX_TEMPLATE_PICTURE_BYTES + 1]);
    let refused = write_file(&narrow_template(), &media).expect_err("a picture too big");
    assert!(refused.contains("8 MiB") && refused.contains("media/a.png"), "{refused}");
    let mut many = BTreeMap::new();
    for n in 0..=MAX_TEMPLATE_MEDIA {
        many.insert(format!("media/{n}.png"), vec![1u8]);
    }
    assert!(write_file(&narrow_template(), &many).expect_err("too many").contains("64"));
}

#[test]
fn what_a_stranger_wrote_is_made_safe_and_counted() {
    let mut template = narrow_template();
    template.id = String::from("../../Etc/Passwd!!");
    template.name = "x".repeat(500);
    // three layouts left out
    template.layouts.truncate(4);
    // twenty copies of one placeholder, slots too
    let first = template.layouts[0].placeholders[0];
    template.layouts[0].placeholders = vec![first; 20];
    template.layouts[0].object_slots = vec![ObjectSlot { role: PlaceholderRole::Body, frame: Frame::new(1e9, -1e9, -5.0, 1e9) }; 20];
    template.layouts[0].placeholders[0].size = 1e9;
    template.layouts[0].placeholders[0].frame = Frame::new(1e9, -1e9, 1e30, 2.0);
    // fixed elements: forty texts, a table, a picture that leaves the folder, a picture beside the file
    let text = Element::new(3, Frame::new(0.0, 0.0, 10.0, 10.0), ElementKind::Text { body: TextBody::plain("n", 20.0) });
    let mut fixed = vec![Element::new(5, Frame::default(), ElementKind::Image { media: String::from("../secret.png"), fit: ImageFit::Contain })];
    fixed.extend(vec![text; 40]);
    fixed[1].placeholder = Some(PlaceholderRole::Title);
    fixed[1].anchor = Some(Anchor { role: PlaceholderRole::Body, after_paragraph: 0 });
    fixed[1].pinned = true;
    fixed.push(Element::new(4, Frame::default(), ElementKind::Table { rows: Vec::new(), header: false }));
    template.layouts[0].fixed = fixed;
    template.layouts[1].fixed.push(logo());
    template.layouts[2].ground = Some(Ground::Image { media: String::from("/etc/passwd"), fit: ImageFit::Cover });
    let read = Template::from_json(&template.to_json()).expect("read");
    let t = &read.template;
    assert_eq!(t.id, "etc-passwd");
    assert_eq!(t.name.chars().count(), crate::limits::MAX_TITLE_CHARS);
    assert_eq!(t.layouts.len(), LayoutKind::ALL.len());
    for (kind, spec) in LayoutKind::ALL.iter().zip(&t.layouts) {
        assert_eq!(spec.layout, *kind);
    }
    let first = &t.layouts[0];
    assert_eq!(first.placeholders.len(), 1);
    assert_eq!(first.placeholders[0].size, crate::limits::MAX_TEXT_SIZE);
    assert_eq!(first.placeholders[0].frame.x, crate::limits::MAX_FRAME);
    assert_eq!(first.placeholders[0].frame.y, -crate::limits::MAX_FRAME);
    assert_eq!(first.placeholders[0].frame.w, crate::limits::MAX_FRAME);
    assert_eq!(first.object_slots.len(), 1);
    assert_eq!(first.object_slots[0].frame.w, 0.0);
    assert_eq!(first.fixed.len(), MAX_TEMPLATE_FIXED);
    assert!(first.fixed.iter().enumerate().all(|(n, e)| e.id == n as u64 + 1 && e.placeholder.is_none() && e.anchor.is_none() && !e.pinned));
    assert_eq!(t.layouts[1].fixed.len(), 1);
    assert_eq!(t.layouts[2].ground, None);
    assert!(read.diagnostics.contains(&TemplateDiag::LayoutsFilled(3)), "{:?}", read.diagnostics);
    assert!(read.diagnostics.iter().any(|d| matches!(d, TemplateDiag::PartsCut(n) if *n >= 19 + 19 + 24 + 1)), "{:?}", read.diagnostics);
    assert!(read.diagnostics.contains(&TemplateDiag::PicturesLeftOut(2)), "{:?}", read.diagnostics);
}

#[test]
fn a_template_with_no_name_and_no_id_gets_both() {
    let mut template = narrow_template();
    template.id = String::from("!!!");
    template.name = String::from("   ");
    let read = Template::from_json(&template.to_json()).expect("read").template;
    assert_eq!((read.id.as_str(), read.name.as_str()), ("template", "template"));
    template.name = String::from("Quarterly Report 2026");
    template.id = String::new();
    let read = Template::from_json(&template.to_json()).expect("read").template;
    assert_eq!((read.id.as_str(), read.name.as_str()), ("quarterly-report-2026", "Quarterly Report 2026"));
}

#[test]
fn pictures_of_a_file_are_kept_by_key_and_left_out_when_unsafe_or_not_base64() {
    let template = narrow_template();
    let mut value: serde_json::Value = serde_json::from_str(&write_file(&template, &BTreeMap::new()).expect("written")).expect("json");
    let mut media = serde_json::Map::new();
    media.insert(String::from("media/ok.png"), STANDARD.encode([1u8, 2, 3]).into());
    media.insert(String::from("../evil.png"), STANDARD.encode([1u8]).into());
    media.insert(String::from("media/notbase64.png"), "***".into());
    media.insert(String::from("media/number.png"), 5.into());
    media.insert(String::from("media/big.png"), STANDARD.encode(vec![0u8; MAX_TEMPLATE_PICTURE_BYTES + 1]).into());
    value["media"] = serde_json::Value::Object(media);
    let read = read_file(&value.to_string()).expect("read");
    assert_eq!(read.media.keys().map(String::as_str).collect::<Vec<_>>(), ["media/ok.png"]);
    assert_eq!(read.media["media/ok.png"], [1u8, 2, 3]);
    assert!(read.diagnostics.contains(&TemplateDiag::PicturesLeftOut(4)), "{:?}", read.diagnostics);
}

#[test]
fn a_file_with_more_pictures_than_the_cap_keeps_the_cap_and_counts_the_rest() {
    let template = narrow_template();
    let mut value: serde_json::Value = serde_json::from_str(&write_file(&template, &BTreeMap::new()).expect("written")).expect("json");
    let mut media = serde_json::Map::new();
    for n in 0..MAX_TEMPLATE_MEDIA + 3 {
        media.insert(format!("media/many-{n:03}.png"), STANDARD.encode([n as u8]).into());
    }
    value["media"] = serde_json::Value::Object(media);
    let read = read_file(&value.to_string()).expect("read");
    assert_eq!(read.media.len(), MAX_TEMPLATE_MEDIA);
    assert!(read.diagnostics.contains(&TemplateDiag::PicturesLeftOut(3)), "{:?}", read.diagnostics);
}

#[test]
fn taking_a_template_changes_the_theme_and_the_frames_and_keeps_everything_else() {
    let mut deck = deck_with_content();
    let before = outlines(&deck);
    let notes = deck.slides[1].notes.clone();
    let pinned_before: Vec<Frame> = deck.slides[1].elements.iter().filter(|e| e.pinned).map(|e| e.frame).collect();
    assert_eq!(deck.required_version(), 2, "an anchor needs version 2 already");
    let mut template = narrow_template();
    template.theme.name = String::from("Narrow ink");
    deck.apply_template(&template);
    assert_eq!(outlines(&deck), before, "the structure is the same");
    assert_eq!(deck.slides[1].notes, notes);
    assert_eq!(deck.theme.name, "Narrow ink");
    assert_eq!(deck.template, Some(TemplateRef { id: String::from("narrow"), name: String::from("Narrow") }));
    assert_eq!(body_frame(&deck, 1), Frame::new(100.0, 300.0, 900.0, 600.0));
    let body = deck.slides[1].elements.iter().find(|e| e.placeholder == Some(PlaceholderRole::Body)).expect("body");
    assert_eq!(body.body().expect("text").size, 30.0);
    let pinned_after: Vec<Frame> = deck.slides[1].elements.iter().filter(|e| e.pinned).map(|e| e.frame).collect();
    assert_eq!(pinned_after, pinned_before, "a pinned element stays where it was put");
    // the two objects that stand in the text are in the slot of the template, side by side
    let slot = Frame::new(100.0, 320.0, 900.0, 400.0);
    let mut placed: Vec<&Element> = deck.slides[1].elements.iter().filter(|e| e.anchor.is_some() && !e.pinned).collect();
    placed.sort_by_key(|e| e.anchor.map(|a| a.after_paragraph));
    assert_eq!(placed.len(), 2);
    assert_eq!(placed[0].frame.x, slot.x);
    assert!(placed[1].frame.x >= placed[0].frame.x + placed[0].frame.w);
    assert!(placed[1].frame.x + placed[1].frame.w <= slot.x + slot.w + 0.01);
    assert!(placed.iter().all(|e| e.frame.y == slot.y && e.frame.h == slot.h));
    // taking it again changes nothing
    let once = deck.clone();
    deck.apply_template(&template);
    assert_eq!(deck, once);
}

#[test]
fn a_template_of_another_size_sets_the_size_and_scales_what_is_pinned() {
    let mut deck = deck_with_content();
    let mut template = Template::from_code("small", "Small", office(), SlideSize::Standard);
    template.theme.name = String::from("Small ink");
    deck.apply_template(&template);
    assert_eq!(deck.size, SlideSize::Standard);
    let pinned = deck.slides[1].elements.iter().find(|e| e.pinned).expect("pinned");
    assert_eq!(pinned.frame.x, 1200.0 * 0.75);
    assert_eq!(pinned.frame.w, 600.0 * 0.75);
    assert_eq!(body_frame(&deck, 1), LayoutKind::TitleAndContent.placeholders(SlideSize::Standard).into_iter().find(|p| p.role == PlaceholderRole::Body).expect("body").frame);
    // the deck's own size changes later: the layouts of the copy scale with it
    let mut wide = deck.clone();
    wide.set_size(SlideSize::Wide);
    let specs = wide.layout_specs(LayoutKind::TitleAndContent);
    let own = LayoutKind::TitleAndContent.placeholders(SlideSize::Standard);
    let k = SlideSize::Wide.width() / SlideSize::Standard.width();
    assert_eq!(specs.len(), own.len());
    for (got, own) in specs.iter().zip(&own) {
        assert!((got.frame.x - own.frame.x * k).abs() < 0.01 && (got.frame.w - own.frame.w * k).abs() < 0.01, "{got:?} {own:?}");
        assert_eq!((got.frame.y, got.frame.h), (own.frame.y, own.frame.h));
    }
}

#[test]
fn a_new_slide_and_a_reset_slide_use_the_layouts_of_the_template() {
    let mut deck = deck_with_content();
    deck.apply_template(&narrow_template());
    let at = deck.add_slide(2, LayoutKind::TitleAndContent);
    assert_eq!(body_frame(&deck, at), Frame::new(100.0, 300.0, 900.0, 600.0));
    let body = deck.slides[at].elements.iter_mut().find(|e| e.placeholder == Some(PlaceholderRole::Body)).expect("body");
    body.frame = Frame::new(5.0, 5.0, 50.0, 50.0);
    deck.reset_slide(at);
    assert_eq!(body_frame(&deck, at), Frame::new(100.0, 300.0, 900.0, 600.0));
    // a change of layout uses them too
    deck.apply_layout(at, LayoutKind::Comparison);
    let spec = deck.layout_specs(LayoutKind::Comparison);
    let body_spec = spec.iter().find(|s| s.role == PlaceholderRole::Body).expect("body spec");
    assert_eq!(body_spec.frame, Frame::new(100.0, 300.0, 900.0, 600.0));
    // a deck that let go of the template uses the code again
    deck.forget_template();
    assert_eq!(deck.template, None);
    let after = deck.add_slide(3, LayoutKind::TitleAndContent);
    assert_eq!(body_frame(&deck, after), LayoutKind::TitleAndContent.placeholders(SlideSize::Wide).into_iter().find(|p| p.role == PlaceholderRole::Body).expect("body").frame);
}

#[test]
fn the_deck_file_keeps_the_template_and_its_layouts_and_needs_version_two_for_them() {
    let mut plain = Deck::new("d", "Plain", office(), SlideSize::Wide);
    assert_eq!(plain.required_version(), 1);
    let json: serde_json::Value = serde_json::from_str(&plain.to_json()).expect("json");
    assert_eq!(json["version"], 1);
    assert!(json.get("template").is_none() && json.get("layouts").is_none());
    plain.apply_template(&narrow_template());
    assert_eq!(plain.required_version(), 2);
    let text = plain.to_json();
    let json: serde_json::Value = serde_json::from_str(&text).expect("json");
    assert_eq!(json["version"], 2);
    assert_eq!(json["template"]["id"], "narrow");
    let back = Deck::from_json(&text).expect("read");
    assert_eq!(back.template, plain.template);
    assert_eq!(back.layouts, plain.layouts);
    // an old deck with no template reads as it always did
    let old = Deck::from_json(&Deck::new("o", "Old", office(), SlideSize::Wide).to_json()).expect("read");
    assert!(old.template.is_none() && old.layouts.is_none());
}

#[test]
fn the_layouts_a_deck_file_carries_are_made_safe_too() {
    let mut deck = Deck::new("d", "Hostile", office(), SlideSize::Wide);
    deck.apply_template(&narrow_template());
    let layouts = deck.layouts.as_mut().expect("layouts");
    layouts.layouts.truncate(2);
    layouts.layouts[0].placeholders[0].frame = Frame::new(1e12, 0.0, 1.0, 1.0);
    layouts.layouts[0].fixed = vec![logo(); 100];
    deck.template = Some(TemplateRef { id: String::from("A/B"), name: String::new() });
    let back = Deck::from_json(&deck.to_json()).expect("read");
    let layouts = back.layouts.expect("layouts");
    assert_eq!(layouts.layouts.len(), LayoutKind::ALL.len());
    assert_eq!(layouts.layouts[0].placeholders[0].frame.x, crate::limits::MAX_FRAME);
    assert_eq!(layouts.layouts[0].fixed.len(), MAX_TEMPLATE_FIXED);
    assert_eq!(back.template, Some(TemplateRef { id: String::from("a-b"), name: String::from("a-b") }));
}

#[test]
fn objects_stand_side_by_side_in_the_order_of_the_text_and_a_pinned_one_stays() {
    let mut deck = Deck::new("d", "Slots", office(), SlideSize::Wide);
    deck.apply_layout(0, LayoutKind::TitleAndContent);
    let mut ids = Vec::new();
    for after in [2usize, 0, 1] {
        ids.push(insert_object(&mut deck, 0, Anchor { role: PlaceholderRole::Body, after_paragraph: after }, ObjectKind::Image).expect("id"));
    }
    let slot = deck.object_slot(LayoutKind::TitleAndContent, PlaceholderRole::Body);
    let frames: Vec<Frame> = [ids[1], ids[2], ids[0]].iter().map(|id| deck.slides[0].element(*id).expect("e").frame).collect();
    assert_eq!(frames[0].x, slot.x);
    for pair in frames.windows(2) {
        assert!(pair[1].x > pair[0].x + pair[0].w, "no overlap, side by side: {pair:?}");
        assert_eq!((pair[1].y, pair[1].h), (slot.y, slot.h));
    }
    assert!(frames[2].x + frames[2].w <= slot.x + slot.w + 0.01);
    // one object has the whole slot
    let mut one = Deck::new("d", "One", office(), SlideSize::Wide);
    one.apply_layout(0, LayoutKind::TitleAndContent);
    let id = insert_object(&mut one, 0, Anchor { role: PlaceholderRole::Body, after_paragraph: 0 }, ObjectKind::Chart).expect("id");
    assert_eq!(one.slides[0].element(id).expect("e").frame, slot);
    // a pinned one is not moved by placing again
    let held = Frame::new(7.0, 8.0, 90.0, 60.0);
    {
        let e = deck.slides[0].element_mut(ids[0]).expect("e");
        e.pinned = true;
        e.frame = held;
    }
    deck.place_objects(0);
    assert_eq!(deck.slides[0].element(ids[0]).expect("e").frame, held);
    // and the other two share the slot again
    let a = deck.slides[0].element(ids[1]).expect("e").frame;
    let b = deck.slides[0].element(ids[2]).expect("e").frame;
    assert_eq!(a.x, slot.x);
    assert!(b.x > a.x + a.w);
    // a free element (no anchor) is never moved
    let free = deck.mint();
    let mut e = Element::new(free, Frame::new(3.0, 4.0, 5.0, 6.0), ObjectKind::Image.empty());
    e.anchor = None;
    deck.slides[0].elements.push(e);
    deck.place_objects(0);
    assert_eq!(deck.slides[0].element(free).expect("e").frame, Frame::new(3.0, 4.0, 5.0, 6.0));
    deck.place_objects(99);
}

#[test]
fn an_object_stands_in_the_slot_of_its_role_and_falls_back_to_the_main_text() {
    let mut deck = Deck::new("d", "Columns", office(), SlideSize::Wide);
    deck.apply_layout(0, LayoutKind::Comparison);
    let left = deck.object_slot(LayoutKind::Comparison, PlaceholderRole::Body);
    let right = deck.object_slot(LayoutKind::Comparison, PlaceholderRole::Body2);
    assert!(right.x > left.x + left.w - 0.01, "the second column is to the right: {left:?} {right:?}");
    // a title is one line: its objects stand in the main text
    assert_eq!(deck.object_slot(LayoutKind::TitleAndContent, PlaceholderRole::Title), deck.object_slot(LayoutKind::TitleAndContent, PlaceholderRole::Body));
    assert_eq!(deck.object_slot(LayoutKind::TitleAndContent, PlaceholderRole::Body2), deck.object_slot(LayoutKind::TitleAndContent, PlaceholderRole::Body));
    // a title slide's text is its subtitle
    let subtitle = LayoutKind::TitleSlide.placeholders(SlideSize::Wide).into_iter().find(|p| p.role == PlaceholderRole::Subtitle).expect("subtitle");
    let slot = deck.object_slot(LayoutKind::TitleSlide, PlaceholderRole::Subtitle);
    assert_eq!(slot, Frame::new(subtitle.frame.x + subtitle.frame.w * 0.1, subtitle.frame.y + subtitle.frame.h * 0.3, subtitle.frame.w * 0.8, subtitle.frame.h * 0.4));
    // a blank slide has no text: the middle of the slide
    let blank = deck.object_slot(LayoutKind::Blank, PlaceholderRole::Body);
    assert!(blank.w > 0.0 && blank.h > 0.0 && blank.x + blank.w <= SlideSize::Wide.width());
    // the template's slots win over the code's, scaled with the deck
    deck.apply_template(&narrow_template());
    assert_eq!(deck.object_slot(LayoutKind::TitleAndContent, PlaceholderRole::Body), Frame::new(100.0, 320.0, 900.0, 400.0));
    // a role the template has no slot for uses the main slot
    assert_eq!(deck.object_slot(LayoutKind::TitleAndContent, PlaceholderRole::Body2), Frame::new(100.0, 320.0, 900.0, 400.0));
}

#[test]
fn a_new_object_stands_in_the_slot_of_the_template() {
    let mut deck = Deck::new("d", "New", office(), SlideSize::Wide);
    deck.apply_layout(0, LayoutKind::TitleAndContent);
    deck.apply_template(&narrow_template());
    let id = insert_object(&mut deck, 0, Anchor { role: PlaceholderRole::Body, after_paragraph: 0 }, ObjectKind::Image).expect("id");
    assert_eq!(deck.slides[0].element(id).expect("e").frame, Frame::new(100.0, 320.0, 900.0, 400.0));
}

#[test]
fn a_name_becomes_a_folder_name() {
    assert_eq!(slug("Stone Paper"), "stone-paper");
    assert_eq!(slug("  --Annual Report (2026)!  "), "annual-report-2026");
    assert_eq!(slug("\u{00e4}\u{00f6}"), "");
    assert_eq!(slug(""), "");
    assert!(slug(&"a".repeat(1000)).chars().count() <= crate::limits::MAX_TITLE_CHARS);
}

#[test]
fn a_template_names_its_pictures_and_a_deck_gets_them_under_names_of_its_own() {
    let mut template = narrow_template();
    template.layouts[0].fixed.push(logo());
    template.layouts[1].fixed.push(logo());
    template.layouts[2].ground = Some(Ground::Image { media: String::from("pictures/dark ground.png"), fit: ImageFit::Cover });
    assert_eq!(template.media_keys(), ["media/logo.png", "pictures/dark ground.png"]);
    let (for_deck, changed) = template.for_deck();
    assert_eq!(
        changed,
        [
            (String::from("media/logo.png"), String::from("media/tpl-narrow-logo.png")),
            (String::from("pictures/dark ground.png"), String::from("media/tpl-narrow-pictures-dark-ground.png")),
        ]
    );
    assert_eq!(for_deck.media_keys(), ["media/tpl-narrow-logo.png", "media/tpl-narrow-pictures-dark-ground.png"]);
    assert_eq!(template.media_keys().len(), 2, "the template itself is as it was");
    // a key of the deck's folder is one plain name
    for (_, new) in &changed {
        assert!(new.starts_with("media/") && !new["media/".len()..].contains('/') && new.is_ascii());
    }
    let mut deck = Deck::new("d", "Pictures", office(), SlideSize::Wide);
    assert!(deck.layouts.is_none() && deck.fixed_elements(LayoutKind::TitleSlide).is_empty());
    deck.apply_template(&for_deck);
    assert_eq!(deck.layouts.as_ref().expect("layouts").media_keys(), for_deck.media_keys());
    assert_eq!(deck_media_key("t", "a/b c.png"), "media/tpl-t-a-b-c.png");
    assert_eq!(deck_media_key("t", "media/x.png"), "media/tpl-t-x.png");
}

#[test]
fn the_ground_and_the_fixed_elements_of_a_layout_are_the_decks_and_scale_with_its_size() {
    let mut template = narrow_template();
    template.layouts[1].fixed.push(logo());
    template.layouts[1].ground = Some(Ground::Solid { color: Color::rgb(1, 2, 3) });
    let mut deck = Deck::new("d", "Fixed", office(), SlideSize::Wide);
    deck.apply_template(&template);
    let kind = template.layouts[1].layout;
    assert_eq!(deck.ground_of(kind), Some(&Ground::Solid { color: Color::rgb(1, 2, 3) }));
    assert_eq!(deck.ground_of(template.layouts[0].layout), None);
    let fixed = deck.fixed_elements(kind);
    assert_eq!(fixed.len(), 1);
    assert_eq!(fixed[0].frame, logo().frame);
    assert!(deck.fixed_elements(template.layouts[0].layout).is_empty());
    deck.set_size(SlideSize::Standard);
    let fixed = deck.fixed_elements(kind);
    assert_eq!(fixed[0].frame.x, logo().frame.x * 0.75);
    assert_eq!(fixed[0].frame.w, logo().frame.w * 0.75);
    assert_eq!((fixed[0].frame.y, fixed[0].frame.h), (logo().frame.y, logo().frame.h));
    assert!(deck.layout_spec(kind).is_some());
    deck.forget_template();
    assert!(deck.fixed_elements(kind).is_empty() && deck.ground_of(kind).is_none() && deck.layout_spec(kind).is_none());
}

#[test]
fn a_template_keeps_bullets_and_the_alignment_made_by_hand() {
    let mut deck = Deck::new("d", "Plain", Theme::office(), SlideSize::Wide);
    deck.add_slide(1, LayoutKind::TitleAndContent);
    let wanted = [("a plain line", false, Align::Center), ("a point", true, Align::Left)];
    if let Some(b) = deck.slides[1].elements.iter_mut().find(|e| e.placeholder == Some(PlaceholderRole::Body)).and_then(|e| e.body_mut()) {
        b.paragraphs = wanted
            .iter()
            .map(|(text, bullet, align)| crate::model::Paragraph { bullet: *bullet, align: *align, ..crate::model::Paragraph::plain(text) })
            .collect();
    }
    deck.apply_template(&builtins(SlideSize::Wide).pop().expect("a template"));
    let b = deck.slides[1].placeholder(PlaceholderRole::Body).and_then(Element::body).expect("a body");
    let got: Vec<(String, bool, Align)> = b.paragraphs.iter().map(|p| (p.text(), p.bullet, p.align)).collect();
    assert_eq!(got, wanted.map(|(t, b, a)| (t.to_string(), b, a)));
}

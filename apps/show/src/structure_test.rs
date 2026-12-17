//! The structure of a slide: what `parts` lists and in which order, how a layout is inferred, and
//! the edits that change the structure and keep the rest.

use super::*;
use crate::model::{Animation, AnimationEffect, ElementKind, Frame, ImageFit, Run, SlideSize, TextBody, Theme};

/// A deck of one slide of `layout`.
fn deck_of(layout: LayoutKind) -> Deck {
    let mut deck = Deck::new("d", "Test", Theme::office(), SlideSize::Wide);
    deck.apply_layout(0, layout);
    deck
}

/// Sets the paragraphs of the placeholder of `role`: `-` starts a bullet, each `>` a level deeper.
fn say(deck: &mut Deck, role: PlaceholderRole, lines: &[&str]) {
    let slide = &mut deck.slides[0];
    let body = slide
        .elements
        .iter_mut()
        .find(|e| e.placeholder == Some(role))
        .and_then(Element::body_mut)
        .expect("the placeholder");
    body.paragraphs = lines
        .iter()
        .map(|line| {
            let (bullet, level, text) = match line.strip_prefix('-') {
                Some(rest) => {
                    let level = rest.chars().take_while(|c| *c == '>').count();
                    (true, level as u8, rest.trim_start_matches('>').trim())
                }
                None => (false, 0, *line),
            };
            Paragraph {
                runs: if text.is_empty() { Vec::new() } else { vec![Run::plain(text)] },
                align: Align::Left,
                bullet,
                level,
            }
        })
        .collect();
}

fn object(deck: &mut Deck, kind: ObjectKind, role: PlaceholderRole, after: usize) -> u64 {
    let anchor = Anchor { role, after_paragraph: after };
    insert_object(deck, 0, anchor, kind).expect("an object")
}

fn lines(deck: &Deck) -> Vec<String> {
    outline(&deck.slides[0])
}

#[test]
fn a_slide_reads_title_subtitle_then_the_columns_in_order() {
    let mut deck = deck_of(LayoutKind::Comparison);
    say(&mut deck, PlaceholderRole::Body2, &["- right one"]);
    say(&mut deck, PlaceholderRole::Heading2, &["Right"]);
    say(&mut deck, PlaceholderRole::Body, &["- left one", "-> left deeper"]);
    say(&mut deck, PlaceholderRole::Heading, &["Left"]);
    say(&mut deck, PlaceholderRole::Title, &["Compare"]);
    assert_eq!(
        lines(&deck),
        [
            "title: Compare",
            "heading: Left",
            "body (bullet 0): left one",
            "body (bullet 1): left deeper",
            "heading2: Right",
            "body2 (bullet 0): right one",
        ]
    );
}

#[test]
fn an_empty_placeholder_and_an_empty_paragraph_are_no_part() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    assert!(parts(&deck.slides[0]).is_empty());
    say(&mut deck, PlaceholderRole::Body, &["first", "", "third"]);
    let list = parts(&deck.slides[0]);
    assert_eq!(list.len(), 2);
    // the index is the paragraph's place among all of them, the empty one included
    let indexes: Vec<usize> = list
        .iter()
        .filter_map(|p| if let Part::Text(t) = p { Some(t.index) } else { None })
        .collect();
    assert_eq!(indexes, [0, 2]);
}

#[test]
fn an_object_stands_after_the_paragraphs_its_anchor_counts() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Body, &["one", "two", "three"]);
    object(&mut deck, ObjectKind::Chart, PlaceholderRole::Body, 2);
    object(&mut deck, ObjectKind::Image, PlaceholderRole::Body, 0);
    object(&mut deck, ObjectKind::Table, PlaceholderRole::Body, 99);
    assert_eq!(
        lines(&deck),
        [
            "object image after Body 0",
            "body: one",
            "body: two",
            "object chart after Body 2",
            "body: three",
            "object table after Body 99",
        ]
    );
}

#[test]
fn objects_of_one_anchor_keep_their_z_order() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Body, &["one"]);
    let first = object(&mut deck, ObjectKind::Video, PlaceholderRole::Body, 1);
    let second = object(&mut deck, ObjectKind::Embed, PlaceholderRole::Body, 1);
    let ids: Vec<u64> = parts(&deck.slides[0])
        .iter()
        .filter_map(|p| if let Part::Object(o) = p { Some(o.element) } else { None })
        .collect();
    assert_eq!(ids, [first, second]);
}

#[test]
fn an_object_of_a_text_the_slide_lacks_stands_in_its_roles_place() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Title, &["Title"]);
    say(&mut deck, PlaceholderRole::Body, &["body"]);
    object(&mut deck, ObjectKind::Image, PlaceholderRole::Body2, 0);
    assert_eq!(lines(&deck), ["title: Title", "body: body", "object image after Body2 0"]);
}

#[test]
fn what_is_not_anchored_is_a_free_part_at_the_end_whatever_its_kind() {
    let mut deck = deck_of(LayoutKind::TitleOnly);
    let slide_size = deck.size;
    let a = deck.mint();
    let b = deck.mint();
    let c = deck.mint();
    let frame = Frame::new(0.0, 0.0, 100.0, 100.0);
    deck.slides[0].elements.push(Element::new(
        a,
        frame,
        ElementKind::Shape {
            shape: ShapeKind::Ellipse,
            fill: None,
            stroke: None,
            stroke_width: 0.0,
            body: TextBody::default(),
        },
    ));
    deck.slides[0]
        .elements
        .push(Element::new(b, frame, ElementKind::Text { body: TextBody::plain("a note", 30.0) }));
    deck.slides[0].elements.push(Element::new(
        c,
        frame,
        ElementKind::Image { media: String::from("media/x.png"), fit: ImageFit::Contain },
    ));
    let _ = slide_size;
    assert_eq!(lines(&deck), ["free shape Ellipse", "free text box", "free image"]);
}

#[test]
fn a_second_placeholder_of_one_role_and_an_anchor_on_a_text_are_read_as_free() {
    let mut deck = deck_of(LayoutKind::TitleOnly);
    say(&mut deck, PlaceholderRole::Title, &["Title"]);
    let extra = deck.mint();
    let mut second = Element::new(extra, Frame::new(0.0, 0.0, 10.0, 10.0), ElementKind::Text { body: TextBody::plain("again", 20.0) });
    second.placeholder = Some(PlaceholderRole::Title);
    second.anchor = Some(Anchor { role: PlaceholderRole::Body, after_paragraph: 0 });
    deck.slides[0].elements.push(second);
    assert_eq!(lines(&deck), ["title: Title", "free text box"]);
}

#[test]
fn a_pinned_object_says_so_in_its_outline() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    let id = object(&mut deck, ObjectKind::Image, PlaceholderRole::Body, 0);
    deck.slides[0].element_mut(id).expect("it").pinned = true;
    assert_eq!(lines(&deck), ["object image after Body 0 pinned"]);
}

// ==== the layout of a block that names none ====

fn hints(first: bool, title: bool, plain: usize, bullets: usize, objects: usize) -> Hints {
    Hints { first_slide: first, title, plain, bullets, objects, ..Hints::default() }
}

#[test]
fn a_layout_is_inferred_from_the_five_cases() {
    // the first slide: a title and one plain paragraph
    assert_eq!(infer_layout(&hints(true, true, 1, 0, 0)), LayoutKind::TitleSlide);
    // not the first slide: the same is a slide of text
    assert_eq!(infer_layout(&hints(false, true, 1, 0, 0)), LayoutKind::TitleAndContent);
    // a title alone
    assert_eq!(infer_layout(&hints(false, true, 0, 0, 0)), LayoutKind::TitleOnly);
    assert_eq!(infer_layout(&hints(true, true, 0, 0, 0)), LayoutKind::TitleOnly);
    // text and bullets
    assert_eq!(infer_layout(&hints(false, true, 1, 3, 0)), LayoutKind::TitleAndContent);
    assert_eq!(infer_layout(&hints(true, true, 0, 2, 0)), LayoutKind::TitleAndContent);
    // a title and a picture
    assert_eq!(infer_layout(&hints(true, true, 0, 0, 1)), LayoutKind::TitleAndContent);
    // text without a title
    assert_eq!(infer_layout(&hints(false, false, 2, 0, 0)), LayoutKind::TitleAndContent);
    // nothing
    assert_eq!(infer_layout(&hints(false, false, 0, 0, 0)), LayoutKind::Blank);
}

#[test]
fn two_columns_are_two_content_and_headings_over_them_a_comparison() {
    let mut two = hints(false, true, 1, 0, 0);
    two.columns = true;
    assert_eq!(infer_layout(&two), LayoutKind::TwoContent);
    two.column_headings = true;
    assert_eq!(infer_layout(&two), LayoutKind::Comparison);
}

#[test]
fn the_hints_of_a_slide_follow_its_parts() {
    let mut deck = deck_of(LayoutKind::Comparison);
    say(&mut deck, PlaceholderRole::Title, &["T"]);
    say(&mut deck, PlaceholderRole::Heading, &["L"]);
    say(&mut deck, PlaceholderRole::Heading2, &["R"]);
    say(&mut deck, PlaceholderRole::Body2, &["x"]);
    let hints = Hints::of_parts(&parts(&deck.slides[0]), false);
    assert!(hints.title && hints.columns && hints.column_headings);
    assert_eq!(infer_layout(&hints), LayoutKind::Comparison);
    let mut deck = deck_of(LayoutKind::TitleSlide);
    say(&mut deck, PlaceholderRole::Title, &["Deck"]);
    say(&mut deck, PlaceholderRole::Subtitle, &["Q3"]);
    let hints = Hints::of_parts(&parts(&deck.slides[0]), true);
    assert_eq!((hints.plain, hints.bullets, hints.objects), (1, 0, 0));
    assert_eq!(infer_layout(&hints), LayoutKind::TitleSlide);
}

#[test]
fn an_object_in_the_second_column_makes_the_slide_two_columns() {
    let mut deck = deck_of(LayoutKind::TwoContent);
    object(&mut deck, ObjectKind::Chart, PlaceholderRole::Body2, 0);
    let hints = Hints::of_parts(&parts(&deck.slides[0]), false);
    assert!(hints.columns);
    assert_eq!(hints.objects, 0, "it is in the second column, not in the text");
}

#[test]
fn the_main_text_of_a_title_or_section_slide_is_the_subtitle_and_of_the_others_the_body() {
    assert_eq!(main_role(LayoutKind::TitleSlide), PlaceholderRole::Subtitle);
    assert_eq!(main_role(LayoutKind::SectionHeader), PlaceholderRole::Subtitle);
    for layout in [LayoutKind::TitleAndContent, LayoutKind::TwoContent, LayoutKind::Comparison, LayoutKind::TitleOnly, LayoutKind::Blank] {
        assert_eq!(main_role(layout), PlaceholderRole::Body);
    }
}

#[test]
fn the_roles_have_one_reading_order_and_it_is_the_one_of_the_list() {
    let ranks: Vec<u8> = ROLES.iter().map(|r| rank(*r)).collect();
    assert_eq!(ranks, [0, 1, 2, 3, 4, 5]);
}

// ==== edits ====

fn text_of(deck: &Deck, role: PlaceholderRole) -> String {
    deck.slides[0].placeholder(role).and_then(Element::body).map(TextBody::text).unwrap_or_default()
}

fn id_of(deck: &Deck, role: PlaceholderRole) -> u64 {
    deck.slides[0].placeholder(role).expect("the placeholder").id
}

#[test]
fn demoting_goes_plain_then_bullet_then_deeper_up_to_the_cap_and_promoting_goes_back() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Body, &["text"]);
    let body = id_of(&deck, PlaceholderRole::Body);
    assert!(!promote(&mut deck.slides[0], body, 0), "a plain paragraph is at the top");
    assert!(demote(&mut deck.slides[0], body, 0));
    assert_eq!(lines(&deck), ["body (bullet 0): text"]);
    for level in 1..=MAX_LIST_LEVEL {
        assert!(demote(&mut deck.slides[0], body, 0));
        assert_eq!(deck.slides[0].placeholder(PlaceholderRole::Body).and_then(Element::body).map(|b| b.paragraphs[0].level), Some(level));
    }
    assert!(!demote(&mut deck.slides[0], body, 0), "the deepest level is the cap");
    for _ in 0..=MAX_LIST_LEVEL {
        assert!(promote(&mut deck.slides[0], body, 0));
    }
    assert_eq!(lines(&deck), ["body: text"]);
    assert!(!promote(&mut deck.slides[0], body, 7), "a paragraph that is not there");
    assert!(!demote(&mut deck.slides[0], 9999, 0), "an element that is not there");
}

#[test]
fn making_a_paragraph_the_title_puts_the_old_title_where_it_stood() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Title, &["Old title"]);
    say(&mut deck, PlaceholderRole::Body, &["- a", "- Big idea", "- c"]);
    let body = id_of(&deck, PlaceholderRole::Body);
    assert!(make_title(&mut deck, 0, body, 1));
    assert_eq!(text_of(&deck, PlaceholderRole::Title), "Big idea");
    assert_eq!(
        lines(&deck),
        ["title: Big idea", "body (bullet 0): a", "body (bullet 0): Old title", "body (bullet 0): c"]
    );
}

#[test]
fn making_a_paragraph_the_title_of_a_slide_without_a_title_makes_the_title() {
    let mut deck = deck_of(LayoutKind::Blank);
    let id = deck.mint();
    deck.slides[0].elements.push({
        let mut e = Element::new(id, Frame::new(0.0, 0.0, 100.0, 100.0), ElementKind::Text { body: TextBody::plain("Only line", 30.0) });
        e.placeholder = Some(PlaceholderRole::Body);
        e
    });
    assert!(make_title(&mut deck, 0, id, 0));
    assert_eq!(text_of(&deck, PlaceholderRole::Title), "Only line");
    assert!(deck.slides[0].placeholder(PlaceholderRole::Body).is_some_and(|e| e.body().is_some_and(TextBody::is_empty)));
}

#[test]
fn a_title_stays_a_title_and_an_empty_or_missing_paragraph_is_no_title() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Title, &["Title"]);
    say(&mut deck, PlaceholderRole::Body, &["one", ""]);
    let (title, body) = (id_of(&deck, PlaceholderRole::Title), id_of(&deck, PlaceholderRole::Body));
    assert!(!make_title(&mut deck, 0, title, 0));
    assert!(!make_title(&mut deck, 0, body, 1), "an empty paragraph");
    assert!(!make_title(&mut deck, 0, body, 9));
    assert!(!make_title(&mut deck, 5, body, 0));
    assert!(!make_title(&mut deck, 0, 4242, 0));
    assert_eq!(text_of(&deck, PlaceholderRole::Title), "Title");
}

#[test]
fn making_a_title_keeps_the_size_and_ink_of_the_title_and_the_bullets_of_the_text() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Title, &["Old"]);
    say(&mut deck, PlaceholderRole::Body, &["-> deep one"]);
    {
        let body = deck.slides[0].elements.iter_mut().find(|e| e.placeholder == Some(PlaceholderRole::Title)).and_then(Element::body_mut).expect("title");
        body.size = 71.0;
        body.color = Some(crate::model::Color::rgb(1, 2, 3));
    }
    let body = id_of(&deck, PlaceholderRole::Body);
    assert!(make_title(&mut deck, 0, body, 0));
    let title = deck.slides[0].placeholder(PlaceholderRole::Title).and_then(Element::body).expect("title");
    assert_eq!(title.size, 71.0);
    assert_eq!(title.color, Some(crate::model::Color::rgb(1, 2, 3)));
    assert!(!title.paragraphs[0].bullet && title.paragraphs[0].level == 0);
    assert_eq!(lines(&deck), ["title: deep one", "body (bullet 1): Old"]);
}

#[test]
fn paragraphs_swap_in_their_own_text_and_do_not_leave_it() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Title, &["T"]);
    say(&mut deck, PlaceholderRole::Body, &["a", "b", "c"]);
    // parts: T a b c
    assert!(move_part(&mut deck.slides[0], 1, true));
    assert_eq!(lines(&deck), ["title: T", "body: b", "body: a", "body: c"]);
    assert!(move_part(&mut deck.slides[0], 3, false));
    assert_eq!(lines(&deck), ["title: T", "body: b", "body: c", "body: a"]);
    assert!(!move_part(&mut deck.slides[0], 1, false), "the first paragraph does not climb into the title");
    assert!(!move_part(&mut deck.slides[0], 3, true), "the last has nowhere to go");
    assert!(!move_part(&mut deck.slides[0], 9, true), "no such part");
}

#[test]
fn a_paragraph_steps_over_an_object_and_the_object_keeps_its_place_in_the_text() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Body, &["a", "b"]);
    object(&mut deck, ObjectKind::Image, PlaceholderRole::Body, 1);
    assert_eq!(lines(&deck), ["body: a", "object image after Body 1", "body: b"]);
    // a steps down over the picture: the picture is then before a
    assert!(move_part(&mut deck.slides[0], 0, true));
    assert_eq!(lines(&deck), ["object image after Body 0", "body: a", "body: b"]);
    // and back up
    assert!(move_part(&mut deck.slides[0], 1, false));
    assert_eq!(lines(&deck), ["body: a", "object image after Body 1", "body: b"]);
}

#[test]
fn an_object_steps_over_paragraphs_and_into_the_next_text_and_back() {
    let mut deck = deck_of(LayoutKind::TwoContent);
    say(&mut deck, PlaceholderRole::Body, &["a", "b"]);
    say(&mut deck, PlaceholderRole::Body2, &["x", "y"]);
    object(&mut deck, ObjectKind::Chart, PlaceholderRole::Body, 1);
    assert_eq!(lines(&deck), ["body: a", "object chart after Body 1", "body: b", "body2: x", "body2: y"]);
    assert!(move_part(&mut deck.slides[0], 1, true));
    assert_eq!(lines(&deck), ["body: a", "body: b", "object chart after Body 2", "body2: x", "body2: y"]);
    // over the first paragraph of the second text, into it
    assert!(move_part(&mut deck.slides[0], 2, true));
    assert_eq!(lines(&deck), ["body: a", "body: b", "body2: x", "object chart after Body2 1", "body2: y"]);
    assert!(move_part(&mut deck.slides[0], 3, false));
    assert_eq!(lines(&deck), ["body: a", "body: b", "object chart after Body2 0", "body2: x", "body2: y"]);
    // out of the second text, before the last paragraph of the first
    assert!(move_part(&mut deck.slides[0], 2, false));
    assert_eq!(lines(&deck), ["body: a", "object chart after Body 1", "body: b", "body2: x", "body2: y"]);
}

#[test]
fn an_object_that_was_anchored_past_the_end_steps_up_over_the_last_paragraph() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Body, &["a", "b"]);
    object(&mut deck, ObjectKind::Table, PlaceholderRole::Body, 99);
    assert!(move_part(&mut deck.slides[0], 2, false));
    assert_eq!(lines(&deck), ["body: a", "object table after Body 1", "body: b"]);
}

#[test]
fn two_objects_swap_their_places_and_a_free_part_does_not_move() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Body, &["a"]);
    let first = object(&mut deck, ObjectKind::Image, PlaceholderRole::Body, 1);
    let second = object(&mut deck, ObjectKind::Video, PlaceholderRole::Body, 1);
    assert!(move_part(&mut deck.slides[0], 2, false));
    let ids: Vec<u64> = parts(&deck.slides[0])
        .iter()
        .filter_map(|p| if let Part::Object(o) = p { Some(o.element) } else { None })
        .collect();
    assert_eq!(ids, [second, first]);
    // a free shape at the end
    let free = deck.mint();
    deck.slides[0].elements.push(Element::new(
        free,
        Frame::new(0.0, 0.0, 10.0, 10.0),
        ElementKind::Shape { shape: ShapeKind::Rect, fill: None, stroke: None, stroke_width: 0.0, body: TextBody::default() },
    ));
    let last = parts(&deck.slides[0]).len() - 1;
    assert!(!move_part(&mut deck.slides[0], last, false));
    assert!(!move_part(&mut deck.slides[0], last - 1, true));
}

#[test]
fn a_paragraph_does_not_step_into_a_neighbour_text_through_an_object_of_that_text() {
    let mut deck = deck_of(LayoutKind::TwoContent);
    say(&mut deck, PlaceholderRole::Body, &["a"]);
    object(&mut deck, ObjectKind::Chart, PlaceholderRole::Body2, 0);
    assert_eq!(lines(&deck), ["body: a", "object chart after Body2 0"]);
    assert!(!move_part(&mut deck.slides[0], 0, true));
}

#[test]
fn moving_parts_changes_nothing_but_the_order() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Body, &["a", "b", "c"]);
    let before = lines(&deck);
    let mut sorted_before = before.clone();
    sorted_before.sort();
    for at in 0..3 {
        for down in [true, false] {
            move_part(&mut deck.slides[0], at, down);
            let mut now = lines(&deck);
            now.sort();
            assert_eq!(now, sorted_before, "no part appears or disappears");
        }
    }
}

#[test]
fn switching_the_kind_of_a_part_keeps_where_it_stands_and_leaves_text_alone() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Body, &["a"]);
    let id = object(&mut deck, ObjectKind::Image, PlaceholderRole::Body, 1);
    deck.slides[0].element_mut(id).expect("it").animation = Some(Animation { effect: AnimationEffect::Zoom, order: 2, duration_ms: 300 });
    assert!(switch_kind(&mut deck.slides[0], id, ObjectKind::Chart));
    assert_eq!(lines(&deck), ["body: a", "object chart after Body 1"]);
    assert!(deck.slides[0].element(id).expect("it").animation.is_some());
    let body = id_of(&deck, PlaceholderRole::Body);
    assert!(!switch_kind(&mut deck.slides[0], body, ObjectKind::Chart), "text is no object");
    assert!(!switch_kind(&mut deck.slides[0], 777, ObjectKind::Chart));
}

#[test]
fn a_new_object_gets_a_frame_on_the_slide_in_the_texts_area_and_a_fresh_id() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    let first = object(&mut deck, ObjectKind::Image, PlaceholderRole::Body, 0);
    let second = object(&mut deck, ObjectKind::Image, PlaceholderRole::Body, 0);
    assert_ne!(first, second);
    let frame = deck.slides[0].element(first).expect("it").frame;
    assert!(frame.x >= 0.0 && frame.y >= 0.0);
    assert!(frame.x + frame.w <= deck.size.width() && frame.y + frame.h <= crate::model::SLIDE_HEIGHT);
    assert!(insert_object(&mut deck, 5, Anchor { role: PlaceholderRole::Body, after_paragraph: 0 }, ObjectKind::Table).is_none());
}

#[test]
fn a_new_object_on_a_title_slide_and_on_a_blank_slide_still_has_a_frame_on_the_slide() {
    for layout in LayoutKind::ALL {
        let mut deck = deck_of(layout);
        let id = object(&mut deck, ObjectKind::Chart, main_role(layout), 0);
        let frame = deck.slides[0].element(id).expect("it").frame;
        assert!(frame.w > 0.0 && frame.h > 0.0, "{layout:?}");
        assert!(frame.x + frame.w <= deck.size.width() && frame.y + frame.h <= crate::model::SLIDE_HEIGHT, "{layout:?}");
    }
}

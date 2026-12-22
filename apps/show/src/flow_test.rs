use super::*;
use crate::{
    limits::MAX_SLIDES,
    model::{Align, Anchor, Frame, ShapeKind, SlideSize, TextBody, Theme, Transition, TransitionKind},
    structure::{insert_object, parts},
};

// ==== a little notation for blocks ====

/// `---` a rule, `<key: value>` a directive, `# x` a title, `## x` a column heading, `- x` a bullet,
/// `x` a paragraph, `||` the second column, `[12]` the bubble of element 12, `[12 free]` a free one.
fn blocks(lines: &[&str]) -> Vec<FlowBlock> {
    lines
        .iter()
        .map(|line| {
            if *line == "---" {
                FlowBlock::Rule
            } else if *line == "||" {
                FlowBlock::Column
            } else if let Some(inner) = line.strip_prefix('<').and_then(|l| l.strip_suffix('>')) {
                let (key, value) = inner.split_once(": ").expect("key: value");
                FlowBlock::Directive { key: key.to_string(), value: value.to_string() }
            } else if let Some(inner) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                let free = inner.ends_with(" free");
                let id: u64 = inner.trim_end_matches(" free").parse().expect("an id");
                FlowBlock::Object { element: id, kind: None, free, detail: String::new() }
            } else if let Some(text) = line.strip_prefix("## ") {
                FlowBlock::Heading { level: 2, paragraph: Paragraph::plain(text) }
            } else if let Some(text) = line.strip_prefix("# ") {
                FlowBlock::Heading { level: 1, paragraph: Paragraph::plain(text) }
            } else if let Some(text) = line.strip_prefix("- ") {
                FlowBlock::Text(Paragraph { bullet: true, ..Paragraph::plain(text) })
            } else {
                FlowBlock::Text(Paragraph::plain(line))
            }
        })
        .collect()
}

/// The blocks in the same notation (an object shows its id).
fn lines(blocks: &[FlowBlock]) -> Vec<String> {
    blocks
        .iter()
        .map(|b| match b {
            FlowBlock::Rule => String::from("---"),
            FlowBlock::Column => String::from("||"),
            FlowBlock::Directive { key, value } => format!("<{key}: {value}>"),
            FlowBlock::Heading { level: 1, paragraph } => format!("# {}", paragraph.text()),
            FlowBlock::Heading { paragraph, .. } => format!("## {}", paragraph.text()),
            FlowBlock::Text(p) if p.bullet => format!("- {}", p.text()),
            FlowBlock::Text(p) => p.text(),
            FlowBlock::Object { element, free, .. } => format!("[{element}{}]", if *free { " free" } else { "" }),
        })
        .collect()
}

fn say(deck: &mut Deck, at: usize, role: PlaceholderRole, text: &str) {
    let e = deck.slides[at].elements.iter_mut().find(|e| e.placeholder == Some(role)).expect("a placeholder");
    e.body_mut().expect("text").set_text(text);
}

fn object(deck: &mut Deck, at: usize, after: usize, kind: ObjectKind) -> u64 {
    insert_object(deck, at, Anchor { role: PlaceholderRole::Body, after_paragraph: after }, kind).expect("an object")
}

/// Three slides: a title slide, "Alpha" with two bullets and a picture after the first, "Beta" with one
/// bullet and a table after it and a free shape.
pub(crate) fn deck() -> Deck {
    let mut deck = Deck::new("d", "Flow", Theme::office(), SlideSize::Wide);
    say(&mut deck, 0, PlaceholderRole::Title, "Intro");
    say(&mut deck, 0, PlaceholderRole::Subtitle, "Welcome");
    deck.add_slide(1, LayoutKind::TitleAndContent);
    say(&mut deck, 1, PlaceholderRole::Title, "Alpha");
    say(&mut deck, 1, PlaceholderRole::Body, "one\ntwo");
    object(&mut deck, 1, 1, ObjectKind::Image);
    deck.add_slide(2, LayoutKind::TitleAndContent);
    say(&mut deck, 2, PlaceholderRole::Title, "Beta");
    say(&mut deck, 2, PlaceholderRole::Body, "three");
    object(&mut deck, 2, 1, ObjectKind::Table);
    let id = deck.mint();
    let shape = Element::new(
        id,
        Frame::new(100.0, 100.0, 200.0, 100.0),
        ElementKind::Shape { shape: ShapeKind::Rect, fill: None, stroke: None, stroke_width: 0.0, body: TextBody::default() },
    );
    deck.slides[2].elements.push(shape);
    deck
}

fn ids(deck: &Deck) -> Vec<u64> {
    deck.slides.iter().map(|s| s.id).collect()
}

fn texts(deck: &Deck, at: usize) -> Vec<String> {
    crate::structure::outline(&deck.slides[at])
}

fn element_ids(deck: &Deck) -> Vec<u64> {
    let mut all: Vec<u64> = deck.slides.iter().flat_map(|s| s.elements.iter().map(|e| e.id)).collect();
    all.sort_unstable();
    all
}

/// The id of the one object element of slide `at` of that kind.
pub(crate) fn object_id(deck: &Deck, at: usize, kind: ObjectKind) -> u64 {
    deck.slides[at].elements.iter().find(|e| e.object_kind() == Some(kind)).expect("an object").id
}

fn sync_lines(deck: &mut Deck, edited: &[&str]) -> SyncReport {
    sync(deck, &blocks(edited))
}

// ==== the deck as blocks ====

#[test]
fn a_deck_is_a_list_of_blocks_with_a_rule_between_the_slides() {
    let deck = deck();
    let image = object_id(&deck, 1, ObjectKind::Image);
    let table = object_id(&deck, 2, ObjectKind::Table);
    let shape = deck.slides[2].elements.last().expect("the shape").id;
    assert_eq!(
        lines(&project(&deck)),
        [
            "# Intro".to_string(),
            "Welcome".to_string(),
            "---".to_string(),
            "# Alpha".to_string(),
            "- one".to_string(),
            format!("[{image}]"),
            "- two".to_string(),
            "---".to_string(),
            "# Beta".to_string(),
            "- three".to_string(),
            format!("[{table}]"),
            format!("[{shape} free]"),
        ]
    );
}

#[test]
fn a_slide_whose_layout_the_content_does_not_say_has_a_layout_line_and_so_do_its_settings() {
    let mut deck = Deck::new("d", "Settings", Theme::office(), SlideSize::Wide);
    deck.add_slide(1, LayoutKind::TitleAndContent);
    say(&mut deck, 1, PlaceholderRole::Title, "Only a title");
    deck.slides[1].hidden = true;
    deck.slides[1].section = Some(String::from("Part one"));
    deck.slides[1].transition = Transition { kind: TransitionKind::Fade, duration_ms: 500 };
    let shown = lines(&project_slide(&deck, 1));
    assert_eq!(shown, ["<section: Part one>", "<hidden: true>", "<transition: fade 500>", "# Only a title"], "a new slide with a title needs no line");
    deck.apply_layout(1, LayoutKind::SectionHeader);
    assert_eq!(lines(&project_slide(&deck, 1))[0], "<layout: section-header>", "a layout nobody would guess has one");
    assert!(project_slide(&deck, 9).is_empty());
}

#[test]
fn every_slide_has_a_line_to_write_in_and_an_empty_one_needs_no_layout_line() {
    let mut deck = Deck::new("d", "Empty", Theme::office(), SlideSize::Wide);
    deck.add_slide(1, LayoutKind::TitleAndContent);
    deck.add_slide(2, LayoutKind::Blank);
    deck.add_slide(3, LayoutKind::TwoContent);
    let shown = project(&deck);
    assert_eq!(lines(&shown), ["# ", "---", "# ", "---", "", "---", "<layout: two-content>", "# "]);
    // it is what the deck is: reading it back changes nothing
    let before = deck.clone();
    let report = sync(&mut deck, &shown);
    assert_eq!((report.changed, report.added, report.removed), (0, 0, 0));
    assert_eq!(deck, before);
}

/// The blocks of `lines`, each with the alignment `align`: what the editor gives lines typed after one another.
fn typed(lines: &[&str], align: Align) -> Vec<FlowBlock> {
    let mut out = blocks(lines);
    for block in &mut out {
        if let FlowBlock::Heading { paragraph, .. } | FlowBlock::Text(paragraph) = block {
            paragraph.align = align;
        }
    }
    out
}

fn aligned(deck: &Deck, at: usize, role: PlaceholderRole) -> Vec<Align> {
    deck.slides[at].placeholder(role).and_then(Element::body).expect("a text").paragraphs.iter().map(|p| p.align).collect()
}

#[test]
fn a_title_and_a_few_lines_typed_on_a_new_deck_are_the_title_slide_and_bullets_are_not() {
    let mut deck = Deck::new("d", "New", Theme::office(), SlideSize::Wide);
    assert_eq!(project(&deck), typed(&["# "], Align::Center), "the empty title stands where the slide has it");
    for lines in [&["# My talk"][..], &["# My talk", "", ""], &["# My talk", "Jane Doe"], &["# My talk", "Jane Doe", "May 2027"]] {
        sync(&mut deck, &typed(lines, Align::Center));
        assert_eq!(deck.slides[0].layout, LayoutKind::TitleSlide, "{lines:?}");
    }
    assert_eq!(aligned(&deck, 0, PlaceholderRole::Subtitle), [Align::Center, Align::Center]);
    assert_eq!(lines(&project(&deck)), ["# My talk", "Jane Doe", "May 2027"], "and no line has to name the layout");
    // bullets are the text of a slide: its layout has them at the left, and so have the lines that were centred with the old one
    let bullets = typed(&["# My talk", "- one", "- two"], Align::Center);
    let said = project(&deck);
    let (_, realigned) = sync_between(&mut deck, &said, &bullets, &mut Graveyard::default());
    assert_eq!(realigned, [0]);
    assert_eq!(deck.slides[0].layout, LayoutKind::TitleAndContent);
    assert_eq!(aligned(&deck, 0, PlaceholderRole::Body), [Align::Left, Align::Left]);
    assert_eq!(aligned(&deck, 0, PlaceholderRole::Title), [Align::Left]);
    assert_eq!(alignments(&bullets, &project_slide(&deck, 0)), [(0, Align::Left), (1, Align::Left), (2, Align::Left)], "the document is told");
}

#[test]
fn an_alignment_made_by_hand_stays_and_moves_no_other_text() {
    let mut deck = deck();
    for e in deck.slides[0].elements.iter_mut().filter(|e| e.placeholder == Some(PlaceholderRole::Title)) {
        e.body_mut().expect("text").paragraphs[0].align = Align::Left;
    }
    let mut edited = project(&deck);
    let at = lines(&edited).iter().position(|l| l == "Welcome").expect("a line");
    edited[at] = typed(&["Welcome all"], Align::Center).remove(0);
    sync(&mut deck, &edited);
    assert_eq!(aligned(&deck, 0, PlaceholderRole::Title), [Align::Left]);
    assert_eq!(aligned(&deck, 0, PlaceholderRole::Subtitle), [Align::Center]);
    // the left button on the subtitle
    edited[at] = typed(&["Welcome all"], Align::Left).remove(0);
    sync(&mut deck, &edited);
    assert_eq!(aligned(&deck, 0, PlaceholderRole::Subtitle), [Align::Left]);
}

#[test]
fn an_edit_keeps_what_lies_over_what() {
    let mut deck = deck();
    // a panel behind the title of the last slide, and the shape of the deck between title and text
    let panel = deck.mint();
    let slide = &mut deck.slides[2];
    let shape = slide.elements.pop().expect("the shape");
    let mut low = shape.clone();
    low.id = panel;
    slide.elements.insert(0, low);
    slide.elements.insert(2, shape);
    let order: Vec<u64> = slide.elements.iter().map(|e| e.id).collect();
    let mut edited = project(&deck);
    let at = lines(&edited).iter().position(|l| l == "- three").expect("a line");
    edited[at] = blocks(&["- three and more"]).remove(0);
    let report = sync(&mut deck, &edited);
    assert_eq!(report.changed, 1);
    assert_eq!(deck.slides[2].elements.iter().map(|e| e.id).collect::<Vec<_>>(), order);
}

#[test]
fn an_object_moved_by_hand_stays_where_it_is_when_its_slide_is_edited() {
    let mut ed = crate::editor::Editor::new(deck());
    ed.go_to(1);
    let image = object_id(&ed.deck, 1, ObjectKind::Image);
    let at = ed.slide().index_of(image).expect("the picture");
    let there = Frame { x: 1500.0, y: 20.0, w: 300.0, h: 200.0, rotation: 5.0 };
    ed.transform(&[at], &[there], true);
    let mut edited = project(&ed.deck);
    let at = lines(&edited).iter().position(|l| l == "- two").expect("a line");
    edited[at] = blocks(&["- two!"]).remove(0);
    sync(&mut ed.deck, &edited);
    assert_eq!(ed.deck.slides[1].element(image).expect("the picture").frame, there);
}

#[test]
fn blank_lines_between_two_lines_are_shown_and_stay() {
    let mut deck = deck();
    say(&mut deck, 1, PlaceholderRole::Body, "one\n\ntwo\n");
    let shown = project_slide(&deck, 1);
    assert_eq!(shown.iter().filter(|b| matches!(b, FlowBlock::Text(p) if is_blank(p))).count(), 2, "{:?}", lines(&shown));
    let mut edited = project(&deck);
    let at = lines(&edited).iter().position(|l| l == "- two").expect("a line");
    edited[at] = blocks(&["- two!"]).remove(0);
    sync(&mut deck, &edited);
    let body = deck.slides[1].placeholder(PlaceholderRole::Body).and_then(Element::body).expect("a text").text();
    assert_eq!(body, "one\n\ntwo!\n");
    // a Markdown file has none
    let file = crate::markdown::export(&deck, &crate::markdown::ExportOptions::default()).markdown;
    assert!(!file.contains("- \n"), "{file}");
}

#[test]
fn two_columns_joined_leave_no_empty_place_behind() {
    let mut deck = Deck::new("d", "Columns", Theme::office(), SlideSize::Wide);
    deck.apply_layout(0, LayoutKind::TwoContent);
    say(&mut deck, 0, PlaceholderRole::Title, "Both");
    say(&mut deck, 0, PlaceholderRole::Body, "a");
    say(&mut deck, 0, PlaceholderRole::Body2, "b");
    let mut edited = project(&deck);
    edited.retain(|b| *b != FlowBlock::Column);
    sync(&mut deck, &edited);
    assert_eq!(texts(&deck, 0), ["title: Both", "body (bullet 0): a", "body (bullet 0): b"]);
    assert!(deck.slides[0].placeholder(PlaceholderRole::Body2).is_none());
}

#[test]
fn a_join_that_takes_some_of_the_second_slide_keeps_its_notes() {
    let mut deck = deck();
    deck.slides[2].notes = String::from("about beta");
    let mut edited = project(&deck);
    let rule = rules_of(&edited)[1];
    // the rule and the title of the last slide are deleted with a selection
    edited.drain(rule..=rule + 1);
    sync(&mut deck, &edited);
    assert_eq!(deck.slides.len(), 2);
    assert_eq!(deck.slides[1].notes, "about beta");
}

#[test]
fn a_slide_is_shown_at_its_title_or_its_first_text() {
    let shown = blocks(&["<section: A>", "# One", "x", "---", "<hidden: true>", "[7]", "text", "---", "[8]"]);
    assert_eq!(head_of_slide(&shown, 0), 1);
    assert_eq!(head_of_slide(&shown, 1), 6);
    assert_eq!(head_of_slide(&shown, 2), 8, "a slide of a bubble alone");
    assert_eq!(head_of_slide(&shown, 9), 0, "no such slide");
    assert_eq!(head_of_slide(&[], 0), 0);
}

#[test]
fn two_slides_joined_keep_the_id_of_the_first_and_the_notes_of_both() {
    let mut deck = deck();
    deck.slides[1].notes = String::from("about alpha");
    deck.slides[2].notes = String::from("about beta");
    let before = ids(&deck);
    let mut grave = Graveyard::default();
    let whole = project(&deck);
    let mut edited = whole.clone();
    let rule = rules_of(&edited)[1];
    edited.remove(rule);
    sync_with(&mut deck, &edited, &mut grave);
    assert_eq!(ids(&deck), before[..2]);
    assert_eq!(deck.slides[1].notes, "about alpha\n\nabout beta");
    // the rule typed again gives each its own back
    sync_with(&mut deck, &whole, &mut grave);
    assert_eq!(deck.slides[1].notes, "about alpha");
    assert_eq!(deck.slides[2].notes, "about beta");
    assert_eq!(ids(&deck), before);
    // a slide that is deleted with its text takes its notes along
    let mut edited = project(&deck);
    let rule = rules_of(&edited)[1];
    edited.truncate(rule);
    sync_with(&mut deck, &edited, &mut grave);
    assert_eq!(deck.slides[1].notes, "about alpha");
}

#[test]
fn two_columns_are_a_column_block_and_headings_are_level_two() {
    let mut deck = Deck::new("d", "Columns", Theme::office(), SlideSize::Wide);
    deck.apply_layout(0, LayoutKind::Comparison);
    say(&mut deck, 0, PlaceholderRole::Title, "Compare");
    say(&mut deck, 0, PlaceholderRole::Heading, "Left");
    say(&mut deck, 0, PlaceholderRole::Body, "a");
    say(&mut deck, 0, PlaceholderRole::Heading2, "Right");
    say(&mut deck, 0, PlaceholderRole::Body2, "b");
    let shown = lines(&project(&deck));
    assert_eq!(shown, ["# Compare", "## Left", "- a", "||", "## Right", "- b"]);
}

#[test]
fn the_text_forms_of_a_rule_and_a_directive_are_read_back() {
    for rule in ["---", "***", "___", "  ----  ", "******"] {
        assert!(is_rule_text(rule), "{rule}");
    }
    for text in ["--", "-*-", "- - -", "", "--- a", "a---", "==="] {
        assert!(!is_rule_text(text), "{text:?}");
    }
    assert_eq!(directive_text("layout", "two-content"), "<!-- layout: two-content -->");
    assert_eq!(parse_directive_text("<!-- layout: two-content -->"), Some((String::from("layout"), String::from("two-content"))));
    assert_eq!(parse_directive_text("  <!--hidden: true-->  "), Some((String::from("hidden"), String::from("true"))));
    assert_eq!(parse_directive_text("<!-- just a comment -->"), None);
    assert_eq!(parse_directive_text("layout: x"), None);
    assert_eq!(parse_directive_text("<!-- layout: x"), None);
}

// ==== blocks back into the deck ====

#[test]
fn blocks_that_did_not_change_leave_the_deck_alone() {
    let mut deck = deck();
    let before = deck.clone();
    let report = sync(&mut deck, &project(&before));
    assert_eq!(deck, before);
    assert_eq!(report, SyncReport { slides: 3, ..SyncReport::default() });
}

#[test]
fn an_edited_slide_is_written_back_and_the_others_and_the_overrides_stay() {
    let mut deck = deck();
    // a size the template did not give, on the body of "Alpha"
    let body = deck.slides[1].elements.iter_mut().find(|e| e.placeholder == Some(PlaceholderRole::Body)).expect("body");
    body.body_mut().expect("text").size = 44.0;
    let before = deck.clone();
    let mut edited = project(&deck);
    let at = lines(&edited).iter().position(|l| l == "- one").expect("a line");
    edited[at] = FlowBlock::Text(Paragraph { bullet: true, ..Paragraph::plain("one, edited") });
    edited.insert(at + 1, FlowBlock::Text(Paragraph::plain("a plain line")));
    let report = sync(&mut deck, &edited);
    assert_eq!(report.changed, 1);
    assert_eq!(ids(&deck), ids(&before));
    assert_eq!(deck.slides[0], before.slides[0]);
    assert_eq!(deck.slides[2], before.slides[2]);
    let text = texts(&deck, 1);
    assert!(text.iter().any(|l| l.contains("one, edited")) && text.iter().any(|l| l.contains("a plain line")), "{text:?}");
    let body = deck.slides[1].elements.iter().find(|e| e.placeholder == Some(PlaceholderRole::Body)).expect("body");
    assert_eq!(body.body().expect("text").size, 44.0, "the size of the text stays");
    // the picture is still there, still the same element, still in the text
    assert_eq!(object_id(&deck, 1, ObjectKind::Image), object_id(&before, 1, ObjectKind::Image));
    assert_eq!(lines(&project(&deck)), lines(&edited));
}

#[test]
fn a_paragraph_that_changes_its_alignment_keeps_it() {
    let mut deck = deck();
    let mut edited = project(&deck);
    let at = lines(&edited).iter().position(|l| l == "Welcome").expect("a line");
    edited[at] = FlowBlock::Text(Paragraph { align: Align::Right, ..Paragraph::plain("Welcome") });
    sync(&mut deck, &edited);
    let subtitle = deck.slides[0].elements.iter().find(|e| e.placeholder == Some(PlaceholderRole::Subtitle)).expect("subtitle");
    assert_eq!(subtitle.body().expect("text").paragraphs[0].align, Align::Right);
}

#[test]
fn a_rule_typed_in_a_slide_splits_it_and_the_first_half_keeps_the_id() {
    let mut deck = deck();
    let before = ids(&deck);
    let image = object_id(&deck, 1, ObjectKind::Image);
    let mut edited = project(&deck);
    let at = lines(&edited).iter().position(|l| l == "- two").expect("a line");
    edited.insert(at, FlowBlock::Rule);
    let report = sync(&mut deck, &edited);
    assert_eq!(report.added, 1);
    assert_eq!(report.slides, 4);
    assert_eq!(deck.slides[1].id, before[1], "the first half has the old id");
    assert_eq!(deck.slides[0].id, before[0]);
    assert_eq!(deck.slides[3].id, before[2]);
    assert_ne!(deck.slides[2].id, before[1]);
    assert_eq!(texts(&deck, 1), ["title: Alpha", "body (bullet 0): one", "object image after Body 1"]);
    assert_eq!(texts(&deck, 2), ["body (bullet 0): two"]);
    assert_eq!(object_id(&deck, 1, ObjectKind::Image), image, "the picture stays in the first half");
}

#[test]
fn a_rule_that_is_deleted_joins_two_slides_into_the_first() {
    let mut deck = deck();
    let before = ids(&deck);
    let mut edited = project(&deck);
    let at = edited.iter().position(|b| *b == FlowBlock::Rule).expect("a rule");
    edited.remove(at);
    let report = sync(&mut deck, &edited);
    assert_eq!(report.removed, 1);
    assert_eq!(deck.slides.len(), 2);
    assert_eq!(deck.slides[0].id, before[0], "the joined slide has the id of the first");
    assert_eq!(deck.slides[1].id, before[2]);
    // "Alpha" is now a second heading of the first slide: plain text
    assert_eq!(report.plain, 1);
    let text = texts(&deck, 0);
    assert!(text.iter().any(|l| l.contains("Welcome")) && text.iter().any(|l| l.contains("Alpha")), "{text:?}");
}

#[test]
fn a_bubble_cut_and_pasted_to_another_slide_moves_the_element_by_its_id() {
    let mut deck = deck();
    let image = object_id(&deck, 1, ObjectKind::Image);
    let mut edited = project(&deck);
    let from = lines(&edited).iter().position(|l| *l == format!("[{image}]")).expect("the bubble");
    let bubble = edited.remove(from);
    let to = lines(&edited).iter().position(|l| l == "- three").expect("a line");
    edited.insert(to, bubble);
    let report = sync(&mut deck, &edited);
    assert_eq!(report.ignored, 0);
    assert_eq!(report.changed, 2);
    assert!(deck.slides[1].element(image).is_none());
    let moved = deck.slides[2].element(image).expect("moved");
    assert_eq!(moved.anchor, Some(Anchor { role: PlaceholderRole::Body, after_paragraph: 0 }));
    assert_eq!(texts(&deck, 2)[1], "object image after Body 0");
    assert_eq!(element_ids(&deck).len(), element_ids(&deck).iter().collect::<BTreeSet<_>>().len(), "ids stay unique");
}

#[test]
fn a_bubble_that_appears_twice_makes_a_copy_and_one_that_is_gone_deletes_the_element() {
    let mut deck = deck();
    let image = object_id(&deck, 1, ObjectKind::Image);
    let table = object_id(&deck, 2, ObjectKind::Table);
    let mut edited = project(&deck);
    // the picture a second time on the same slide, the table not at all
    let at = lines(&edited).iter().position(|l| *l == format!("[{image}]")).expect("the bubble");
    edited.insert(at, edited[at].clone());
    let gone = lines(&edited).iter().position(|l| *l == format!("[{table}]")).expect("the table");
    edited.remove(gone);
    let report = sync(&mut deck, &edited);
    assert_eq!(report.ignored, 0);
    let images: Vec<&Element> = deck.slides[1].elements.iter().filter(|e| e.object_kind() == Some(ObjectKind::Image)).collect();
    assert_eq!(images.len(), 2);
    assert_ne!(images[0].id, images[1].id);
    assert!(images.iter().any(|e| e.id == image));
    assert!(deck.slides[2].element(table).is_none());
    assert!(deck.slides[2].elements.iter().all(|e| e.object_kind() != Some(ObjectKind::Table)));
    // a copy of a bubble whose slide did not change: the original stays
    let mut deck = self::deck();
    let image = object_id(&deck, 1, ObjectKind::Image);
    let mut edited = project(&deck);
    let to = lines(&edited).iter().position(|l| l == "- three").expect("a line");
    edited.insert(to, FlowBlock::Object { element: image, kind: None, free: false, detail: String::new() });
    sync(&mut deck, &edited);
    assert!(deck.slides[1].element(image).is_some());
    assert_eq!(deck.slides[2].elements.iter().filter(|e| e.object_kind() == Some(ObjectKind::Image)).count(), 1);
    assert_ne!(object_id(&deck, 2, ObjectKind::Image), image);
}

#[test]
fn a_bubble_of_an_element_that_is_nowhere_is_ignored_and_counted() {
    let mut deck = deck();
    let mut edited = project(&deck);
    edited.push(blocks(&["[99999]"]).remove(0));
    let before = deck.clone();
    let report = sync(&mut deck, &edited);
    assert_eq!(report.ignored, 1);
    assert_eq!(deck.slides[2].elements.len(), before.slides[2].elements.len());
}

#[test]
fn a_free_element_moves_with_its_block_and_goes_when_the_block_goes() {
    let mut deck = deck();
    let shape = deck.slides[2].elements.last().expect("the shape").id;
    let frame = deck.slides[2].elements.last().expect("the shape").frame;
    let mut edited = project(&deck);
    let at = edited.len() - 1;
    let block = edited.remove(at);
    edited.insert(lines(&edited).iter().position(|l| l == "- two").expect("a line") + 1, block);
    sync(&mut deck, &edited);
    let moved = deck.slides[1].element(shape).expect("moved to the second slide");
    assert_eq!(moved.frame, frame, "a free element is where its frame says");
    assert_eq!(moved.anchor, None);
    assert!(deck.slides[2].element(shape).is_none());
    // and gone
    let mut edited = project(&deck);
    let at = lines(&edited).iter().position(|l| *l == format!("[{shape} free]")).expect("the block");
    edited.remove(at);
    sync(&mut deck, &edited);
    assert!(deck.slides.iter().all(|s| s.element(shape).is_none()));
}

#[test]
fn directive_lines_set_and_reset_what_they_name() {
    let mut deck = deck();
    let mut edited = project(&deck);
    let at = lines(&edited).iter().position(|l| l == "# Alpha").expect("a line");
    for line in blocks(&["<hidden: true>", "<section: Intro part>", "<transition: fade 400>", "<background: #112233>"]).into_iter().rev() {
        edited.insert(at, line);
    }
    let report = sync(&mut deck, &edited);
    assert_eq!(report.ignored, 0);
    let slide = &deck.slides[1];
    assert!(slide.hidden);
    assert_eq!(slide.section.as_deref(), Some("Intro part"));
    assert_eq!(slide.transition, Transition { kind: TransitionKind::Fade, duration_ms: 400 });
    assert!(matches!(slide.background, Some(crate::model::Background::Solid { .. })));
    // the lines come back from the deck as they were
    assert_eq!(&lines(&project_slide(&deck, 1))[..4], ["<section: Intro part>", "<hidden: true>", "<transition: fade 400>", "<background: #112233>"]);
    // taking the lines away takes the settings away
    let mut cleared = project(&deck);
    cleared.retain(|b| !matches!(b, FlowBlock::Directive { .. }));
    sync(&mut deck, &cleared);
    let slide = &deck.slides[1];
    assert!(!slide.hidden && slide.section.is_none() && slide.background.is_none());
    assert_eq!(slide.transition, Transition::default());
}

#[test]
fn a_directive_that_is_not_understood_is_counted_and_changes_nothing() {
    let mut deck = deck();
    let mut edited = project(&deck);
    let at = lines(&edited).iter().position(|l| l == "# Alpha").expect("a line");
    for line in blocks(&["<layout: no-such-layout>", "<flavour: salty>", "<background: not a colour>", "<section: >"]).into_iter().rev() {
        edited.insert(at, line);
    }
    let report = sync(&mut deck, &edited);
    assert_eq!(report.ignored, 4);
    assert_eq!(deck.slides[1].layout, LayoutKind::TitleAndContent);
    assert!(deck.slides[1].section.is_none() && deck.slides[1].background.is_none());
}

#[test]
fn the_layout_follows_the_content_unless_a_line_names_it() {
    let mut deck = deck();
    let mut edited = project(&deck);
    // a second column on "Alpha"
    let at = lines(&edited).iter().position(|l| l == "- two").expect("a line");
    edited.splice(at + 1..at + 1, blocks(&["||", "- right"]));
    sync(&mut deck, &edited);
    assert_eq!(deck.slides[1].layout, LayoutKind::TwoContent);
    assert!(texts(&deck, 1).iter().any(|l| l.starts_with("body2") && l.contains("right")), "{:?}", texts(&deck, 1));
    // headings over the columns
    let mut edited = project(&deck);
    let at = lines(&edited).iter().position(|l| l == "# Alpha").expect("a line");
    edited.insert(at + 1, blocks(&["## Left side"]).remove(0));
    let at = lines(&edited).iter().position(|l| l == "||").expect("a line");
    edited.insert(at + 1, blocks(&["## Right side"]).remove(0));
    sync(&mut deck, &edited);
    assert_eq!(deck.slides[1].layout, LayoutKind::Comparison);
    let shown = lines(&project_slide(&deck, 1));
    assert!(shown.contains(&String::from("## Left side")) && shown.contains(&String::from("## Right side")), "{shown:?}");
    // a line names it
    let mut edited = project(&deck);
    let at = lines(&edited).iter().position(|l| l == "# Alpha").expect("a line");
    edited.insert(at, blocks(&["<layout: two-content>"]).remove(0));
    sync(&mut deck, &edited);
    assert_eq!(deck.slides[1].layout, LayoutKind::TwoContent);
}

#[test]
fn the_title_is_the_first_heading_and_a_second_one_is_plain_text() {
    let mut deck = deck();
    sync_lines(&mut deck, &["Some text first", "# The title", "- a bullet", "# A second title", "## Not a column heading"]);
    assert_eq!(deck.slides.len(), 1);
    let shown = lines(&project(&deck));
    assert!(shown.contains(&String::from("# The title")), "{shown:?}");
    assert!(!shown.contains(&String::from("# A second title")), "{shown:?}");
    let all = texts(&deck, 0).join("\n");
    assert!(all.contains("Some text first") && all.contains("A second title") && all.contains("Not a column heading"), "{all}");
}

#[test]
fn two_title_paragraphs_in_a_row_are_one_title_of_two_paragraphs() {
    let mut deck = deck();
    sync_lines(&mut deck, &["# First line", "# Second line", "- body"]);
    let title = deck.slides[0].elements.iter().find(|e| e.placeholder == Some(PlaceholderRole::Title)).expect("title");
    assert_eq!(title.body().expect("text").paragraphs.len(), 2);
    assert_eq!(lines(&project(&deck)), ["# First line", "# Second line", "- body"]);
}

#[test]
fn a_rule_at_the_end_makes_an_empty_slide_with_the_layout_of_a_new_slide() {
    let mut deck = deck();
    let mut edited = project(&deck);
    edited.push(FlowBlock::Rule);
    let report = sync(&mut deck, &edited);
    assert_eq!((report.added, report.slides), (1, 4));
    assert_eq!(deck.slides[3].layout, LayoutKind::TitleAndContent);
    assert!(parts(&deck.slides[3]).is_empty());
    // and an empty document is one empty slide
    let report = sync(&mut deck, &[]);
    assert_eq!(report.slides, 1);
    assert_eq!(deck.slides.len(), 1);
}

#[test]
fn slides_moved_in_the_text_keep_their_bubbles_and_their_text() {
    let mut deck = deck();
    let image = object_id(&deck, 1, ObjectKind::Image);
    let table = object_id(&deck, 2, ObjectKind::Table);
    let edited = project(&deck);
    // the text of the second and third slide swap
    let rules: Vec<usize> = edited.iter().enumerate().filter(|(_, b)| **b == FlowBlock::Rule).map(|(i, _)| i).collect();
    let mut swapped: Vec<FlowBlock> = edited[..rules[0] + 1].to_vec();
    swapped.extend_from_slice(&edited[rules[1] + 1..]);
    swapped.push(FlowBlock::Rule);
    swapped.extend_from_slice(&edited[rules[0] + 1..rules[1]]);
    let report = sync(&mut deck, &swapped);
    assert_eq!(report.slides, 3);
    assert_eq!(report.ignored, 0);
    assert_eq!(lines(&project(&deck)), lines(&swapped));
    assert!(deck.slides[1].element(table).is_some());
    assert!(deck.slides[2].element(image).is_some());
    assert_eq!(element_ids(&deck).len(), element_ids(&deck).iter().collect::<BTreeSet<_>>().len());
}

/// The positions of the rules of `blocks`.
fn rules_of(blocks: &[FlowBlock]) -> Vec<usize> {
    blocks.iter().enumerate().filter(|(_, b)| **b == FlowBlock::Rule).map(|(i, _)| i).collect()
}

#[test]
fn a_slide_cut_and_pasted_elsewhere_keeps_its_id_its_notes_and_its_bubbles() {
    let mut deck = deck();
    deck.slides[1].notes = String::from("say it slowly");
    deck.slides[2].notes = String::from("a second note");
    let before = ids(&deck);
    let image = object_id(&deck, 1, ObjectKind::Image);
    let table = object_id(&deck, 2, ObjectKind::Table);
    let shown = project(&deck);
    let rules = rules_of(&shown);
    // the text of the second slide goes to the end
    let mut moved: Vec<FlowBlock> = shown[..rules[0] + 1].to_vec();
    moved.extend_from_slice(&shown[rules[1] + 1..]);
    moved.push(FlowBlock::Rule);
    moved.extend_from_slice(&shown[rules[0] + 1..rules[1]]);
    let mut grave = Graveyard::default();
    let report = sync_with(&mut deck, &moved, &mut grave);
    assert_eq!((report.added, report.removed, report.changed, report.ignored), (0, 0, 0, 0), "{report:?}");
    assert_eq!(ids(&deck), [before[0], before[2], before[1]]);
    assert_eq!(deck.slides[1].notes, "a second note");
    assert_eq!(deck.slides[2].notes, "say it slowly");
    assert!(deck.slides[2].element(image).is_some());
    assert!(deck.slides[1].element(table).is_some());
    assert!(grave.is_empty(), "{:?}", grave.len());
    check_deck(&deck);
    assert_eq!(lines(&project(&deck)), lines(&moved));
}

#[test]
fn an_undo_of_the_editor_brings_a_deleted_slide_back_with_its_notes_and_its_settings() {
    let mut deck = deck();
    deck.slides[2].notes = String::from("a note for the last slide");
    deck.slides[2].hidden = true;
    let original = project(&deck);
    let before = deck.clone();
    let rules = rules_of(&original);
    let mut grave = Graveyard::default();
    // the whole text of the last slide, and the rule before it, is deleted
    let report = sync_with(&mut deck, &original[..rules[1]], &mut grave);
    assert_eq!((report.removed, report.slides), (1, 2));
    assert_eq!(grave.len().0, 1);
    // the editor's undo hands the old text back
    let report = sync_with(&mut deck, &original, &mut grave);
    assert_eq!((report.added, report.removed, report.slides), (1, 0, 3));
    assert_eq!(deck.slides, before.slides);
    assert!(grave.is_empty(), "{:?}", grave.len());
    // the same without a graveyard makes a new slide of the text, as sync does
    let mut plain = before.clone();
    sync(&mut plain, &original[..rules[1]]);
    sync(&mut plain, &original);
    assert_eq!(plain.slides.len(), 3);
    assert_ne!(plain.slides[2].id, before.slides[2].id);
    assert_eq!(plain.slides[2].notes, "");
}

#[test]
fn an_undo_of_the_editor_brings_a_deleted_bubble_back_with_its_id() {
    let mut deck = deck();
    let image = object_id(&deck, 1, ObjectKind::Image);
    let kept = deck.slides[1].element(image).expect("the picture").clone();
    let original = project(&deck);
    let mut edited = original.clone();
    let at = lines(&edited).iter().position(|l| *l == format!("[{image}]")).expect("the bubble");
    edited.remove(at);
    let mut grave = Graveyard::default();
    sync_with(&mut deck, &edited, &mut grave);
    assert!(deck.slides[1].element(image).is_none());
    assert_eq!(grave.len(), (0, 1));
    // the bubble comes again on another slide, as a paste after an undo and a cut does
    let mut elsewhere = original.clone();
    let to = lines(&elsewhere).iter().position(|l| l == "- three").expect("a line");
    let bubble = elsewhere.remove(at);
    elsewhere.insert(to - 1, bubble);
    let report = sync_with(&mut deck, &elsewhere, &mut grave);
    assert_eq!(report.ignored, 0);
    let back = deck.slides[2].element(image).expect("the same id");
    assert_eq!(back.object_kind(), kept.object_kind());
    assert_eq!(back.kind, kept.kind);
    assert!(grave.is_empty(), "{:?}", grave.len());
    check_deck(&deck);
    // an id that nothing ever held is still ignored
    let mut ghost = project(&deck);
    ghost.push(blocks(&["[99999]"]).remove(0));
    assert_eq!(sync_with(&mut deck, &ghost, &mut grave).ignored, 1);
}

#[test]
fn the_graveyard_keeps_the_newest_slides_and_bubbles_and_no_more() {
    let mut deck = Deck::new("big", "Big", Theme::office(), SlideSize::Wide);
    for at in 1..GRAVE_SLIDES * 2 {
        deck.add_slide(at, LayoutKind::TitleAndContent);
        say(&mut deck, at, PlaceholderRole::Title, &format!("Slide {at}"));
    }
    let last_id = deck.slides.last().expect("a slide").id;
    let shown = project(&deck);
    let first = &shown[..rules_of(&shown)[0]];
    let mut grave = Graveyard::default();
    let report = sync_with(&mut deck, first, &mut grave);
    assert_eq!(report.removed, GRAVE_SLIDES * 2 - 1);
    assert_eq!(grave.len().0, GRAVE_SLIDES);
    // the newest are the ones kept: the text of the last slide is a slide that comes back
    let last = &shown[rules_of(&shown).last().expect("a rule") + 1..];
    let mut again = first.to_vec();
    again.push(FlowBlock::Rule);
    again.extend_from_slice(last);
    let report = sync_with(&mut deck, &again, &mut grave);
    assert_eq!((report.added, deck.slides.len()), (1, 2));
    assert_eq!(grave.len().0, GRAVE_SLIDES - 1);
    assert_eq!(deck.slides[1].id, last_id);
}

/// The blocks as the editor gives a bubble back: its id and where it stands, no kind and no detail.
fn without_details(blocks: &[FlowBlock]) -> Vec<FlowBlock> {
    blocks
        .iter()
        .map(|b| match b {
            FlowBlock::Object { element, free, .. } => FlowBlock::Object { element: *element, kind: None, free: *free, detail: String::new() },
            other => other.clone(),
        })
        .collect()
}

#[test]
fn bubbles_read_back_from_the_editor_do_not_make_a_changed_slide_and_a_slide_comes_back_by_them() {
    let mut deck = deck();
    deck.slides[2].notes = String::from("keep me");
    let original = project(&deck);
    let before = deck.clone();
    // the blocks of the whole deck as the editor hands them back: the deck is not touched
    let report = sync(&mut deck, &without_details(&original));
    assert_eq!((report.changed, report.added, report.removed), (0, 0, 0), "{report:?}");
    assert_eq!(deck, before);
    // a slide with bubbles is deleted and comes back, both times as the editor gives the blocks
    let rules = rules_of(&original);
    let mut grave = Graveyard::default();
    sync_with(&mut deck, &without_details(&original[..rules[1]]), &mut grave);
    assert_eq!(deck.slides.len(), 2);
    let report = sync_with(&mut deck, &without_details(&original), &mut grave);
    assert_eq!((report.added, report.changed), (1, 0));
    assert_eq!(deck.slides, before.slides);
    assert!(grave.is_empty(), "{:?}", grave.len());
    // the comparison itself
    assert!(same_blocks(&original, &without_details(&original)));
    assert!(!same_blocks(&original, &original[1..]));
    let other = blocks(&["[9]"]);
    assert!(!same_blocks(&other, &blocks(&["[8]"])));
    assert!(!same_blocks(&other, &blocks(&["[9 free]"])));
}

#[test]
fn the_notes_of_a_slide_are_not_in_the_flow_and_stay() {
    let mut deck = deck();
    deck.slides[1].notes = String::from("say it slowly");
    let mut edited = project(&deck);
    let at = lines(&edited).iter().position(|l| l == "- one").expect("a line");
    edited[at] = FlowBlock::Text(Paragraph { bullet: true, ..Paragraph::plain("changed") });
    sync(&mut deck, &edited);
    assert_eq!(deck.slides[1].notes, "say it slowly");
}

#[test]
fn a_third_column_and_more_slides_than_the_cap_are_cut_and_counted() {
    let mut deck = deck();
    let report = sync_lines(&mut deck, &["# T", "a", "||", "b", "||", "c"]);
    assert_eq!(report.ignored, 1);
    assert_eq!(deck.slides.len(), 1);
    let mut many: Vec<FlowBlock> = Vec::new();
    for n in 0..MAX_SLIDES + 5 {
        if n > 0 {
            many.push(FlowBlock::Rule);
        }
        many.push(FlowBlock::Heading { level: 1, paragraph: Paragraph::plain(&format!("Slide {n}")) });
    }
    let report = sync(&mut deck, &many);
    assert_eq!(deck.slides.len(), MAX_SLIDES);
    assert_eq!(report.cut, 5);
    assert_eq!(report.slides, MAX_SLIDES);
}

#[test]
fn a_big_deck_with_one_edit_in_the_middle_is_lined_up_without_touching_the_rest() {
    let mut deck = Deck::new("d", "Big", Theme::office(), SlideSize::Wide);
    for n in 1..MAX_SLIDES {
        deck.add_slide(n, LayoutKind::TitleAndContent);
    }
    for n in 0..MAX_SLIDES {
        say(&mut deck, n, PlaceholderRole::Title, &format!("Slide {n}"));
    }
    let before = deck.clone();
    let mut edited = project(&deck);
    let at = lines(&edited).iter().position(|l| l == "# Slide 500").expect("a line");
    edited.splice(at..=at, blocks(&["# Slide 500 edited", "---", "# Slide 500 and a half"]));
    let report = sync(&mut deck, &edited);
    assert_eq!(report.slides, MAX_SLIDES, "the slide that is one more than the cap is cut");
    assert_eq!((report.cut, report.added, report.removed, report.changed), (1, 1, 1, 2));
    assert_eq!(ids(&deck)[..501], ids(&before)[..501]);
    assert_eq!(deck.slides[..500], before.slides[..500]);
    assert_eq!(deck.slides[502..], before.slides[501..MAX_SLIDES - 1]);
}

// ==== random edits ====

/// A small random generator (the same recipe as the Markdown round-trip tests).
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn check_deck(deck: &Deck) {
    assert!(!deck.slides.is_empty() && deck.slides.len() <= MAX_SLIDES);
    let all = element_ids(deck);
    assert_eq!(all.len(), all.iter().collect::<BTreeSet<_>>().len(), "ids are unique");
    let mut slide_ids: Vec<u64> = deck.slides.iter().map(|s| s.id).collect();
    slide_ids.sort_unstable();
    slide_ids.dedup();
    assert_eq!(slide_ids.len(), deck.slides.len(), "slide ids are unique");
    for slide in &deck.slides {
        for e in &slide.elements {
            if let Some(anchor) = e.anchor {
                let paragraphs = slide
                    .elements
                    .iter()
                    .find(|p| p.placeholder == Some(anchor.role))
                    .and_then(Element::body)
                    .map_or(0, |b| b.paragraphs.len());
                assert!(anchor.after_paragraph <= paragraphs, "an anchor stays inside the text of its role");
            }
        }
        // every placeholder text holds at least one paragraph
        assert!(slide.elements.iter().filter(|e| e.placeholder.is_some()).all(|e| e.body().is_none_or(|b| !b.paragraphs.is_empty())));
    }
}

#[test]
fn random_edits_of_the_blocks_leave_a_sound_deck_that_reads_back_as_the_blocks() {
    let pieces = [
        "# A title", "# Another", "## A heading", "plain words", "- a bullet", "||", "---", "<layout: two-content>", "<hidden: true>",
        "<transition: push 300>", "<section: Part>", "<background: #445566 #aabbcc>", "<nonsense: 1>", "[1]", "[2]", "[3]", "[4 free]", "[77]", "[1 free]",
    ];
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    for round in 0..1500 {
        let mut deck = deck();
        let object = object_id(&deck, 1, ObjectKind::Image);
        let mut edited = project(&deck);
        for _ in 0..1 + dice.below(8) {
            match dice.below(5) {
                0 if !edited.is_empty() => {
                    let at = dice.below(edited.len());
                    edited.remove(at);
                }
                1 if !edited.is_empty() => {
                    let at = dice.below(edited.len());
                    let copy = edited[at].clone();
                    edited.insert(dice.below(edited.len() + 1), copy);
                }
                2 if edited.len() > 1 => {
                    let (a, b) = (dice.below(edited.len()), dice.below(edited.len()));
                    edited.swap(a, b);
                }
                _ => {
                    let piece = pieces[dice.below(pieces.len())];
                    let mut piece = blocks(&[piece]);
                    if let Some(FlowBlock::Object { element, .. }) = piece.first_mut() {
                        if *element == 1 {
                            *element = object;
                        }
                    }
                    edited.insert(dice.below(edited.len() + 1), piece.remove(0));
                }
            }
        }
        let report = sync(&mut deck, &edited);
        check_deck(&deck);
        assert_eq!(report.slides, deck.slides.len(), "round {round}");
        // what the deck shows now is a fixed point: reading it back changes nothing
        let shown = project(&deck);
        let again = deck.clone();
        let second = sync(&mut deck, &shown);
        assert_eq!(second.changed + second.added + second.removed, 0, "round {round}: {:?}", lines(&shown));
        assert_eq!(deck, again);
    }
}

#[test]
fn random_edits_in_a_row_with_a_graveyard_keep_every_id_once_and_the_deck_a_fixed_point() {
    let pieces = [
        "# A title", "# Another", "plain words", "- a bullet", "||", "---", "---", "<layout: two-content>", "<hidden: true>", "[1]", "[2]",
        "[3]", "[4 free]", "[1 free]", "[2 free]",
    ];
    let mut dice = Dice(0xD1B5_4A32_D192_ED03);
    let mut deck = deck();
    let mut grave = Graveyard::default();
    for round in 0..600 {
        let mut edited = project(&deck);
        for _ in 0..1 + dice.below(6) {
            match dice.below(5) {
                0 if !edited.is_empty() => {
                    let at = dice.below(edited.len());
                    let to = (at + 1 + dice.below(30)).min(edited.len());
                    edited.drain(at..to);
                }
                1 if !edited.is_empty() => {
                    let at = dice.below(edited.len());
                    let copy = edited[at].clone();
                    edited.insert(dice.below(edited.len() + 1), copy);
                }
                2 if edited.len() > 1 => {
                    let (a, b) = (dice.below(edited.len()), dice.below(edited.len()));
                    edited.swap(a, b);
                }
                _ => {
                    let mut piece = blocks(&[pieces[dice.below(pieces.len())]]);
                    // a bubble of an element the deck holds or held
                    if let Some(FlowBlock::Object { element, .. }) = piece.first_mut() {
                        let known: Vec<u64> = element_ids(&deck).into_iter().chain(grave.elements.iter().map(|e| e.id)).collect();
                        if !known.is_empty() {
                            *element = known[dice.below(known.len())];
                        }
                    }
                    edited.insert(dice.below(edited.len() + 1), piece.remove(0));
                }
            }
        }
        let report = sync_with(&mut deck, &edited, &mut grave);
        check_deck(&deck);
        assert_eq!(report.slides, deck.slides.len(), "round {round}");
        // what is buried is not in the deck
        let live_slides: BTreeSet<u64> = deck.slides.iter().map(|s| s.id).collect();
        let live: BTreeSet<u64> = element_ids(&deck).into_iter().collect();
        assert!(grave.slides.iter().all(|g| !live_slides.contains(&g.slide.id)), "round {round}: a slide is buried and alive");
        assert!(grave.elements.iter().all(|e| !live.contains(&e.id)), "round {round}: a bubble is buried and alive");
        assert!(grave.slides.len() <= GRAVE_SLIDES && grave.elements.len() <= GRAVE_ELEMENTS);
        let shown = project(&deck);
        let again = deck.clone();
        let second = sync_with(&mut deck, &shown, &mut grave);
        assert_eq!(second.changed + second.added + second.removed, 0, "round {round}: {:?}", lines(&shown));
        assert_eq!(deck, again);
    }
}

#[test]
fn a_picture_with_a_name_the_app_made_up_has_no_name() {
    use crate::model::{Frame, ImageFit};
    let named = |media: &str| {
        detail_of(&Element::new(1, Frame::new(0.0, 0.0, 1.0, 1.0), ElementKind::Image { media: media.into(), fit: ImageFit::Contain }))
    };
    assert_eq!(named("media/2766f0ac-7332-42c4-9566-70d6725b7d5b.png"), "");
    assert_eq!(named("media/harbor-at-night.png"), "harbor-at-night.png");
    assert_eq!(named("media/a-b-c-d-e.png"), "a-b-c-d-e.png");
}

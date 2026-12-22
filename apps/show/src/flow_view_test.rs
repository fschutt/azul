use azul::widgets::RichRun;

use super::*;
use crate::{
    flow::{flow_test, FlowBlock},
    flow_doc::{object_src, parse_object_src},
    model::{Paragraph, SlideSize, Theme},
};

fn words(kind: Option<ObjectKind>) -> String {
    match kind {
        Some(ObjectKind::Image) => String::from("Picture"),
        Some(_) => String::from("Object"),
        None => String::from("Shape"),
    }
}

/// The state the editor would report after the person typed `blocks`.
fn typed(blocks: &[FlowBlock]) -> RichTextEditorState {
    let mut state = RichTextEditorState::create(to_rich(blocks, &words));
    state.host_id = AzString::from(HOST_ID);
    state
}

fn rules(blocks: &[FlowBlock]) -> Vec<usize> {
    blocks.iter().enumerate().filter(|(_, b)| **b == FlowBlock::Rule).map(|(i, _)| i).collect()
}

#[test]
fn a_session_shows_the_deck_as_one_document_with_its_own_host() {
    let deck = flow_test::deck();
    let session = FlowSession::open(&deck, &words);
    assert_eq!(session.state().doc.blocks.as_ref().len(), project(&deck).len());
    assert_eq!(session.state().host_id.as_str(), HOST_ID);
    assert!(!session.is_stale(&deck));
    assert_eq!(session.buried(), (0, 0));
}

#[test]
fn what_is_typed_reaches_the_deck_and_the_document_stays_as_typed() {
    let mut deck = flow_test::deck();
    let mut session = FlowSession::open(&deck, &words);
    let mut blocks = from_rich(&session.state().doc);
    // a new title for the second slide, and an empty paragraph the person has just made
    let at = rules(&blocks)[0] + 1;
    let title = blocks[at..]
        .iter()
        .position(|b| matches!(b, FlowBlock::Heading { level: 1, .. }))
        .expect("a title")
        + at;
    blocks[title] = FlowBlock::Heading { level: 1, paragraph: Paragraph::plain("New title") };
    blocks.insert(title + 1, FlowBlock::Text(Paragraph::plain("")));
    let state = typed(&blocks);
    let kept = state.doc.clone();
    let done = session.edited(&mut deck, state, &words);
    assert!(!done.reloaded);
    assert_eq!(done.report.changed, 1);
    assert_eq!(deck.slides[1].title(), "New title");
    // the document is the one that was typed: the empty paragraph is still in it, and the deck needs no reload
    assert!(session.state().doc == kept, "the document stays as it was typed");
    assert!(!session.is_stale(&deck));
}

#[test]
fn a_rule_typed_makes_a_slide_and_no_reload() {
    let mut deck = flow_test::deck();
    let mut session = FlowSession::open(&deck, &words);
    let mut blocks = from_rich(&session.state().doc);
    let first_bullet = blocks.iter().position(|b| matches!(b, FlowBlock::Text(p) if p.bullet)).expect("a bullet");
    blocks.insert(first_bullet, FlowBlock::Rule);
    let done = session.edited(&mut deck, typed(&blocks), &words);
    assert_eq!((done.report.added, done.reloaded), (1, false));
    assert_eq!(deck.slides.len(), 4);
    assert!(!session.is_stale(&deck));
}

#[test]
fn a_deck_changed_outside_the_editor_is_stale_and_the_document_is_made_again() {
    let mut deck = flow_test::deck();
    let mut session = FlowSession::open(&deck, &words);
    let before = session.state().doc.blocks.as_ref().len();
    deck.add_slide(1, crate::model::LayoutKind::TitleAndContent);
    assert!(session.is_stale(&deck));
    session.reload(&deck, &words);
    assert!(!session.is_stale(&deck));
    assert!(session.state().doc.blocks.as_ref().len() > before);
    assert_eq!(session.state().host_id.as_str(), HOST_ID);
}

#[test]
fn a_bubble_pasted_twice_is_a_copy_and_the_document_names_the_ids_of_the_deck() {
    let mut deck = flow_test::deck();
    let image = flow_test::object_id(&deck, 1, ObjectKind::Image);
    let mut session = FlowSession::open(&deck, &words);
    let mut blocks = from_rich(&session.state().doc);
    let at = blocks
        .iter()
        .position(|b| matches!(b, FlowBlock::Object { element, .. } if *element == image))
        .expect("the bubble");
    blocks.insert(at, blocks[at].clone());
    let done = session.edited(&mut deck, typed(&blocks), &words);
    assert!(done.reloaded);
    assert!(!session.is_stale(&deck));
    let live: Vec<u64> = deck.slides.iter().flat_map(|s| s.elements.iter().map(|e| e.id)).collect();
    let named: Vec<u64> = session
        .state()
        .doc
        .blocks
        .as_ref()
        .iter()
        .filter_map(|b| match &b.kind {
            azul::widgets::RichBlockKind::Image(image) => parse_object_src(image.src.as_str()).map(|(id, _)| id),
            _ => None,
        })
        .collect();
    assert_eq!(named.iter().filter(|id| **id == image).count(), 1);
    assert!(named.iter().all(|id| live.contains(id)), "{named:?} against {live:?}");
    assert_eq!(object_src(image, false), format!("azshow:{image}"));
}

#[test]
fn the_undo_of_a_deleted_slide_brings_it_back_with_its_notes() {
    let mut deck = flow_test::deck();
    deck.slides[2].notes = String::from("keep me");
    let mut session = FlowSession::open(&deck, &words);
    let all = from_rich(&session.state().doc);
    let cut = &all[..rules(&all)[1]];
    session.edited(&mut deck, typed(cut), &words);
    assert_eq!(deck.slides.len(), 2);
    assert_eq!(session.buried().0, 1);
    let done = session.edited(&mut deck, typed(&all), &words);
    assert!(!done.reloaded);
    assert_eq!(deck.slides.len(), 3);
    assert_eq!(deck.slides[2].notes, "keep me");
    assert_eq!(session.buried().0, 0);
}

// ==== one undo history ====

/// What the editor reports after the text of block `block` became `text`, typed in one go with the last report of the same block.
fn type_in(state: &RichTextEditorState, block: usize, text: &str) -> RichTextEditorState {
    let mut next = state.clone();
    next.history.record(&state.doc, RichEditGroup::Typing(block));
    let mut blocks = next.doc.blocks.as_ref().to_vec();
    let mut run = blocks[block].runs.as_ref().first().cloned().unwrap_or_else(|| RichRun {
        text: AzString::from(""),
        link: azul::option::OptionString::None,
        formats: azul::widgets::RichFormats { bold: false, italic: false, underline: false, strike: false, code: false },
        font: azul::widgets::RichFont::create(),
    });
    run.text = AzString::from(text);
    blocks[block].runs = vec![run].into();
    next.doc = RichTextDoc::create_from_blocks(blocks);
    next.revision += 1;
    next
}

/// What the editor reports after an undo (`back`) or a redo.
fn step(state: &RichTextEditorState, back: bool) -> RichTextEditorState {
    let mut next = state.clone();
    let doc = if back { next.history.undo(&state.doc) } else { next.history.redo(&state.doc) };
    next.doc = doc.into_option().expect("a step");
    next.revision += 1;
    next
}

/// The deck of the tests in an editing session, its flow open and settled.
fn open() -> (Editor, FlowSession) {
    let ed = Editor::new(flow_test::deck());
    let mut session = FlowSession::open(&ed.deck, &words);
    session.settle(&ed, &words);
    (ed, session)
}

fn title_block(session: &FlowSession, slide: usize) -> usize {
    crate::flow::head_of_slide(&from_rich(&session.state().doc), slide)
}

#[test]
fn a_step_of_the_flow_is_taken_back_on_the_slides_and_made_again() {
    let (mut ed, mut session) = open();
    let start = ed.deck.clone();
    let at = title_block(&session, 1);
    for text in ["N", "Ne", "New"] {
        let state = type_in(session.state(), at, text);
        assert!(!session.report(&mut ed, state, &words).reloaded);
    }
    assert_eq!(ed.deck.slides[1].title(), "New");
    assert!(ed.dirty);
    let typed = ed.deck.clone();
    // the person switches to the slides and undoes there: the typing is one step
    assert!(ed.undo());
    assert_eq!(ed.deck, start);
    assert!(!ed.can_undo());
    assert!(ed.redo());
    assert_eq!(ed.deck, typed);
    // back in the flow the document shows the deck as it is
    assert!(ed.undo());
    session.settle(&ed, &words);
    assert!(!session.state().can_undo(), "the step is the deck's now");
    assert!(ed.can_redo());
    assert_eq!(from_rich(&session.state().doc)[title_block(&session, 1)], FlowBlock::Heading { level: 1, paragraph: Paragraph::plain("Alpha") });
}

#[test]
fn a_step_made_on_the_slides_is_taken_back_in_the_flow() {
    let (mut ed, mut session) = open();
    ed.go_to(1);
    ed.new_slide(crate::model::LayoutKind::TitleAndContent);
    session.settle(&ed, &words);
    assert_eq!(session.slide_of(usize::MAX), 3, "four slides in the document");
    assert!(!session.state().can_undo(), "the editor has nothing to undo: the key is the deck's");
    assert!(ed.undo());
    session.settle(&ed, &words);
    assert_eq!(session.slide_of(usize::MAX), 2);
}

#[test]
fn an_undo_of_the_editor_gives_back_the_very_deck_with_ids_and_notes() {
    let (mut ed, mut session) = open();
    ed.deck.slides[2].notes = String::from("keep me");
    session.settle(&ed, &words);
    let start = ed.deck.clone();
    // the rule between the last two slides is deleted: Enter, Backspace and a paste are steps of their own
    let mut state = session.state().clone();
    state.history.record(&session.state().doc, RichEditGroup::None);
    let mut blocks = state.doc.blocks.as_ref().to_vec();
    let rule = blocks.iter().rposition(|b| b.kind == RichBlockKind::Rule).expect("a rule");
    blocks.remove(rule);
    state.doc = RichTextDoc::create_from_blocks(blocks);
    let done = session.report(&mut ed, state, &words);
    assert_eq!((done.report.removed, done.titles), (1, true));
    assert_eq!(ed.deck.slides.len(), 2);
    assert_eq!(ed.deck.slides[1].notes, "keep me", "the joined slide has the notes");
    let back = step(session.state(), true);
    let _ = session.report(&mut ed, back, &words);
    assert!(session.take_stepped() && !session.take_stepped(), "asked once");
    assert_eq!(ed.deck, start, "the very deck: the ids, the notes, the objects");
    assert!(!ed.can_undo() && ed.can_redo(), "the undo is no new step");
    let again = step(session.state(), false);
    let _ = session.report(&mut ed, again, &words);
    assert_eq!(ed.deck.slides.len(), 2);
    assert!(ed.can_undo() && !ed.can_redo());
}

#[test]
fn a_step_in_between_ends_the_editors_own_and_nothing_is_undone_twice() {
    let (mut ed, mut session) = open();
    let at = title_block(&session, 1);
    let state = type_in(session.state(), at, "Typed");
    let _ = session.report(&mut ed, state, &words);
    let look = crate::themes::theme(2, 0, 0);
    ed.set_theme(look.clone());
    assert!(!session.is_newest(&ed));
    let doc = session.state().doc.clone();
    session.settle(&ed, &words);
    assert!(session.is_newest(&ed) && !session.state().can_undo());
    assert!(session.state().doc == doc, "the document shows no colour: it stays as it is");
    assert!(ed.undo());
    assert_ne!(ed.deck.theme, look);
    assert_eq!(ed.deck.slides[1].title(), "Typed", "the look goes back, the text stays");
    assert!(ed.undo());
    assert_eq!(ed.deck.slides[1].title(), "Alpha");
}

#[test]
fn notes_typed_between_two_edits_are_not_lost_when_the_text_is_undone() {
    let (mut ed, mut session) = open();
    let at = title_block(&session, 1);
    let state = type_in(session.state(), at, "Typed");
    let _ = session.report(&mut ed, state, &words);
    ed.go_to(1);
    ed.set_notes("say it");
    // the window was not built again: the editor still has its step
    let back = step(session.state(), true);
    let _ = session.report(&mut ed, back, &words);
    assert_eq!(ed.deck.slides[1].title(), "Alpha");
    assert_eq!(ed.deck.slides[1].notes, "say it");
}

#[test]
fn a_new_edit_after_an_undo_ends_what_could_be_made_again() {
    let (mut ed, mut session) = open();
    let at = title_block(&session, 1);
    let state = type_in(session.state(), at, "One");
    let _ = session.report(&mut ed, state, &words);
    let back = step(session.state(), true);
    let _ = session.report(&mut ed, back, &words);
    let state = type_in(session.state(), at, "Two");
    let _ = session.report(&mut ed, state, &words);
    assert!(!ed.can_redo());
    assert_eq!(ed.deck.slides[1].title(), "Two");
    assert!(ed.undo());
    assert_eq!(ed.deck.slides[1].title(), "Alpha");
    assert!(!ed.can_undo());
}

#[test]
fn a_full_history_of_the_editor_loses_no_step_of_the_deck() {
    let (mut ed, mut session) = open();
    let at = title_block(&session, 1);
    session.state.history.limit = 4;
    for n in 0..12 {
        let mut state = session.state().clone();
        state.history.break_group();
        let state = type_in(&state, at, &format!("T{n}"));
        let _ = session.report(&mut ed, state, &words);
    }
    assert_eq!(session.state().history.undo_stack.as_ref().len(), 4);
    for _ in 0..4 {
        let back = step(session.state(), true);
        let _ = session.report(&mut ed, back, &words);
    }
    assert!(!session.state().can_undo());
    assert_eq!(ed.deck.slides[1].title(), "T7");
    let mut left = 0;
    while ed.undo() {
        left += 1;
    }
    assert_eq!(left, 8, "the steps the editor forgot are the deck's");
    assert_eq!(ed.deck.slides[1].title(), "Alpha");
}

#[test]
fn a_caret_that_moves_is_no_step() {
    let (mut ed, mut session) = open();
    let mut state = session.state().clone();
    state.caret_block = 3;
    assert_eq!(session.report(&mut ed, state, &words), Edited::default());
    assert_eq!(session.state().caret_block, 3);
    assert!(!ed.dirty && !ed.can_undo());
}

// ==== the line between two slides ====

/// The document of a new deck with the paragraphs `texts` typed, the last step an Enter.
fn written(texts: &[&str]) -> RichTextEditorState {
    let blocks: Vec<FlowBlock> = texts
        .iter()
        .map(|t| match t.strip_prefix("# ") {
            Some(title) => FlowBlock::Heading { level: 1, paragraph: Paragraph::plain(title) },
            None => FlowBlock::Text(Paragraph::plain(t)),
        })
        .collect();
    let mut state = typed(&blocks);
    // what is typed has no font of its own; a line of the deck that looks like a mark has one (`flow_doc::mark_of`)
    let mut typed_blocks = state.doc.blocks.as_ref().to_vec();
    for block in &mut typed_blocks {
        let mut runs = block.runs.as_ref().to_vec();
        for run in &mut runs {
            run.font = azul::widgets::RichFont::create();
        }
        block.runs = runs.into();
    }
    state.doc = RichTextDoc::create_from_blocks(typed_blocks);
    state
}

fn shape(state: &RichTextEditorState) -> Vec<String> {
    state
        .doc
        .blocks
        .as_ref()
        .iter()
        .map(|b| match &b.kind {
            RichBlockKind::Rule => String::from("--"),
            RichBlockKind::Heading(_) => format!("# {}", text_of(b)),
            _ => text_of(b),
        })
        .collect()
}

#[test]
fn a_line_of_dashes_is_drawn_when_the_person_goes_on_and_the_next_line_is_a_title() {
    let mut state = written(&["# One", "text", "---", ""]);
    assert!(draw_rules(&mut state));
    assert_eq!(shape(&state), ["# One", "text", "--", "# "]);
    assert!(!draw_rules(&mut state), "once");
    // the slide under it has a title: the empty line goes
    let mut state = written(&["# One", "---", "", "# Two"]);
    assert!(draw_rules(&mut state));
    assert_eq!(shape(&state), ["# One", "--", "# Two"]);
    // text under it stays text
    let mut state = written(&["# One", "***", "more"]);
    assert!(draw_rules(&mut state));
    assert_eq!(shape(&state), ["# One", "--", "more"]);
    // the last line of the document
    let mut state = written(&["# One", "---"]);
    assert!(draw_rules(&mut state));
    assert_eq!(shape(&state), ["# One", "--", "# "]);
}

#[test]
fn dashes_that_are_being_typed_stay_text() {
    let mut state = written(&["# One", "---", "after"]);
    state.history.group = RichEditGroup::Typing(1);
    assert!(!draw_rules(&mut state));
    assert_eq!(shape(&state), ["# One", "---", "after"]);
}

#[test]
fn enter_after_the_dashes_makes_the_slide_and_an_undo_takes_it_away() {
    let mut ed = Editor::new(Deck::new("d", "New", Theme::office(), SlideSize::Wide));
    let mut session = FlowSession::open(&ed.deck, &words);
    session.settle(&ed, &words);
    assert_eq!(shape(session.state()), ["# "]);
    let state = type_in(session.state(), 0, "One");
    let _ = session.report(&mut ed, state, &words);
    let mut state = written(&["# One", "---", ""]);
    state.history = session.state().history.clone();
    state.history.record(&session.state().doc, RichEditGroup::None);
    let done = session.report(&mut ed, state, &words);
    assert!(done.reloaded && done.titles);
    assert_eq!(shape(session.state()), ["# One", "--", "# "]);
    assert_eq!(ed.deck.slides.len(), 2);
    assert!(!session.is_stale(&ed.deck));
    let back = step(session.state(), true);
    let _ = session.report(&mut ed, back, &words);
    assert_eq!(ed.deck.slides.len(), 1);
}

#[test]
fn an_undo_of_the_enter_gives_the_dashes_back_as_text() {
    let mut ed = Editor::new(Deck::new("d", "New", Theme::office(), SlideSize::Wide));
    let mut session = FlowSession::open(&ed.deck, &words);
    session.settle(&ed, &words);
    // `---` typed in the second paragraph, then Enter
    let mut state = written(&["# One", "---"]);
    state.history.record(&session.state().doc, RichEditGroup::Typing(1));
    assert!(!session.report(&mut ed, state, &words).reloaded);
    assert_eq!(shape(session.state()), ["# One", "---"]);
    let mut state = written(&["# One", "---", ""]);
    state.history = session.state().history.clone();
    state.history.record(&session.state().doc, RichEditGroup::None);
    assert!(session.report(&mut ed, state, &words).reloaded);
    assert_eq!(shape(session.state()), ["# One", "--", "# "]);
    let back = step(session.state(), true);
    let _ = session.report(&mut ed, back, &words);
    assert_eq!(shape(session.state()), ["# One", "---"], "the step before the Enter, not the line again");
}

// ==== objects ====

#[test]
fn an_object_put_at_the_caret_stands_in_the_text_and_a_shape_at_the_end_of_the_slide() {
    let _words = crate::l10n::in_english();
    let (mut ed, mut session) = open();
    ed.go_to(1);
    let at = title_block(&session, 1) + 1;
    assert_eq!(text_of(&session.state().doc.blocks.as_ref()[at]), "one");
    let table = ed.insert_table(2, 2);
    let shape = ed.insert_shape(crate::model::ShapeKind::Rect);
    session.put_objects(&mut ed, &[table, shape], at);
    session.settle(&ed, &words);
    let names: Vec<String> = project(&ed.deck)
        .iter()
        .filter_map(|b| match b {
            FlowBlock::Object { element, free, .. } if *element == table || *element == shape => Some(format!("{} {free}", *element == table)),
            _ => None,
        })
        .collect();
    assert_eq!(names, ["true false", "false true"], "the table in the text, the shape free");
    let anchor = ed.deck.slides[1].element(table).and_then(|e| e.anchor).expect("an anchor");
    assert_eq!(anchor.after_paragraph, 1);
    assert!(ed.undo() && ed.undo(), "each was one step");
    assert_eq!(ed.deck, flow_test::deck());
}

#[test]
fn a_long_deck_keeps_few_steps_in_the_editor_and_stays_under_the_caps() {
    let mut deck = Deck::new("d", "Long", Theme::office(), SlideSize::Wide);
    let text: Vec<FlowBlock> = (0..crate::limits::MAX_SLIDES + 3)
        .flat_map(|n| {
            [
                FlowBlock::Heading { level: 1, paragraph: Paragraph::plain(&format!("Slide {n}")) },
                FlowBlock::Text(Paragraph { bullet: true, ..Paragraph::plain("a point") }),
                FlowBlock::Rule,
            ]
        })
        .collect();
    let report = crate::flow::sync(&mut deck, &text);
    assert_eq!((report.slides, report.cut > 0), (crate::limits::MAX_SLIDES, true));
    let mut ed = Editor::new(deck);
    let mut session = FlowSession::open(&ed.deck, &words);
    session.settle(&ed, &words);
    let blocks = session.state().doc.blocks.as_ref().len();
    let limit = session.state().history.limit;
    assert!(limit >= 4 && limit * blocks <= HISTORY_BLOCKS, "{limit} steps of {blocks} blocks");
    let started = std::time::Instant::now();
    let at = title_block(&session, 500);
    for n in 0..20 {
        let state = type_in(session.state(), at, &format!("Slide {}", "x".repeat(n)));
        let _ = session.report(&mut ed, state, &words);
    }
    println!("20 keys in a deck of 1,000 slides: {:?}", started.elapsed());
    assert_eq!(ed.deck.slides[500].title(), format!("Slide {}", "x".repeat(19)));
    assert!(ed.undo());
    assert_eq!(ed.deck.slides[500].title(), "Slide 500");
}

// ==== a deck as people have them ====

/// A deck that says more than a document can: runs of one look side by side, a plain line with a level, blank lines, a line that only looks
/// like a mark, a panel behind the title.
fn untidy() -> Deck {
    let mut deck = flow_test::deck();
    let shape = deck.slides[2].elements.last().expect("the shape").clone();
    let panel = deck.mint();
    let slide = &mut deck.slides[1];
    slide.elements.insert(0, crate::model::Element { id: panel, ..shape });
    let body = slide.elements.iter_mut().find(|e| e.placeholder == Some(crate::model::PlaceholderRole::Body)).and_then(|e| e.body_mut()).expect("a text");
    let run = |text: &str| crate::model::Run::plain(text);
    body.paragraphs = vec![
        Paragraph { runs: vec![run("one "), run("and "), run("more")], bullet: true, ..Paragraph::default() },
        Paragraph { bullet: true, ..Paragraph::default() },
        Paragraph { level: 2, ..Paragraph::plain("a deep line") },
        Paragraph::plain("_____"),
        Paragraph::plain("<!-- word: text -->"),
    ];
    deck
}

#[test]
fn an_edit_of_one_slide_leaves_every_other_as_it_is_and_an_undo_gives_the_very_deck() {
    let mut ed = Editor::new(untidy());
    let mut session = FlowSession::open(&ed.deck, &words);
    session.settle(&ed, &words);
    let start = ed.deck.clone();
    assert_eq!(session.slide_of(usize::MAX), 2, "a line of the deck that looks like a rule is none");
    let at = title_block(&session, 2);
    let state = type_in(session.state(), at, "Beta!");
    let done = session.report(&mut ed, state, &words);
    assert_eq!((done.report.changed, done.report.added), (1, 0));
    assert_eq!(ed.deck.slides[..2], start.slides[..2]);
    let back = step(session.state(), true);
    let _ = session.report(&mut ed, back, &words);
    assert_eq!(ed.deck, start);
    // an edit of the untidy slide keeps its lines, their levels and the panel under the title
    let at = title_block(&session, 1);
    let state = type_in(session.state(), at, "Alpha!");
    let _ = session.report(&mut ed, state, &words);
    assert_eq!(ed.deck.slides.len(), 3);
    let (now, was) = (&ed.deck.slides[1], &start.slides[1]);
    assert_eq!(now.elements.iter().map(|e| e.id).collect::<Vec<_>>(), was.elements.iter().map(|e| e.id).collect::<Vec<_>>());
    let lines = |s: &crate::model::Slide| {
        let body = s.placeholder(crate::model::PlaceholderRole::Body).and_then(crate::model::Element::body).expect("a text");
        body.paragraphs.iter().map(|p| (p.text(), p.bullet, p.level)).collect::<Vec<_>>()
    };
    assert_eq!(lines(now), lines(was));
}

#[test]
fn dashes_typed_beside_a_line_of_the_deck_that_looks_like_them_still_make_a_slide() {
    let mut ed = Editor::new(untidy());
    let mut session = FlowSession::open(&ed.deck, &words);
    session.settle(&ed, &words);
    let mut state = session.state().clone();
    let mut blocks = state.doc.blocks.as_ref().to_vec();
    let at = title_block(&session, 2) + 1;
    let line = to_rich(&[FlowBlock::Text(Paragraph::plain("x"))], &words).blocks.as_ref()[0].clone();
    blocks.insert(at, line);
    state.doc = RichTextDoc::create_from_blocks(blocks);
    let state = type_in(&state, at, "---");
    let _ = session.report(&mut ed, state, &words);
    assert_eq!(ed.deck.slides.len(), 4);
}

#[test]
fn a_text_over_the_cap_is_cut_and_the_document_shows_what_was_kept() {
    let (mut ed, mut session) = open();
    let at = title_block(&session, 1) + 1;
    let state = type_in(session.state(), at, &"x".repeat(crate::limits::MAX_OUTLINE_CHARS + 10));
    let done = session.report(&mut ed, state, &words);
    assert_eq!((done.report.text_cut > 0, done.report.cut, done.reloaded), (true, 0, true));
    let kept = text_of(&session.state().doc.blocks.as_ref()[at]).chars().count();
    assert_eq!(kept, crate::limits::MAX_OUTLINE_CHARS);
    assert!(!session.is_stale(&ed.deck));
}

#[test]
fn bullets_under_the_title_of_a_new_deck_stand_left_in_the_document_too() {
    let mut ed = Editor::new(Deck::new("d", "New", Theme::office(), SlideSize::Wide));
    let mut session = FlowSession::open(&ed.deck, &words);
    session.settle(&ed, &words);
    let centred = azul::widgets::RichAlign::Center;
    assert!(session.state().doc.blocks.as_ref()[0].align == centred);
    let mut state = session.state().clone();
    state.history.record(&session.state().doc, RichEditGroup::None);
    let mut blocks = written(&["# One", "first"]).doc.blocks.as_ref().to_vec();
    blocks[1].kind = RichBlockKind::Bullet(0);
    for block in &mut blocks {
        block.align = centred;
    }
    state.doc = RichTextDoc::create_from_blocks(blocks);
    assert!(session.report(&mut ed, state, &words).reloaded);
    assert!(session.state().doc.blocks.as_ref().iter().all(|b| b.align == azul::widgets::RichAlign::Left));
    assert!(session.state().can_undo(), "the editor keeps its step");
}

#[test]
fn a_setting_typed_as_text_is_drawn_as_one_when_the_person_goes_on() {
    let mut state = written(&["# One", "<!-- section: Intro -->", "after"]);
    state.history.group = RichEditGroup::Typing(1);
    assert!(!draw_rules(&mut state), "it is being typed");
    state.history.group = RichEditGroup::None;
    assert!(draw_rules(&mut state));
    assert!(matches!(state.doc.blocks.as_ref()[1].kind, RichBlockKind::Image(_)));
    assert_eq!(mark_of(&state.doc.blocks.as_ref()[1]), Mark::Setting("section".into(), "Intro".into()));
    assert!(!draw_rules(&mut state), "once");
}

use super::*;
use crate::{
    flow::{flow_test, FlowBlock},
    flow_doc::{object_src, parse_object_src},
    model::Paragraph,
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

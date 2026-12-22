use std::path::PathBuf;

use super::*;
use crate::{
    args::Args,
    flow::flow_test,
    model::{Frame, Paragraph, ShapeKind, TextBody},
};

fn has_id(dom: &Dom, id: &str) -> bool {
    dom.root.has_id(id) || dom.children.as_ref().iter().any(|c| has_id(c, id))
}

/// Every text node under `dom`, in document order.
fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let Some(t) = dom.root.node_type.get_text().into_option() {
        out.push(t.as_str().to_string());
    }
    for child in dom.children.as_ref() {
        texts(child, out);
    }
}

/// The deck of the flow's tests, open and shown in the flow.
fn state() -> AppState {
    let mut st = AppState::new(Args::default(), PathBuf::from("data"));
    st.open.push(OpenDeck::new(flow_test::deck(), HashMap::new(), true));
    prepare(&mut st);
    st
}

fn element(kind: ElementKind) -> Element {
    Element::new(1, Frame::new(0.0, 0.0, 10.0, 10.0), kind)
}

#[test]
fn a_bubble_says_what_the_object_is_and_what_it_is_called() {
    let _words = crate::l10n::in_english();
    let picture = element(ElementKind::Image { media: "media/harbor.png".into(), fit: crate::model::ImageFit::Contain });
    assert_eq!(bubble_words(&picture), ("image", "Picture".to_string(), "harbor.png".to_string()));
    let table = element(ElementKind::Table { rows: vec![vec![String::new(); 3]; 2], header: true });
    assert_eq!(bubble_words(&table), ("table_chart", "Table".to_string(), "2 x 3".to_string()));
    let mut body = TextBody::default();
    body.paragraphs.push(Paragraph::plain("Start here"));
    let shape = element(ElementKind::Shape { shape: ShapeKind::Arrow, fill: None, stroke: None, stroke_width: 0.0, body: body.clone() });
    assert_eq!(bubble_words(&shape), (ShapeKind::Arrow.icon(), "Arrow".to_string(), "Start here".to_string()));
    let text = element(ElementKind::Text { body });
    assert_eq!(bubble_words(&text), ("text_fields", "Text Box".to_string(), "Start here".to_string()));
}

#[test]
fn a_picture_keeps_its_proportions_in_its_bubble() {
    assert_eq!(thumb_size(960.0, 640.0), (96.0, 64.0));
    assert_eq!(thumb_size(1920.0, 320.0), (96.0, 16.0));
    assert_eq!(thumb_size(20.0, 10.0), (20.0, 10.0), "a small one is not blown up");
    assert_eq!(thumb_size(0.0, 10.0), THUMB);
    assert_eq!(thumb_size(f32::NAN, 10.0), THUMB);
    assert_eq!(thumb_size(100_000.0, 1.0), (96.0, 1.0));
}

#[test]
fn the_flow_shows_every_object_as_a_bubble_and_no_dashed_box_of_the_editor() {
    let _words = crate::l10n::in_english();
    let st = state();
    let d = st.deck().expect("a deck");
    let dom = page(&RefAny::new(()), d, false);
    let ids: Vec<u64> =
        d.editor.deck.slides.iter().flat_map(|s| s.elements.iter()).filter(|e| e.placeholder.is_none()).map(|e| e.id).collect();
    assert_eq!(ids.len(), 3);
    for id in ids {
        assert!(has_id(&dom, &ids::bubble(id)), "object {id}");
    }
    let mut all = Vec::new();
    texts(&dom, &mut all);
    assert!(all.iter().any(|t| t == "Alpha") && all.iter().any(|t| t == "Table"), "{all:?}");
    assert!(!all.iter().any(|t| t.starts_with("Image:")), "{all:?}");
}

#[test]
fn a_new_presentation_says_where_the_title_goes_and_one_with_text_does_not() {
    let _words = crate::l10n::in_english();
    let mut st = AppState::new(Args::default(), PathBuf::from("data"));
    let blank = crate::model::Deck::new("a", "New", crate::model::Theme::office(), crate::model::SlideSize::Wide);
    st.open.push(OpenDeck::new(blank, HashMap::new(), false));
    prepare(&mut st);
    let hint = |st: &AppState| {
        let mut all = Vec::new();
        texts(&page(&RefAny::new(()), st.deck().expect("a deck"), true), &mut all);
        all.iter().any(|t| t == "Title")
    };
    assert!(hint(&st));
    st.open[0].editor.deck.add_slide(1, crate::model::LayoutKind::TitleAndContent);
    prepare(&mut st);
    assert!(!hint(&st), "two slides are no new presentation");
}

#[test]
fn the_first_slides_of_a_file_that_is_opening_take_no_typing_and_no_click() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open[0].opening = Some(1);
    let dom = page(&RefAny::new(()), st.deck().expect("a deck"), false);
    fn callbacks(dom: &Dom) -> usize {
        dom.root.callbacks.as_slice().len() + dom.children.as_ref().iter().map(callbacks).sum::<usize>()
    }
    assert_eq!(callbacks(&dom), 0);
}

#[test]
fn a_search_goes_to_the_bubble_or_the_line_that_holds_the_words() {
    let heading = |t: &str| FlowBlock::Heading { level: 1, paragraph: Paragraph::plain(t) };
    let text = |t: &str| FlowBlock::Text(Paragraph::plain(t));
    let object = |element: u64| FlowBlock::Object { element, kind: None, free: false, detail: String::new() };
    let blocks = [heading("One"), text("lantern"), FlowBlock::Rule, heading("Two"), text("a Lantern"), object(9), text("end")];
    assert_eq!(found_block(&blocks, 1, None, "lantern"), 4);
    assert_eq!(found_block(&blocks, 0, None, "LANTERN"), 1);
    assert_eq!(found_block(&blocks, 1, Some(9), "lantern"), 5, "the words are in the object");
    assert_eq!(found_block(&blocks, 1, None, "nowhere"), 3, "in the notes: the slide itself");
    assert_eq!(found_block(&blocks, 7, None, "x"), 0);
    assert_eq!(found_block(&[], 0, None, "x"), 0);
}

#[test]
fn a_view_that_is_not_the_flow_needs_no_document() {
    let _words = crate::l10n::in_english();
    let mut st = AppState::new(Args::default(), PathBuf::from("data"));
    st.open.push(OpenDeck::new(flow_test::deck(), HashMap::new(), true));
    st.view = View::Slides;
    prepare(&mut st);
    assert!(st.open[0].flow.is_none());
    st.view = View::Flow;
    prepare(&mut st);
    assert!(st.open[0].flow.is_some());
}

#[test]
fn a_slide_is_shown_with_the_line_before_it_and_the_first_from_the_top() {
    let heading = |t: &str| FlowBlock::Heading { level: 1, paragraph: Paragraph::plain(t) };
    let setting = FlowBlock::Directive { key: "section".into(), value: "Two".into() };
    let blocks = [heading("One"), FlowBlock::Rule, setting, heading("Two"), FlowBlock::Rule, heading("Three")];
    assert_eq!([0, 1, 2, 3].map(|slide| top_of_slide(&blocks, slide)), [None, Some(1), Some(4), None]);
}

#[test]
fn the_shapes_of_a_slide_are_one_label_and_no_setting_is_written_as_a_comment() {
    let _words = crate::l10n::in_english();
    let mut st = AppState::new(Args::default(), PathBuf::from("data"));
    st.open.push(OpenDeck::new(crate::model::showcase_deck("s"), HashMap::new(), true));
    prepare(&mut st);
    let mut all = Vec::new();
    texts(&page(&RefAny::new(()), st.deck().expect("a deck"), false), &mut all);
    assert!(all.iter().any(|t| t == "4 shapes") && all.iter().any(|t| t == "The festival"), "{all:?}");
    assert!(!all.iter().any(|t| t.contains("<!--")), "{all:?}");
}

#[test]
fn a_reveal_waits_for_the_window_that_has_its_place_and_not_for_ever() {
    let reveal = Reveal { block: 3, top: Top::Start, caret: Some(0) };
    let mut slot = Some((reveal, 7, 2));
    assert_eq!(due(&mut slot, 7, |_| true), None, "the window is the one from before");
    assert_eq!(due(&mut slot, 8, |_| false), None, "built, without the block");
    assert_eq!(due(&mut slot.clone(), 8, |r| r.block == 3), Some(reveal));
    assert_eq!(due(&mut slot, 8, |_| false), None);
    assert_eq!(slot, None, "given up");
}

#[test]
fn the_caret_goes_past_the_labels_to_the_nearest_line_of_text() {
    let _words = crate::l10n::in_english();
    let mut st = AppState::new(Args::default(), PathBuf::from("data"));
    st.open.push(OpenDeck::new(crate::model::showcase_deck("s"), HashMap::new(), true));
    prepare(&mut st);
    let blocks = blocks_of(&st);
    let (first, at_end) = text_near(&blocks, 0).expect("text");
    assert!(first > 0 && !at_end && matches!(blocks[first].kind, RichBlockKind::Heading(1)), "after the labels of the first slide");
    let (last, at_end) = text_near(&blocks, blocks.len()).expect("text");
    assert!(last < blocks.len() - 1 && at_end && matches!(blocks[last].kind, RichBlockKind::Paragraph), "before the label at the end");
    assert_eq!(text_near(&blocks, first), Some((first, false)));
    assert_eq!(text_near(&[], 0), None);
}

#[test]
fn an_undo_puts_the_caret_behind_what_it_changed() {
    let line = |t: &str| crate::flow_doc::to_rich(&[FlowBlock::Text(Paragraph::plain(t))], &object_word).blocks.as_ref()[0].clone();
    let doc = |lines: &[&str]| lines.iter().map(|t| line(t)).collect::<Vec<_>>();
    assert_eq!(changed_place(&doc(&["one", "twoQ", "three"]), &doc(&["one", "two", "three"])), (1, 3), "a letter taken back");
    assert_eq!(changed_place(&doc(&["one", "to"]), &doc(&["one", "two"])), (1, 2), "a letter given back");
    assert_eq!(changed_place(&doc(&["one", "new", "two"]), &doc(&["one", "two"])), (0, 3), "a line taken back: behind the one before it");
    assert_eq!(changed_place(&doc(&["one"]), &doc(&["one", "two"])), (1, 3));
    assert_eq!(changed_place(&doc(&["aa"]), &doc(&["a"])), (0, 1), "the same letter twice");
    assert_eq!(changed_place(&doc(&["ä"]), &doc(&["ö"])), (0, 2));
    assert_eq!(changed_place(&[], &[]), (0, 0));
}

#[test]
fn a_place_in_a_text_is_the_run_and_the_byte_in_it() {
    assert_eq!(place_in(&[5, 3], 0), (0, 0));
    assert_eq!(place_in(&[5, 3], 5), (0, 5), "the end of a run is not the start of the next");
    assert_eq!(place_in(&[5, 3], 6), (1, 1));
    assert_eq!(place_in(&[5, 3], usize::MAX), (1, 3));
    assert_eq!(place_in(&[], 4), (0, 0), "an empty line");
}

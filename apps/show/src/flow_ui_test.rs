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

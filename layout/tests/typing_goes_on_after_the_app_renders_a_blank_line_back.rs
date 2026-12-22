//! Enter in a field of several lines, the app stores the text and renders it
//! back, the next letter goes onto the new line.
//!
//! The edited text holds an empty run for a blank line (`"one" · break · ""`)
//! and the caret stands in it. The same text rendered by the app was laid out
//! as `"one" · break`: no run for the blank line, so the caret fell back to
//! the end of the line above it and the next letter was typed there. AzChat's
//! message field grows with its text, which is a rebuild after every Enter.

use azul_core::{
    dom::{Dom, DomId, DomNodeId, IdOrClass, NodeId},
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::{NodeHierarchyItemId, StyledDom},
};
use azul_layout::{
    block_content::FlatByte, callbacks::ExternalSystemCallbacks, window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

/// `body(0) > div.host[contenteditable](1) > div.p(2) > text(3)`: the shape
/// of a `TextArea`.
const HOST: usize = 1;
const P: usize = 2;

fn dnid(n: usize) -> DomNodeId {
    DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(n))),
    }
}

fn class(name: &str) -> azul_core::dom::IdOrClassVec {
    vec![IdOrClass::Class(name.into())].into()
}

/// The app renders `text`.
fn render(lw: &mut LayoutWindow, text: &str, white_space: &str) {
    let paragraph = Dom::create_div()
        .with_ids_and_classes(class("p"))
        .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(text));
    let host = Dom::create_div()
        .with_ids_and_classes(class("host"))
        .with_contenteditable(true)
        .with_child(paragraph);
    let mut dom = Dom::create_body().with_child(host);
    let css = format!("body {{ font-size: 14px; width: 600px; }} .p {{ display: block; white-space: {white_space}; }}");
    let (css, _) = azul_css::parser2::new_from_str(&css);
    let window_state = lw.current_window_state.clone();
    lw.layout_new_generation(
        StyledDom::create(&mut dom, css),
        &window_state,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut Some(Vec::new()),
    )
    .unwrap();
    lw.focus_manager.set_focused_node(Some(dnid(HOST)));
}

fn window(text: &str, white_space: &str) -> LayoutWindow {
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    let mut window_state = FullWindowState::default();
    window_state.size.dimensions = LogicalSize::new(800.0, 600.0);
    lw.current_window_state = window_state;
    render(&mut lw, text, white_space);
    lw
}

fn text_of(lw: &LayoutWindow) -> String {
    let content = lw.get_text_before_textinput(DomId::ROOT_ID, NodeId::new(P));
    lw.extract_text_from_inline_content(&content)
}

/// The caret at byte `at` of the paragraph's text.
fn put_caret(lw: &mut LayoutWindow, at: usize) {
    let caret = lw
        .element_content(DomId::ROOT_ID, NodeId::new(P))
        .caret_at(FlatByte(at))
        .expect("a place in the text");
    assert!(lw.start_editing_at(caret, DomId::ROOT_ID, NodeId::new(P), 0));
}

fn typed(lw: &mut LayoutWindow, letters: &str) {
    let _ = lw.record_text_input(letters);
    let _ = lw.apply_text_changeset();
}

#[test]
fn the_letters_after_an_enter_go_onto_the_new_line_after_a_rebuild() {
    for (text, at, want) in [
        ("one", 3, "one\nxy"),
        ("one\ntwo", 3, "one\nxy\ntwo"),
        ("one\n\ntwo", 4, "one\n\nxy\ntwo"),
        ("one", 0, "\nxyone"),
    ] {
        let mut lw = window(text, "pre-wrap");
        put_caret(&mut lw, at);
        typed(&mut lw, "\n");
        for letter in ["x", "y"] {
            // the app stored the text and shows it
            let stored = text_of(&lw);
            render(&mut lw, &stored, "pre-wrap");
            typed(&mut lw, letter);
        }
        assert_eq!(text_of(&lw), want, "Enter at {at} of {text:?}, then \"xy\"");
    }
}

#[test]
fn every_place_of_a_text_with_blank_lines_is_a_caret_of_its_own() {
    for white_space in ["pre-wrap", "pre", "pre-line"] {
        for text in ["one\n", "\none", "one\n\ntwo", "\n", "\n\n", "a\n\n\nb\n"] {
            let lw = window(text, white_space);
            let content = lw.element_content(DomId::ROOT_ID, NodeId::new(P));
            assert_eq!(content.flat_text(), text);
            for at in 0..=text.len() {
                let caret = content.caret_at(FlatByte(at)).expect("a caret");
                assert_eq!(content.flat_byte_of(&caret), FlatByte(at), "{text:?} at {at}, {white_space}: {caret:?}");
            }
        }
    }
}

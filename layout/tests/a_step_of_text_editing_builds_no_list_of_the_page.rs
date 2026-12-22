//! A step of text editing builds no display list: it paints the text it changed into the one that is there, once (E78).
//!
//! `LayoutWindow::regenerate_display_list_for_dom` emits the list of the WHOLE page from its layout tree: every box
//! of the page is visited, whatever the edit changed. A typed letter, a composing step, the end of a composition and the
//! landing of an edit again after a layout pass each built it, some of them twice (28 ms of the 72 ms a letter took on
//! the 4,182 nodes of AzWidgets). Each now puts the one text it changed into the list that is kept
//! (`solver3::display_list::node_patch::plan_texts`).
//!
//! Every test counts the builds (`FrameReport::dl_rebuilds`) and the patches (`FrameReport::dl_node_patches`) of one step,
//! after the step is shown to have done its work (glyphs on the screen, text in the field): a count of nothing is
//! no measurement.

use azul_core::{
    dom::{Dom, DomId, DomNodeId, IdOrClass, NodeId},
    geom::LogicalSize,
    resources::RendererResources,
    selection::{CursorAffinity, GraphemeClusterId, TextCursor},
    styled_dom::{NodeHierarchyItemId, StyledDom},
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks, solver3::display_list::DisplayListItem,
    window::LayoutWindow, window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

const CSS: &str =
    "* { margin: 0; padding: 0; } body { font-size: 14px; width: 600px; } .p { display: block; }";

/// `body(0) > div[contenteditable](1) > div.p(2) > text(3)`: the shape the text widgets use. The edits go to the
/// inline formatting root (2).
const IFC_ROOT: usize = 2;

fn p_wrapped_dom(content: &str) -> StyledDom {
    let ids: azul_core::dom::IdOrClassVec = vec![IdOrClass::Class("p".into())].into();
    let mut dom =
        Dom::create_body().with_child(Dom::create_div().with_contenteditable(true).with_child(
            Dom::create_div().with_ids_and_classes(ids).with_child(
                Dom::create_text_do_not_use_without_block_level_wrapper(content),
            ),
        ));
    let (css, _) = azul_css::parser2::new_from_str(CSS);
    StyledDom::create(&mut dom, css)
}

fn window_state() -> FullWindowState {
    let mut state = FullWindowState::default();
    state.size.dimensions = LogicalSize::new(800.0, 600.0);
    state
}

/// One layout pass of the page, as a shell runs it after the app built its DOM.
fn layout_pass(lw: &mut LayoutWindow, content: &str) {
    lw.layout_and_generate_display_list(
        p_wrapped_dom(content),
        &window_state(),
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut Some(Vec::new()),
    )
    .expect("a layout pass");
}

fn p_wrapped_editable(content: &str) -> LayoutWindow {
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    lw.current_window_state = window_state();
    layout_pass(&mut lw, content);
    lw
}

fn cursor(byte: u32) -> TextCursor {
    TextCursor {
        cluster_id: GraphemeClusterId {
            source_run: 0,
            start_byte_in_run: byte,
        },
        affinity: CursorAffinity::Leading,
    }
}

fn start_editing(lw: &mut LayoutWindow, at: u32) {
    lw.focus_manager.set_focused_node(Some(DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(IFC_ROOT))),
    }));
    assert!(
        lw.start_editing_at(cursor(at), DomId::ROOT_ID, NodeId::new(IFC_ROOT), 0),
        "premise: an editing session opens in the field"
    );
    // The list a shell makes when the focus moves.
    lw.regenerate_display_list_for_dom(DomId::ROOT_ID);
}

fn text_of(lw: &LayoutWindow) -> String {
    let content = lw.get_text_before_textinput(DomId::ROOT_ID, NodeId::new(IFC_ROOT));
    lw.extract_text_from_inline_content(&content)
}

fn glyph_count(lw: &LayoutWindow) -> usize {
    lw.get_layout_result(&DomId::ROOT_ID)
        .expect("layout result")
        .display_list
        .items
        .iter()
        .map(|item| match item {
            DisplayListItem::Text { glyphs, .. } => glyphs.len(),
            _ => 0,
        })
        .sum()
}

fn compose(lw: &mut LayoutWindow, text: &str) {
    lw.text_edit_manager.set_preedit(text.to_string(), -1, -1);
    lw.apply_preedit_to_text_cache(DomId::ROOT_ID, NodeId::new(IFC_ROOT));
}

fn end_composition(lw: &mut LayoutWindow) {
    lw.text_edit_manager.clear_preedit();
    lw.apply_preedit_to_text_cache(DomId::ROOT_ID, NodeId::new(IFC_ROOT));
}

/// How many times `step` made the display list of the whole page, and how many times it painted into the one there was.
fn lists_built_and_patched_by(lw: &mut LayoutWindow, step: impl FnOnce(&mut LayoutWindow)) -> (u32, u32) {
    let before = (lw.frame_report.dl_rebuilds, lw.frame_report.dl_node_patches);
    step(lw);
    (lw.frame_report.dl_rebuilds - before.0, lw.frame_report.dl_node_patches - before.1)
}

/// A step of a composition shapes the composed glyphs into the field and paints them into the list.
///
/// Mutation: build the list after `reshape_text_node` in `apply_preedit_to_text_cache` (the code of before E78): one.
#[test]
fn a_composing_step_builds_no_list() {
    let mut lw = p_wrapped_editable("ab");
    start_editing(&mut lw, 0);
    let base_glyphs = glyph_count(&lw);
    compose(&mut lw, "x");

    let built = lists_built_and_patched_by(&mut lw, |lw| compose(lw, "xy"));

    assert_eq!(
        glyph_count(&lw),
        base_glyphs + 2,
        "premise: the step put the composed glyphs on the screen"
    );
    assert_eq!(built, (0, 1), "a composing step builds no list of the page and paints into the one there is once");
}

/// The end of a composition (a commit, a cancel) takes the composed glyphs off the screen, and out of the list.
#[test]
fn the_end_of_a_composition_builds_no_list() {
    let mut lw = p_wrapped_editable("ab");
    start_editing(&mut lw, 0);
    let base_glyphs = glyph_count(&lw);
    compose(&mut lw, "xy");
    assert_eq!(glyph_count(&lw), base_glyphs + 2, "premise: the composition is on the screen");

    let built = lists_built_and_patched_by(&mut lw, end_composition);

    assert_eq!(glyph_count(&lw), base_glyphs, "the composed glyphs are gone");
    assert_eq!(built, (0, 1), "the end of a composition builds no list");
}

/// A typed character lands in the field (`update_text_cache_after_edit`) and in the list.
#[test]
fn a_typed_character_builds_no_list() {
    let mut lw = p_wrapped_editable("ab");
    start_editing(&mut lw, 0);
    let base_glyphs = glyph_count(&lw);

    let built = lists_built_and_patched_by(&mut lw, |lw| {
        let _ = lw.record_text_input("x");
        let _ = lw.apply_text_changeset();
    });

    assert_eq!(text_of(&lw), "xab", "premise: the character landed in the field");
    assert_eq!(glyph_count(&lw), base_glyphs + 1, "premise: and is on the screen");
    assert_eq!(built, (0, 1), "a typed character builds no list of the page");
}

/// A layout pass after an edit puts the edit back on the screen (the app's DOM holds the text it had; the overlay holds
/// what was typed since): that builds no list more than the same pass of a page nobody edited, and paints one text.
///
/// Mutation: build the list after the re-shape in `reapply_dirty_text_node` (the code of before E78): one more.
#[test]
fn a_layout_pass_after_an_edit_builds_no_list_more_than_one_without() {
    let mut untouched = p_wrapped_editable("ab");
    let at_rest = lists_built_and_patched_by(&mut untouched, |lw| layout_pass(lw, "ab"));

    let mut edited = p_wrapped_editable("ab");
    start_editing(&mut edited, 0);
    let _ = edited.record_text_input("x");
    let _ = edited.apply_text_changeset();
    assert_eq!(text_of(&edited), "xab", "premise: the character landed in the field");
    let after_an_edit = lists_built_and_patched_by(&mut edited, |lw| layout_pass(lw, "ab"));

    assert_eq!(text_of(&edited), "xab", "the edit is still in the field after the pass");
    assert_eq!(
        after_an_edit,
        (at_rest.0, at_rest.1 + 1),
        "the edited field is painted into the list of the pass (the pass of a page nobody edited: {at_rest:?})"
    );
}

/// The landing of an edit again (`reapply_dirty_text_node`, what a shell runs after a pass that laid the field out from
/// the app's text) re-shapes the edited text and paints it into the list.
#[test]
fn landing_an_edit_again_builds_no_list() {
    let mut lw = p_wrapped_editable("ab");
    start_editing(&mut lw, 0);
    let _ = lw.record_text_input("x");
    let _ = lw.apply_text_changeset();
    assert_eq!(text_of(&lw), "xab", "premise: the character landed in the field");
    let glyphs = glyph_count(&lw);

    let built = lists_built_and_patched_by(&mut lw, |lw| {
        lw.reapply_dirty_text_node(DomId::ROOT_ID, NodeId::new(IFC_ROOT));
    });

    assert_eq!(glyph_count(&lw), glyphs, "the edit is on the screen as before");
    assert_eq!(built, (0, 1), "landing an edit again builds no list of the page");
}

//! A step of text editing builds the document's display list ONCE (E78).
//!
//! `LayoutWindow::regenerate_display_list_for_dom` emits the list of the WHOLE page from its layout tree: every box
//! of the page is visited, whatever the edit changed (10.8 ms for the 2,702 nodes of AzWidgets on the box, E78 table;
//! about ten times that on a phone). `reshape_text_node` ends with it, since an edit that changed the shaped text
//! must reach the screen. Five of its callers (a composing step, the end of a composition, a seat's twins of both,
//! and the landing of an edit again after a layout pass) then built the same list a second time, from the same
//! tree: one composing step of that page cost 26.2 ms, two list builds of it.
//!
//! Every test counts the builds (`FrameReport::dl_rebuilds`, one per `regenerate_display_list_for_dom`) of one step,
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

/// How many times `step` made the display list of the whole page.
fn lists_built_by(lw: &mut LayoutWindow, step: impl FnOnce(&mut LayoutWindow)) -> u32 {
    let before = lw.frame_report.dl_rebuilds;
    step(lw);
    lw.frame_report.dl_rebuilds - before
}

/// A step of a composition shapes the composed glyphs into the field and builds the list once.
///
/// Mutation: build the list again after `reshape_text_node` in `apply_preedit_to_text_cache` (the code of before E78): two.
#[test]
fn a_composing_step_builds_the_list_once() {
    let mut lw = p_wrapped_editable("ab");
    start_editing(&mut lw, 0);
    let base_glyphs = glyph_count(&lw);
    compose(&mut lw, "x");

    let built = lists_built_by(&mut lw, |lw| compose(lw, "xy"));

    assert_eq!(
        glyph_count(&lw),
        base_glyphs + 2,
        "premise: the step put the composed glyphs on the screen"
    );
    assert_eq!(built, 1, "a composing step builds the list of the page once, not once per call it makes");
}

/// The end of a composition (a commit, a cancel) takes the composed glyphs off the screen and builds the list once.
#[test]
fn the_end_of_a_composition_builds_the_list_once() {
    let mut lw = p_wrapped_editable("ab");
    start_editing(&mut lw, 0);
    let base_glyphs = glyph_count(&lw);
    compose(&mut lw, "xy");
    assert_eq!(glyph_count(&lw), base_glyphs + 2, "premise: the composition is on the screen");

    let built = lists_built_by(&mut lw, end_composition);

    assert_eq!(glyph_count(&lw), base_glyphs, "the composed glyphs are gone");
    assert_eq!(built, 1, "the end of a composition builds the list once");
}

/// A typed character lands in the field (`update_text_cache_after_edit`) and builds the list once.
#[test]
fn a_typed_character_builds_the_list_once() {
    let mut lw = p_wrapped_editable("ab");
    start_editing(&mut lw, 0);
    let base_glyphs = glyph_count(&lw);

    let built = lists_built_by(&mut lw, |lw| {
        let _ = lw.record_text_input("x");
        let _ = lw.apply_text_changeset();
    });

    assert_eq!(text_of(&lw), "xab", "premise: the character landed in the field");
    assert_eq!(glyph_count(&lw), base_glyphs + 1, "premise: and is on the screen");
    assert_eq!(built, 1, "a typed character builds the list of the page once");
}

/// A layout pass after an edit puts the edit back on the screen (the app's DOM holds the text it had; the overlay holds
/// what was typed since): that costs ONE list build of the page more than the same pass of a page nobody edited.
///
/// Mutation: build the list again after the re-shape in `reapply_dirty_text_node` (the code of before E78): two more.
#[test]
fn a_layout_pass_after_an_edit_builds_the_list_once_more_for_the_edit_and_not_twice() {
    let mut untouched = p_wrapped_editable("ab");
    let at_rest = lists_built_by(&mut untouched, |lw| layout_pass(lw, "ab"));

    let mut edited = p_wrapped_editable("ab");
    start_editing(&mut edited, 0);
    let _ = edited.record_text_input("x");
    let _ = edited.apply_text_changeset();
    assert_eq!(text_of(&edited), "xab", "premise: the character landed in the field");
    let after_an_edit = lists_built_by(&mut edited, |lw| layout_pass(lw, "ab"));

    assert_eq!(text_of(&edited), "xab", "the edit is still in the field after the pass");
    assert_eq!(
        after_an_edit,
        at_rest + 1,
        "the pass builds the list once more for the edited field (the pass of a page nobody edited builds {at_rest})"
    );
}

/// The landing of an edit again (`reapply_dirty_text_node`, what a shell runs after a pass that laid the field out from
/// the app's text) re-shapes the edited text and builds the list once.
#[test]
fn landing_an_edit_again_builds_the_list_once() {
    let mut lw = p_wrapped_editable("ab");
    start_editing(&mut lw, 0);
    let _ = lw.record_text_input("x");
    let _ = lw.apply_text_changeset();
    assert_eq!(text_of(&lw), "xab", "premise: the character landed in the field");
    let glyphs = glyph_count(&lw);

    let built = lists_built_by(&mut lw, |lw| {
        lw.reapply_dirty_text_node(DomId::ROOT_ID, NodeId::new(IFC_ROOT));
    });

    assert_eq!(glyph_count(&lw), glyphs, "the edit is on the screen as before");
    assert_eq!(built, 1, "landing an edit again builds the list of the page once");
}

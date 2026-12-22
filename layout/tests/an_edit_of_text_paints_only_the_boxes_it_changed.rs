//! A step of text editing paints the text it changed into the list that is there, and touches no other box (E78).
//!
//! `LayoutWindow::reshape_text_node` writes the edited text into the inline layout of ONE box, in place, and the page's display
//! list has to show it. It built the whole list for it - every box of the page painted again, 4 us a node: 10.8 ms for the
//! 2,702 nodes of `AzWidgets` on the box, ten times that on a phone, for every typed character and every step of a
//! composition. Now the text of that box alone is painted and put into the list that is kept
//! (`solver3::display_list::node_patch::plan_texts`).
//!
//! Two things are pinned. The counters of the patch (`LayoutWindow::display_list_patch_counters`) say how much the step
//! painted and copied; and the list it leaves is, item for item, the list a build of the whole page
//! makes from the same layout - what the copy must never change, whatever stands around the edited text (a scroll container
//! whose bars follow its content, an inline box that moves along the line).

use azul_core::{
    dom::{Dom, DomId, DomNodeId, IdOrClass, NodeId},
    geom::LogicalSize,
    resources::RendererResources,
    selection::{CursorAffinity, GraphemeClusterId, TextCursor},
    styled_dom::{NodeHierarchyItemId, StyledDom},
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

const CSS: &str = "* { margin: 0; padding: 0; } body { font-size: 14px; width: 600px; } .p { display: block; } \
                   .scroll { overflow: auto; height: 40px; width: 300px; } \
                   .ib { display: inline-block; width: 20px; height: 10px; background: #ff0000; }";

/// What stands around the edited paragraph.
#[derive(Clone, Copy)]
enum Around {
    /// Plain blocks above and below it.
    Paragraphs,
    /// A scroll container with its bars, and an inline box after the text on the line.
    ScrollContainerAndInlineBox,
}

/// The page, and the node of its DOM the edits go to.
struct Page {
    dom: StyledDom,
    /// The block that holds the text: the node the edits go to.
    ifc_root: usize,
}

fn page(around: Around, content: &str) -> Page {
    const PARAGRAPHS: usize = 30;
    let ids: azul_core::dom::IdOrClassVec = vec![IdOrClass::Class("p".into())].into();
    let editor_text = Dom::create_text_do_not_use_without_block_level_wrapper(content);
    let mut paragraph_with_the_text = Dom::create_div().with_ids_and_classes(ids).with_child(editor_text);
    if matches!(around, Around::ScrollContainerAndInlineBox) {
        paragraph_with_the_text = paragraph_with_the_text
            .with_child(Dom::create_div().with_ids_and_classes(vec![IdOrClass::Class("ib".into())].into()));
    }
    let editor = Dom::create_div().with_contenteditable(true).with_child(paragraph_with_the_text);
    let editor = match around {
        Around::Paragraphs => editor,
        Around::ScrollContainerAndInlineBox => Dom::create_div()
            .with_ids_and_classes(vec![IdOrClass::Class("scroll".into())].into())
            .with_child(editor),
    };
    let middle = PARAGRAPHS / 2;
    let mut body = Dom::create_body();
    let mut editor = Some(editor);
    for i in 0..PARAGRAPHS {
        if i == middle {
            body = body.with_child(editor.take().expect("the editor stands once"));
        } else {
            body = body.with_child(
                Dom::create_div()
                    .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(format!("paragraph {i}"))),
            );
        }
    }
    // body 0; every paragraph above the editor is two nodes (its div and its text).
    let editor_host = 1 + 2 * middle;
    let ifc_root = match around {
        // editor host (contenteditable) > paragraph (`.p`, the block that holds the text)
        Around::Paragraphs => editor_host + 1,
        // scroll container > editor host > paragraph
        Around::ScrollContainerAndInlineBox => editor_host + 2,
    };
    let mut dom = body;
    let (css, _) = azul_css::parser2::new_from_str(CSS);
    Page { dom: StyledDom::create(&mut dom, css), ifc_root }
}

fn window_state() -> FullWindowState {
    let mut state = FullWindowState::default();
    state.size.dimensions = LogicalSize::new(800.0, 600.0);
    state
}

fn laid_out(around: Around, content: &str) -> (LayoutWindow, usize) {
    let page = page(around, content);
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    lw.current_window_state = window_state();
    // A caret that glides is at another place in every list.
    lw.set_system_animations(false);
    lw.layout_and_generate_display_list(
        page.dom,
        &window_state(),
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut Some(Vec::new()),
    )
    .expect("the page lays out");
    (lw, page.ifc_root)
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

fn start_editing(lw: &mut LayoutWindow, ifc_root: usize, at: u32) {
    lw.focus_manager.set_focused_node(Some(DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(ifc_root))),
    }));
    assert!(
        lw.start_editing_at(cursor(at), DomId::ROOT_ID, NodeId::new(ifc_root), 0),
        "premise: an editing session opens in the field"
    );
    // The list a shell makes when the focus moves.
    lw.regenerate_display_list_for_dom(DomId::ROOT_ID);
}

fn items_of(lw: &LayoutWindow) -> Vec<String> {
    lw.get_layout_result(&DomId::ROOT_ID)
        .expect("layout result")
        .display_list
        .items
        .iter()
        .map(|item| format!("{item:?}"))
        .collect()
}

/// The list as it stands after a step, and the list a build of the whole page makes from the same layout (which is left in
/// place: it is the reference).
fn the_list_and_the_list_of_a_full_build(lw: &mut LayoutWindow) -> (Vec<String>, Vec<String>) {
    let as_left = items_of(lw);
    lw.regenerate_display_list_for_dom(DomId::ROOT_ID);
    (as_left, items_of(lw))
}

fn assert_the_same_list(as_left: &[String], full: &[String], what: &str) {
    assert_eq!(as_left.len(), full.len(), "{what}: the lists hold as many items");
    for (index, (left, right)) in as_left.iter().zip(full.iter()).enumerate() {
        assert_eq!(
            left, right,
            "{what}: item {index} of the list the step left is not the one a build of the whole page makes"
        );
    }
}

/// `(runs copied, runs painted)` by the patched builds of the window so far.
fn patch_counters(lw: &LayoutWindow) -> (usize, usize) {
    let counters = lw.display_list_patch_counters();
    (counters.cached_runs_copied, counters.runs_painted_by_patched_builds)
}

fn type_a_character(lw: &mut LayoutWindow, text: &str) {
    let _ = lw.record_text_input(text);
    let _ = lw.apply_text_changeset();
}

fn compose(lw: &mut LayoutWindow, ifc_root: usize, text: &str) {
    lw.text_edit_manager.set_preedit(text.to_string(), -1, -1);
    lw.apply_preedit_to_text_cache(DomId::ROOT_ID, NodeId::new(ifc_root));
}

fn end_composition(lw: &mut LayoutWindow, ifc_root: usize) {
    lw.text_edit_manager.clear_preedit();
    lw.apply_preedit_to_text_cache(DomId::ROOT_ID, NodeId::new(ifc_root));
}

/// A typed character paints its paragraph and visits no other box, not even to copy it: around plain blocks, and with a
/// scroll container around it (its bars are painted too) and a box on its line (painted with the line).
///
/// Mutation: `patch_texts` answers `false`: the 29 paragraphs around the editor are visited and copied.
#[test]
fn a_typed_character_touches_no_other_box() {
    for (around, most, name) in [
        (Around::Paragraphs, 1, "plain blocks"),
        (Around::ScrollContainerAndInlineBox, 2, "a scroll container and an inline box"),
    ] {
        let (mut lw, ifc_root) = laid_out(around, "hello");
        start_editing(&mut lw, ifc_root, 0);
        let (copied_before, painted_before) = patch_counters(&lw);

        type_a_character(&mut lw, "x");

        let (copied, painted) = patch_counters(&lw);
        assert_eq!(copied - copied_before, 0, "{name}: no run of another box is copied");
        assert!((1..=most).contains(&(painted - painted_before)), "{name}: {} painted", painted - painted_before);
    }
}

/// What a step of typing leaves is what a build of the whole page makes: at the start, in the middle and at the end of the
/// text, around plain blocks and around a scroll container with an inline box on the line.
#[test]
fn the_list_a_typed_character_leaves_is_the_list_of_a_full_build() {
    for (around, name) in [
        (Around::Paragraphs, "plain blocks"),
        (Around::ScrollContainerAndInlineBox, "a scroll container and an inline box"),
    ] {
        for at in [0_u32, 3, 4] {
            let (mut lw, ifc_root) = laid_out(around, "hello");
            start_editing(&mut lw, ifc_root, at);
            type_a_character(&mut lw, "x");
            let (as_left, full) = the_list_and_the_list_of_a_full_build(&mut lw);
            assert_the_same_list(&as_left, &full, &format!("typing at byte {at} around {name}"));
        }
    }
}

/// A step of a composition and the end of it leave the list a build of the whole page makes.
#[test]
fn the_list_a_composition_leaves_is_the_list_of_a_full_build() {
    for (around, name) in [
        (Around::Paragraphs, "plain blocks"),
        (Around::ScrollContainerAndInlineBox, "a scroll container and an inline box"),
    ] {
        let (mut lw, ifc_root) = laid_out(around, "hello");
        start_editing(&mut lw, ifc_root, 0);
        compose(&mut lw, ifc_root, "ka");
        compose(&mut lw, ifc_root, "kai");
        compose(&mut lw, ifc_root, "kaiw");
        let (as_left, full) = the_list_and_the_list_of_a_full_build(&mut lw);
        assert_the_same_list(&as_left, &full, &format!("a composing step around {name}"));

        end_composition(&mut lw, ifc_root);
        let (as_left, full) = the_list_and_the_list_of_a_full_build(&mut lw);
        assert_the_same_list(&as_left, &full, &format!("the end of a composition around {name}"));
    }
}

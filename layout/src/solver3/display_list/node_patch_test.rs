//! What a typed letter costs, counted: it paints the text it is in and nothing of the page around it, however long
//! the page is. And the list it is painted into is the list a build of the whole page makes (`AZ_PATCH_VERIFY`,
//! which these windows turn on), whatever is typed, deleted and selected in whatever order.

use azul_core::{
    dom::{Dom, DomId, DomNodeId, IdOrClass, NodeId},
    events::{SelectionDirection as Go, SelectionMode as Mode, SelectionOp, SelectionStep as Step},
    geom::LogicalSize,
    resources::RendererResources,
    selection::{CursorAffinity, GraphemeClusterId, TextCursor},
    styled_dom::{NodeHierarchyItemId, StyledDom},
};
use rust_fontconfig::FcFontCache;

use crate::{callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState};

const CSS: &str = "* { margin: 0; padding: 0; } body { font-size: 14px; width: 800px; height: 600px; display: flex; \
     flex-direction: column; } .bar { height: 30px; } .page { flex-grow: 1; overflow-y: auto; min-height: 0px; } \
     .edit { padding: 8px; width: 500px; } .field { width: 90px; border: 1px solid #888; } \
     .value { overflow-x: auto; white-space: pre; }";

fn state() -> FullWindowState {
    let mut state = FullWindowState::default();
    state.size.dimensions = LogicalSize::new(800.0, 600.0);
    state
}

fn boxed(class: &str, children: Vec<Dom>) -> Dom {
    let ids: azul_core::dom::IdOrClassVec = vec![IdOrClass::Class(class.to_string().into())].into();
    let mut dom = Dom::create_div().with_ids_and_classes(ids);
    for child in children {
        dom.add_child(child);
    }
    dom
}

fn text(content: &str) -> Dom {
    Dom::create_text_do_not_use_without_block_level_wrapper(content)
}

/// `.bar`, then `.page > .edit` with `paragraphs` paragraphs, then a `.field`.
fn page(paragraphs: usize) -> LayoutWindow {
    let lines = (0..paragraphs).map(|i| boxed("line", vec![text(&format!("paragraph {i} of a page"))])).collect();
    let mut dom = Dom::create_body()
        .with_child(boxed("bar", vec![text("a bar above it")]))
        .with_child(boxed("page", vec![boxed("edit", lines).with_contenteditable(true)]))
        .with_child(boxed("field", vec![boxed("value", vec![text("a field")])]).with_contenteditable(true));
    let (css, _) = azul_css::parser2::new_from_str(CSS);
    let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a window");
    lw.current_window_state = state();
    // A caret that glides is at another place in every list.
    lw.set_system_animations(false);
    lay_out(&mut lw, StyledDom::create(&mut dom, css));
    lw
}

fn lay_out(lw: &mut LayoutWindow, page: StyledDom) {
    lw.layout_and_generate_display_list(
        page,
        &state(),
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut Some(Vec::new()),
    )
    .expect("a layout pass");
}

fn nodes(lw: &LayoutWindow, class: &str) -> Vec<NodeId> {
    let nodes = lw.layout_results[&DomId::ROOT_ID].styled_dom.node_data.as_container();
    (0..nodes.len())
        .map(NodeId::new)
        .filter(|n| nodes[*n].get_ids_and_classes().iter().any(|c| c.as_class() == Some(class)))
        .collect()
}

fn dom_node(node: NodeId) -> DomNodeId {
    DomNodeId { dom: DomId::ROOT_ID, node: NodeHierarchyItemId::from_crate_internal(Some(node)) }
}

/// The caret behind the third letter of `block`, in the editing host `host`; the list shows it.
fn place_the_caret(lw: &mut LayoutWindow, host: NodeId, block: NodeId) {
    lw.focus_manager.set_focused_node(Some(dom_node(host)));
    let at = TextCursor {
        cluster_id: GraphemeClusterId { source_run: 0, start_byte_in_run: 2 },
        affinity: CursorAffinity::Trailing,
    };
    assert!(lw.start_editing_at(at, DomId::ROOT_ID, block), "premise: a caret in the text");
    lw.regenerate_display_list_for_dom(DomId::ROOT_ID);
}

/// The pass an edit asks for, as a shell runs it.
fn lay_out_if_owed(lw: &mut LayoutWindow) -> bool {
    let owed = lw.content_overlay.any_text_needs_ancestor_relayout();
    if owed {
        let shown = lw.layout_results.remove(&DomId::ROOT_ID).map(|shown| shown.styled_dom).expect("a page");
        lay_out(lw, shown);
    }
    owed
}

fn types(lw: &mut LayoutWindow, content: &str) {
    assert!(!lw.process_text_input(content).is_empty(), "premise: the text goes to the field");
    assert!(lw.apply_pending_text_and_reveal().landed(), "premise: {content:?} is typed");
}

/// Types fifty letters in the middle of a page and in a field below it; answers what they cost together: the lists
/// built, the lists patched, the paint calls, the layout passes.
fn cost_of_fifty_letters(paragraphs: usize) -> (u32, u32, usize, u32) {
    let mut lw = page(paragraphs);
    let mut cost = (0, 0, 0, 0);
    let (edit, lines) = (nodes(&lw, "edit")[0], nodes(&lw, "line"));
    let (field, value) = (nodes(&lw, "field")[0], nodes(&lw, "value")[0]);
    for (host, block) in [(edit, lines[paragraphs / 2]), (field, value)] {
        place_the_caret(&mut lw, host, block);
        // (The first letter that does not fit shows the bar of the field, which is a build.)
        for letter in 0..10 {
            types(&mut lw, if letter % 5 == 4 { " " } else { "w" });
            let _ = lay_out_if_owed(&mut lw);
        }
        lw.frame_report.reset_counters();
        let painted = lw.display_list_patch_counters().runs_painted_by_patched_builds;
        for letter in 0..25 {
            types(&mut lw, if letter % 6 == 5 { " " } else { "e" });
            assert!(!lay_out_if_owed(&mut lw), "letter {letter} of {block:?} lays the page out");
        }
        cost.0 += lw.frame_report.dl_rebuilds;
        cost.1 += lw.frame_report.dl_node_patches;
        cost.2 += lw.display_list_patch_counters().runs_painted_by_patched_builds - painted;
        cost.3 += lw.frame_report.layout_passes;
    }
    cost
}

/// A letter costs what changed, not what is on the page.
#[test]
fn a_letter_paints_its_own_text_and_nothing_else() {
    // (Both are longer than the window: the page has its bar.)
    let (short, long) = (cost_of_fifty_letters(60), cost_of_fifty_letters(600));
    let (built, patched, painted, laid_out) = long;
    assert_eq!((built, laid_out), (0, 0), "no list built, no page laid out: {long:?}");
    assert_eq!(patched, 50, "one patch for each letter: {long:?}");
    // The text it is in, and the bars of the page and of the field.
    assert!(painted <= 50 * 3, "paint calls of fifty letters: {long:?}");
    assert_eq!(short, long, "a page ten times as long costs the same");
}

/// Two hundred edits in an order nobody chose: after each the list is the one a build makes (the window checks it).
#[test]
fn whatever_is_edited_the_list_is_the_one_a_build_makes() {
    for seed in [1_u64, 2, 3] {
        let mut lw = page(12);
        lw.settings.window.patch_verify = true;
        let (edit, lines) = (nodes(&lw, "edit")[0], nodes(&lw, "line"));
        let (field, value) = (nodes(&lw, "field")[0], nodes(&lw, "value")[0]);
        place_the_caret(&mut lw, edit, lines[3]);
        let mut host = edit;
        let mut random = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        for step in 0..200 {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            let op = match random % 16 {
                0..=5 => {
                    types(&mut lw, ["a", "W", "i", "é", "漢", "ab c"][(random >> 8) as usize % 6]);
                    None
                }
                6 | 7 => {
                    types(&mut lw, " ");
                    None
                }
                // (Behind a letter just typed: a deletion at the edge of a paragraph is the app's to make.)
                8 | 9 => {
                    types(&mut lw, "zz");
                    let _ = lay_out_if_owed(&mut lw);
                    Some((Go::Backward, Step::Character, Mode::Delete))
                }
                10 => {
                    types(&mut lw, " two words");
                    let _ = lay_out_if_owed(&mut lw);
                    Some((Go::Backward, Step::Word, Mode::Delete))
                }
                11 => Some((Go::Forward, Step::VisualLine, Mode::Move)),
                12 => {
                    types(&mut lw, "zz");
                    let _ = lay_out_if_owed(&mut lw);
                    Some((Go::Backward, Step::Character, Mode::Extend))
                }
                13 => Some((Go::Backward, Step::VisualLine, Mode::Move)),
                14 => Some((Go::Backward, Step::Line, Mode::Move)),
                _ => {
                    let block = if host == edit { value } else { lines[(random >> 16) as usize % lines.len()] };
                    host = if host == edit { field } else { edit };
                    place_the_caret(&mut lw, host, block);
                    None
                }
            };
            if let Some((go, by, mode)) = op {
                let _ = lw.apply_selection_op(dom_node(host), &SelectionOp::new(go, by, mode));
            }
            let _ = lay_out_if_owed(&mut lw);
            let shown = &lw.layout_results[&DomId::ROOT_ID].display_list;
            assert_eq!(shown.items.len(), shown.layout_node_mapping.len(), "seed {seed}, step {step}");
        }
        assert!(lw.frame_report.dl_node_patches > 100, "seed {seed}: most edits were patched: {}", lw.frame_report.dl_node_patches);
    }
}

/// Colours of the pointer on a box of the line, on the line and on the editor: what is painted anew is bound to the
/// keys a build binds it to (the window compares every table of the list, not the items alone).
#[test]
fn what_is_painted_anew_is_bound_as_a_build_binds_it() {
    let line = boxed("line", vec![text("some words "), boxed("mark", vec![text("!")]), text(" and more")]);
    let mut dom = Dom::create_body().with_child(boxed("edit", vec![line]).with_contenteditable(true));
    let css = format!(
        "{CSS} .mark {{ display: inline-block; width: 20px; height: 12px; background: #00ff00; }} \
         .mark:hover, .line:hover, .edit:hover {{ background: #ff0000; }}"
    );
    let (css, _) = azul_css::parser2::new_from_str(&css);
    let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a window");
    lw.current_window_state = state();
    lw.set_system_animations(false);
    lw.settings.window.patch_verify = true;
    lay_out(&mut lw, StyledDom::create(&mut dom, css));
    let bound = lw.layout_results[&DomId::ROOT_ID].display_list.color_bindings.iter().flatten().count();
    assert!(bound > 0, "premise: the list binds colours of the pointer");
    let (edit, line) = (nodes(&lw, "edit")[0], nodes(&lw, "line")[0]);
    place_the_caret(&mut lw, edit, line);
    let before = lw.frame_report.dl_node_patches;
    for step in 0..3 {
        // The pointer comes and goes between the letters: a colour changes by its key, and the list stays the one a
        // letter is painted into.
        let (entered_nodes, left_nodes) = if step % 2 == 0 { (vec![line], Vec::new()) } else { (Vec::new(), vec![line]) };
        let change = azul_core::styled_dom::HoverChange { left_nodes, entered_nodes };
        let built = lw.frame_report.dl_rebuilds;
        let _ = lw.restyle_hovered([(DomId::ROOT_ID, change)].into());
        types(&mut lw, "x");
        assert_eq!(lw.frame_report.dl_rebuilds, built, "step {step}: a letter after the pointer moved builds no list");
        let _ = lay_out_if_owed(&mut lw);
        let _ = lw.apply_selection_op(dom_node(edit), &SelectionOp::new(Go::Forward, Step::Character, Mode::Move));
    }
    assert!(lw.frame_report.dl_node_patches > before, "premise: the steps patched the list");
}

/// A box on the line that cuts what is in it has a clip around its letters, which no piece of the list holds: such a
/// line is built with its list, and the list is right (the window compares it with a whole build).
#[test]
fn a_box_that_cuts_its_letters_is_built_with_its_list() {
    let line = boxed("line", vec![text("some words "), boxed("mark", vec![text("a long word")]), text(" and more")]);
    let mut dom = Dom::create_body().with_child(boxed("edit", vec![line]).with_contenteditable(true));
    let css = format!("{CSS} .mark {{ display: inline-block; width: 20px; height: 12px; overflow: hidden; }}");
    let (css, _) = azul_css::parser2::new_from_str(&css);
    let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a window");
    lw.current_window_state = state();
    lw.set_system_animations(false);
    lw.settings.window.patch_verify = true;
    lay_out(&mut lw, StyledDom::create(&mut dom, css));
    let (edit, line) = (nodes(&lw, "edit")[0], nodes(&lw, "line")[0]);
    place_the_caret(&mut lw, edit, line);
    for letter in ["x", "W", " "] {
        let built = lw.frame_report.dl_rebuilds;
        types(&mut lw, letter);
        assert!(lw.frame_report.dl_rebuilds > built, "{letter:?}: the clip moves with the line");
        let _ = lay_out_if_owed(&mut lw);
    }
}

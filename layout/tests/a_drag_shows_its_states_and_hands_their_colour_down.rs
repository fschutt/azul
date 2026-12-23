//! `:dragging` and `:drag-over` are shown as `:hover` is: the look of the node itself, the nodes a rule with the state left of
//! its subject is about, and what the children inherit. The states were written into the node and nothing under it cascaded: the
//! words of a dragged row kept their colour, and without such a rule not even the node's own look was painted.

use azul_core::{
    dom::{Dom, DomId, DomNodeId, IdOrClass, NodeId},
    drag::{DragContext, DragData},
    events::ProcessEventResult,
    geom::{LogicalPosition, LogicalSize},
    resources::RendererResources,
    styled_dom::{DragPseudoClass, NodeHierarchyItemId, StyledDom},
};
use azul_css::props::basic::ColorU;
use azul_layout::{
    callbacks::ExternalSystemCallbacks, solver3::display_list::DisplayListItem, window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

/// body (0) > [row (1) > text (2), zone (3) > text (4)].
const ROW: NodeId = NodeId::new(1);
const ZONE: NodeId = NodeId::new(3);

const BLACK: ColorU = ColorU { r: 0, g: 0, b: 0, a: 255 };
const RED: ColorU = ColorU { r: 255, g: 0, b: 0, a: 255 };
const BLUE: ColorU = ColorU { r: 0, g: 0, b: 255, a: 255 };

const SHEET: &str = "* { margin: 0px; padding: 0px; } body { color: #000000; font-size: 14px; } \
                     .row, .zone { height: 20px; }";

fn page(rules: &str) -> LayoutWindow {
    let boxed = |class: &str, text: &str| {
        let class: azul_core::dom::IdOrClassVec = vec![IdOrClass::Class(class.into())].into();
        Dom::create_div()
            .with_ids_and_classes(class)
            .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(text))
    };
    let mut dom = Dom::create_body().with_child(boxed("row", "a row")).with_child(boxed("zone", "a zone"));
    let (css, _) = azul_css::parser2::new_from_str(&format!("{SHEET} {rules}"));
    let styled_dom = StyledDom::create(&mut dom, css);
    let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a layout window");
    let mut window_state = FullWindowState::default();
    window_state.size.dimensions = LogicalSize::new(400.0, 300.0);
    lw.current_window_state = window_state.clone();
    lw.layout_and_generate_display_list(
        styled_dom,
        &window_state,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the page lays out");
    lw
}

/// The colours of the painted words, the row's before the zone's.
fn painted(lw: &LayoutWindow) -> Vec<ColorU> {
    lw.layout_results[&DomId::ROOT_ID]
        .display_list
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayListItem::Text { color, .. } => Some(*color),
            _ => None,
        })
        .collect()
}

fn background(lw: &LayoutWindow, node: NodeId) -> ColorU {
    let styled_dom = &lw.layout_results[&DomId::ROOT_ID].styled_dom;
    let state = styled_dom.styled_nodes.as_container()[node].styled_node_state;
    azul_layout::solver3::getters::get_background_color(styled_dom, node, &state)
}

#[test]
fn the_words_of_a_dragged_row_and_of_its_drop_target_take_the_colour_of_the_state() {
    let mut lw = page(".row:dragging { color: #ff0000; } .zone:drag-over { color: #0000ff; }");
    assert_eq!(painted(&lw), [BLACK, BLACK], "at rest");

    let shown = lw.change_drag_state(DomId::ROOT_ID, ROW, DragPseudoClass::Dragging, true);
    assert_eq!(shown, ProcessEventResult::ShouldReRenderCurrentWindow, "a colour asks for no layout");
    assert_eq!(painted(&lw), [RED, BLACK], "the row is dragged");

    let _shown = lw.change_drag_state(DomId::ROOT_ID, ZONE, DragPseudoClass::DragOver, true);
    assert_eq!(painted(&lw), [RED, BLUE], "over the zone");

    let _shown = lw.change_drag_state(DomId::ROOT_ID, ZONE, DragPseudoClass::DragOver, false);
    let _shown = lw.change_drag_state(DomId::ROOT_ID, ROW, DragPseudoClass::Dragging, false);
    assert_eq!(painted(&lw), [BLACK, BLACK], "and the colours go with the states");
}

#[test]
fn a_drop_target_paints_its_own_look() {
    let mut lw = page(".zone { background: #ffffff; } .zone:drag-over { background: #ff0000; }");
    let at_rest = lw.frame_report.clone();
    let _shown = lw.change_drag_state(DomId::ROOT_ID, ZONE, DragPseudoClass::DragOver, true);
    assert_eq!(background(&lw, ZONE), RED);
    assert!(
        lw.frame_report.dl_rebuilds > at_rest.dl_rebuilds || lw.frame_report.dl_node_patches > at_rest.dl_node_patches,
        "the list shows it: built again, or the zone's run painted into it"
    );
}

#[test]
fn a_rule_with_the_state_left_of_its_subject_is_cascaded_there_and_back() {
    let mut lw = page(".row { background: #0000ff; } .row:dragging + .zone { background: #ff0000; }");
    let at_rest = background(&lw, ZONE);
    let _shown = lw.change_drag_state(DomId::ROOT_ID, ROW, DragPseudoClass::Dragging, true);
    assert_eq!(background(&lw, ZONE), RED);
    let _shown = lw.change_drag_state(DomId::ROOT_ID, ROW, DragPseudoClass::Dragging, false);
    assert_eq!(background(&lw, ZONE), at_rest);
}

#[test]
fn a_state_that_moves_a_box_asks_for_a_layout() {
    let mut lw = page(".zone:drag-over { height: 40px; }");
    assert_eq!(
        lw.change_drag_state(DomId::ROOT_ID, ZONE, DragPseudoClass::DragOver, true),
        ProcessEventResult::ShouldIncrementalRelayout
    );
}

#[test]
fn a_node_that_is_not_there_changes_nothing() {
    let mut lw = page("");
    assert_eq!(
        lw.change_drag_state(DomId::ROOT_ID, NodeId::new(99), DragPseudoClass::Dragging, true),
        ProcessEventResult::DoNothing
    );
}

#[test]
fn the_end_of_a_drag_takes_both_states_and_the_drag() {
    let mut lw = page(".row:dragging { color: #ff0000; } .zone:drag-over { color: #0000ff; }");
    lw.gesture_drag_manager.active_drag = Some(DragContext::node_drag(
        DomId::ROOT_ID,
        ROW,
        LogicalPosition::new(10.0, 10.0),
        DragData::default(),
        1,
    ));
    let _shown = lw.raise_dragging_state();
    let _shown = lw.change_drag_state(DomId::ROOT_ID, ZONE, DragPseudoClass::DragOver, true);
    let drag = lw
        .gesture_drag_manager
        .get_drag_context_mut()
        .and_then(DragContext::as_node_drag_mut)
        .expect("a node is dragged");
    drag.current_drop_target = Some(DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(ZONE)),
    })
    .into();
    assert_eq!(painted(&lw), [RED, BLUE], "the row is over the zone");

    let _shown = lw.end_drag();
    assert_eq!(painted(&lw), [BLACK, BLACK]);
    assert!(!lw.gesture_drag_manager.is_dragging());
}

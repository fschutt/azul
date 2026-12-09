//! A popup that opens after the first layout is laid out by the passes that follow its opening (E78).
//!
//! QA's run 46970788738 (Android, AzMaps): the layers popover opened and stayed open - its box computed, the overlay shown -
//! and none of its nodes ever got a layout rect: three passes, each answering "the kept layout stands", then `hit the lifecycle
//! cap: 3 FULL relayouts without converging`. A window with ONE surface shows a popup as an overlay the layout of the root lays
//! out at the box the transient manager places AFTER the pass that opened it (`LayoutWindow::transient_overlays_changed`): the
//! pass that follows has to lay the overlay out although the DOM reads alike. The pre-cascade skip refused it; the exit after
//! the styling ("the styled DOM read alike: the kept layout stands") did not, and the cheap exits of E78 (a context that moved
//! in what nothing reads no longer sends a rebuild down the full path) made it the exit of that pass.
//!
//! The page is a phone's (412 x 915), the popover hangs off a row of it, the app opens it the way a widget does
//! (`set_transient_window_open`: the DOM is unchanged), with and without the bars a phone has.

use super::*;
use azul_core::{
    dom::{DomId, DomNodeId, IdOrClass, NodeData, NodeId, NodeType},
    geom::LogicalRect,
    styled_dom::NodeHierarchyItemId,
    transient::{TransientAnchor, TransientDismiss, TransientWindowConfig},
};
use azul_layout::transient::WindowPresentation;

fn class(name: &str) -> azul_core::dom::IdOrClassVec {
    vec![IdOrClass::Class(name.into())].into()
}

/// `body > [div.top (100 px), div.row (40 px, 120 wide) > popover (closed, below its row) > div.panel (200 x 150), div.page]`.
extern "C" fn page_with_a_popover(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let popover = Dom::create_from_data(NodeData::create_node(NodeType::TransientWindow(
        TransientWindowConfig::closed()
            .with_anchor(TransientAnchor::Bottom)
            .with_dismiss(TransientDismiss::Outside),
    )))
    .with_child(Dom::create_div().with_ids_and_classes(class("panel")).with_css("width: 200px; height: 150px;"));
    Dom::create_body()
        .with_css("margin: 0;")
        .with_child(Dom::create_div().with_ids_and_classes(class("top")).with_css("height: 100px;"))
        .with_child(
            Dom::create_div()
                .with_ids_and_classes(class("row"))
                .with_css("height: 40px; width: 120px; margin-left: 20px;")
                .with_child(popover),
        )
        .with_child(Dom::create_div().with_ids_and_classes(class("page")).with_css("height: 600px;"))
}

/// The page laid out and settled in a window with one surface, under the bars of a phone when `bars` (the first layout
/// knows them, as on Android since the window's first insets are read at the surface).
fn settled_phone(bars: bool) -> HeadlessWindow {
    use azul_css::{
        props::basic::pixel::{OptionPixelValue, PixelValue},
        system::SafeAreaInsets,
    };

    let state = Arc::new(RefCell::new(RefAny::new(0_u32)));
    let mut window = make_window_sized(&state, page_with_a_popover, 412.0, 915.0);
    {
        let lw = window.common.layout_window.as_mut().expect("a layout window");
        lw.transient_windows
            .set_shell_presentation(WindowPresentation::OneSurface);
        if bars {
            lw.safe_area_insets = SafeAreaInsets {
                top: OptionPixelValue::Some(PixelValue::px(48.0)),
                bottom: OptionPixelValue::Some(PixelValue::px(42.0)),
                ..SafeAreaInsets::default()
            };
        }
    }
    window.regenerate_layout().expect("the first layout");
    window.regenerate_layout().expect("settle");
    let _ = window.common.take_regeneration();
    window
}

fn node_where(window: &HeadlessWindow, matches: impl Fn(&NodeData) -> bool) -> NodeId {
    let lw = window.common.layout_window.as_ref().expect("a layout window");
    let nodes = lw.layout_results[&DomId::ROOT_ID].styled_dom.node_data.as_container();
    (0..nodes.len())
        .map(NodeId::new)
        .find(|n| matches(&nodes[*n]))
        .expect("the node")
}

fn popover_node(window: &HeadlessWindow) -> NodeId {
    node_where(window, |data| matches!(data.get_node_type(), NodeType::TransientWindow(_)))
}

fn panel_node(window: &HeadlessWindow) -> NodeId {
    node_where(window, |data| {
        data.get_ids_and_classes()
            .iter()
            .any(|c| matches!(c.as_class(), Some(name) if name == "panel"))
    })
}

fn rect_of(window: &HeadlessWindow, node: NodeId) -> Option<LogicalRect> {
    window
        .common
        .layout_window
        .as_ref()
        .and_then(|lw| {
            lw.get_node_rect_in_viewport(DomNodeId {
                dom: DomId::ROOT_ID,
                node: NodeHierarchyItemId::from_crate_internal(Some(node)),
            })
        })
}

/// Opens the popover as a widget's callback does, and runs the passes the shell runs for it (a pass, and another while the
/// overlays are not the ones the last pass laid out). Answers how many passes it took.
fn open_the_popover(window: &mut HeadlessWindow) -> usize {
    let node = popover_node(window);
    {
        let lw = window.common.layout_window.as_mut().expect("a layout window");
        assert!(lw.transient_windows.set_forced_open(node, true), "the popover opens");
    }
    let mut passes = 0;
    while passes < 6 {
        window.regenerate_layout().expect("a pass");
        passes += 1;
        let lw = window.common.layout_window.as_ref().expect("a layout window");
        if !lw.transient_overlays_changed() {
            break;
        }
    }
    passes
}

/// Opens the popover of a settled phone, with or without its bars, and holds that the passes that follow lay it out.
fn check_a_popover_opened_after_the_first_layout(bars: bool) {
    let mut window = settled_phone(bars);
    let popover = popover_node(&window);
    let panel = panel_node(&window);
    assert!(rect_of(&window, popover).is_none(), "premise: closed, nothing to lay out");

    let passes = open_the_popover(&mut window);

    let lw = window.common.layout_window.as_ref().expect("a layout window");
    assert!(
        !lw.transient_overlays_changed(),
        "the overlays are the ones the last pass laid out, after {passes} passes (a pass that kept the layout leaves them pending)"
    );
    assert!(passes <= 3, "the passes after the opening converge: {passes}");
    let shown = rect_of(&window, popover).expect("the popover has a layout rect");
    let content = rect_of(&window, panel).expect("so has the node inside it");
    assert!(shown.size.width > 0.0 && shown.size.height > 0.0, "the popover has a size: {shown:?}");
    assert!(
        (content.size.width - 200.0).abs() < 0.5 && (content.size.height - 150.0).abs() < 0.5,
        "the panel in it is the panel the app built (200 x 150): {content:?}"
    );
}

/// Without bars: the window's context is the one of the first layout.
#[test]
fn a_popover_opened_after_the_first_layout_is_laid_out() {
    check_a_popover_opened_after_the_first_layout(false);
}

/// Under the bars of a phone (Android: the first layout knows them): the same.
///
/// Mutation: the exit that keeps the layout of a DOM that reads alike (`regenerate_layout`, step 3.7) takes the pass whatever
/// the overlays say: the popover keeps its box and none of its nodes a rect, and the passes never converge.
#[test]
fn a_popover_opened_after_the_first_layout_is_laid_out_under_the_bars_of_a_phone() {
    check_a_popover_opened_after_the_first_layout(true);
}

/// The same popover closed again leaves the layout as it was: the overlay goes, the page stands.
#[test]
fn a_popover_closed_again_is_not_laid_out() {
    let mut window = settled_phone(true);
    let _ = open_the_popover(&mut window);
    let popover = popover_node(&window);
    assert!(rect_of(&window, popover).is_some(), "premise: shown");

    {
        let lw = window.common.layout_window.as_mut().expect("a layout window");
        assert!(lw.transient_windows.set_forced_open(popover, false), "the popover closes");
    }
    let mut passes = 0;
    while passes < 6 {
        window.regenerate_layout().expect("a pass");
        passes += 1;
        if !window
            .common
            .layout_window
            .as_ref()
            .expect("a layout window")
            .transient_overlays_changed()
        {
            break;
        }
    }

    assert!(passes <= 3, "the passes after the closing converge: {passes}");
    assert!(rect_of(&window, popover).is_none(), "the closed popover has no layout rect again");
}

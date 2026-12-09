//! A list in a popup stays as tall as its own cap.
//!
//! The command bar's popup is a `<transient-window>` with NO style of its own. Its one child is the list: a column with a `max-height`
//! and `overflow-y: auto`, as wide as it asks for, with a row for every command. The window of the popup is measured at the content's
//! size. The list is capped by its own `max-height`, whatever room the screen has, and the rows beyond the cap scroll inside it. A popup
//! that took the room of the screen instead would cover the page it drops from.
//!
//! The room is the screen's work area where the shell knows the screens, and a height that is not a number where it does not (Wayland).
//! Both are measured here.

use azul_core::{
    dom::{Dom, DomId, DomNodeId, NodeData, NodeId, NodeType},
    geom::{LogicalSize, OptionLogicalSize},
    resources::RendererResources,
    styled_dom::{NodeHierarchyItemId, StyledDom},
    transient::{extract_subtree_as_dom, fit_root_to, TransientAnchor, TransientWindowConfig},
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    transient::transient_dom_id,
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

/// The window of the app, the way the site's AzDrive picture has it.
const WINDOW: LogicalSize = LogicalSize { width: 1100.0, height: 760.0 };

/// A screen's work area less its margins: the room a popup may take where the shell knows the screens.
const SCREEN_ROOM: LogicalSize = LogicalSize { width: 1424.0, height: 860.0 };

/// The room of a shell that does not know the screens: the window's width and a height that is no number.
const NO_SCREEN_ROOM: LogicalSize = LogicalSize { width: 1100.0, height: f32::INFINITY };

/// The bar's box, as the kit builds it (`command_bar.rs`): the anchor of the popup.
const BAR: &str = "position: relative; display: flex; flex-direction: column; flex-grow: 1; min-width: 0px;";

/// The list, as the kit builds it, less the colors: a cap of nine desktop rows and a scroll inside it.
const LIST: &str = "display: flex; flex-direction: column; width: 520px; max-width: 100%; max-height: 260px; overflow-y: auto; \
                    box-sizing: border-box; padding: 4px 0px; border: 1px solid #888888; border-radius: 8px;";

/// A row of the list: 28 px at the least, the icon, the name, the title.
const ROW: &str = "display: flex; flex-direction: row; align-items: center; min-height: 28px; padding: 0px 12px; box-sizing: border-box; \
                   cursor: default; font-size: 13px;";

/// `body > band > bar > [field row, transient-window > list > rows x row]`: the bar stands in a band under the tab strip, as it does in
/// the Home tab of an app.
fn page(rows: usize) -> Dom {
    let config = TransientWindowConfig::opened().with_anchor(TransientAnchor::Bottom);
    let mut list = Dom::create_div().with_css(LIST);
    for _ in 0..rows {
        list = list.with_child(
            Dom::create_div()
                .with_css(ROW)
                .with_child(Dom::create_div().with_css("flex-grow: 0; flex-shrink: 0; width: 18px; height: 18px; margin-right: 10px;"))
                .with_child(Dom::create_div().with_css("flex-grow: 1; min-width: 0px; height: 16px;")),
        );
    }
    let popup = Dom::create_from_data(NodeData::create_node(NodeType::TransientWindow(config))).with_child(list);
    let bar = Dom::create_div()
        .with_css(BAR)
        .with_child(Dom::create_div().with_css("display: flex; flex-direction: row; align-items: center; min-height: 30px;"))
        .with_child(popup);
    Dom::create_body().with_css("margin: 0;").with_child(
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; flex-shrink: 0; height: 106px; padding: 4px 8px; box-sizing: border-box;")
            .with_child(bar),
    )
}

fn lay_out(mut dom: Dom, size: LogicalSize) -> LayoutWindow {
    let styled = StyledDom::create(&mut dom, azul_css::css::Css::empty());
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    let mut ws = FullWindowState::default();
    ws.size.dimensions = size;
    lw.current_window_state = ws.clone();
    lw.layout_and_generate_display_list(
        styled,
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut Some(Vec::new()),
    )
    .unwrap();
    lw
}

fn popup_node(lw: &LayoutWindow) -> NodeId {
    let nodes = lw.layout_results[&DomId::ROOT_ID].styled_dom.node_data.as_container();
    (0..nodes.len())
        .map(NodeId::new)
        .find(|n| matches!(nodes[*n].get_node_type(), NodeType::TransientWindow(_)))
        .expect("the popup node")
}

/// The size the popup's window comes up at.
fn measured(rows: usize, room: LogicalSize) -> LogicalSize {
    let lw = lay_out(page(rows), WINDOW);
    let node = popup_node(&lw);
    let ws = lw.current_window_state.clone();
    lw.layout_transient_content(node, transient_dom_id(0), OptionLogicalSize::None, &ws, room).expect("the popup measures")
}

/// The popup's content laid out in its own window of `size`, the way the window does it: the root's box and the first child's (the list).
fn in_its_window(rows: usize, size: LogicalSize) -> (LogicalSize, LogicalSize) {
    let parent = lay_out(page(rows), WINDOW);
    let node = popup_node(&parent);
    let mut content = extract_subtree_as_dom(&parent.layout_results[&DomId::ROOT_ID].styled_dom, node).expect("extracts");
    fit_root_to(&mut content, size);
    let lw = lay_out(content, size);
    let rect = |n: usize| {
        lw.get_node_layout_rect(DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(n))),
        })
        .expect("laid out")
        .size
    };
    (rect(0), rect(1))
}

#[test]
fn a_list_of_thirty_rows_comes_up_at_its_cap_where_the_screen_is_known() {
    let size = measured(30, SCREEN_ROOM);
    assert!((size.height - 260.0).abs() <= 1.0, "nine rows of 28 px and the padding, not the screen's {}: {size:?}", SCREEN_ROOM.height);
    assert!(size.width <= 520.5 && size.width >= 300.0, "{size:?}");
}

#[test]
fn a_list_of_thirty_rows_comes_up_at_its_cap_where_the_screen_is_not_known() {
    let size = measured(30, NO_SCREEN_ROOM);
    assert!((size.height - 260.0).abs() <= 1.0, "{size:?}");
    assert!(size.width <= 520.5 && size.width >= 300.0, "{size:?}");
}

#[test]
fn a_list_of_three_rows_comes_up_at_its_rows() {
    let size = measured(3, SCREEN_ROOM);
    // three rows of 28 px, the padding of 4 px at both ends and the border of 1 px
    assert!((size.height - 94.0).abs() <= 1.0, "{size:?}");
}

#[test]
fn in_its_own_window_the_list_is_as_tall_as_the_window_and_scrolls() {
    let size = measured(30, SCREEN_ROOM);
    let (root, list) = in_its_window(30, size);
    assert!((root.height - size.height).abs() <= 1.0, "the root is the window's height: {root:?} in {size:?}");
    assert!((list.height - 260.0).abs() <= 1.0, "the list keeps its cap in the window: {list:?}");
}

/// What a shell's `regenerate_layout` does: the page is laid out, the popups are reconciled, and while that asks for another pass, again.
#[cfg(feature = "widgets")]
fn shown(rows: usize, size: LogicalSize, one_surface: bool) -> LayoutWindow {
    use azul_layout::transient::WindowPresentation;

    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    if one_surface {
        lw.transient_windows.set_shell_presentation(WindowPresentation::OneSurface);
    }
    let mut ws = FullWindowState::default();
    ws.size.dimensions = size;
    lw.current_window_state = ws.clone();
    let mut dom = page(rows);
    let _ = lw.present_transient_windows(&mut dom, &ws);
    for _ in 0..4 {
        let styled = StyledDom::create(&mut dom.clone(), azul_css::css::Css::empty());
        lw.layout_and_generate_display_list(
            styled,
            &ws,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut Some(Vec::new()),
        )
        .unwrap();
        lw.reconcile_transients(&ws, &mut || Vec::new());
        if !lw.transient_overlays_changed() && !lw.transient_docks_changed() {
            return lw;
        }
    }
    panic!("the layout never settled");
}

/// A popup that is a window of its own has no box in the page, so a script that asks how tall it came up reads the size the engine measured.
#[cfg(feature = "widgets")]
#[test]
fn a_popup_that_is_a_window_lists_the_size_it_was_measured_at() {
    use azul_layout::transient_reconcile::PopupShown;

    let lw = shown(30, WINDOW, false);
    let popups = lw.open_popups();
    assert_eq!(popups.len(), 1, "{popups:?}");
    assert_eq!(popups[0].shown, PopupShown::Window);
    assert_eq!(popups[0].rect, None, "the window manager places a window");
    assert!((popups[0].content_size.height - 260.0).abs() <= 1.0, "{:?}", popups[0].content_size);
    // a drop-down is at least as wide as the control it drops out of (the engine's rule for a popup on the top or the bottom edge): the
    // list asks for 520 px and the bar is wider, so the window is as wide as the bar and no wider than the window it is in
    let width = popups[0].content_size.width;
    assert!(width >= 520.0 && width <= WINDOW.width + 0.5, "{:?}", popups[0].content_size);
}

/// An overlay's box is made from the measured size: both say the same height.
#[cfg(feature = "widgets")]
#[test]
fn an_overlay_lists_the_same_height_as_its_box() {
    use azul_layout::transient_reconcile::PopupShown;

    let lw = shown(30, LogicalSize { width: 412.0, height: 915.0 }, true);
    let popups = lw.open_popups();
    assert_eq!(popups.len(), 1, "{popups:?}");
    assert_eq!(popups[0].shown, PopupShown::Overlay);
    let rect = popups[0].rect.expect("an overlay has a box");
    assert!((rect.size.height - popups[0].content_size.height).abs() <= 1.0, "{rect:?} and {:?}", popups[0].content_size);
    // the list's cap, and a few pixels at most for what a window with one surface frames it in
    assert!((popups[0].content_size.height - 260.0).abs() <= 8.0, "{:?}", popups[0].content_size);
}

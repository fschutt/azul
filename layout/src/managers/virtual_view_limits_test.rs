//! The size limit of a virtual view: what a callback (or an app) may claim for its window of
//! rows and its document. A hostile `1e30` is held to the limit with one diagnostic; the
//! limit is the settings' to move.

use azul_core::{
    callbacks::{VirtualViewCallback, VirtualViewCallbackInfo, VirtualViewReturn},
    dom::{Dom, DomId, NodeId},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    refany::RefAny,
    resources::RendererResources,
    styled_dom::StyledDom,
};
use rust_fontconfig::FcFontCache;

use super::hold_rect;
use crate::{
    callbacks::ExternalSystemCallbacks,
    settings::window::DEFAULT_MAX_VIRTUAL_VIEW_EXTENT,
    window::LayoutWindow,
    window_state::FullWindowState,
};

fn rect(x: f32, y: f32, width: f32, height: f32) -> LogicalRect {
    LogicalRect::new(LogicalPosition::new(x, y), LogicalSize::new(width, height))
}

const LIMIT: u32 = DEFAULT_MAX_VIRTUAL_VIEW_EXTENT;

#[test]
fn a_rect_inside_the_limit_is_left_alone() {
    assert_eq!(hold_rect(rect(0.0, 0.0, 300.0, 2000.0), LIMIT), None);
    assert_eq!(hold_rect(rect(-40.0, 12.5, 0.0, 0.0), LIMIT), None);
    assert_eq!(
        hold_rect(rect(0.0, 0.0, LIMIT as f32, LIMIT as f32), LIMIT),
        None,
        "the limit itself is allowed"
    );
}

#[test]
fn a_hostile_rect_is_held_to_the_limit_on_every_side() {
    let max = LIMIT as f32;
    let held = hold_rect(rect(1e30, -1e30, 1e30, f32::INFINITY), LIMIT).expect("held");
    assert_eq!(held, rect(max, -max, max, max));
    let held = hold_rect(rect(f32::MAX, f32::MIN, f32::MAX, f32::MAX), LIMIT).expect("held");
    assert_eq!(held, rect(max, -max, max, max));
}

#[test]
fn a_size_below_nothing_and_a_nan_are_nothing() {
    let held = hold_rect(rect(f32::NAN, 5.0, -3.0, f32::NAN), LIMIT).expect("held");
    assert_eq!(held, rect(0.0, 5.0, 0.0, 0.0));
}

#[test]
fn a_limit_of_zero_holds_nothing() {
    assert_eq!(hold_rect(rect(1e30, 1e30, 1e30, f32::NAN), 0), None);
}

#[test]
fn a_smaller_limit_holds_a_smaller_rect() {
    let held = hold_rect(rect(0.0, 0.0, 300.0, 2000.0), 1000).expect("held");
    assert_eq!(held, rect(0.0, 0.0, 300.0, 1000.0));
}

// ------------------------------------------------------------------ in a layout window

/// The data of the hostile view: nothing.
struct NoData;

/// A callback that claims a window and a document of `1e30` at `1e30`.
extern "C" fn hostile(_data: RefAny, _info: VirtualViewCallbackInfo) -> VirtualViewReturn {
    let huge = rect(1e30, 1e30, 1e30, 1e30);
    VirtualViewReturn::with_dom(Dom::create_div().with_css("height: 20px;"), huge, huge)
}

/// A window that holds one hostile view and has laid it out; the messages the pass said.
fn window_with_the_hostile_view() -> (LayoutWindow, DomId, NodeId, Vec<String>) {
    let mut dom = Dom::create_body().with_css("margin: 0px;").with_child(
        Dom::create_virtual_view(RefAny::new(NoData), VirtualViewCallback::create(hostile))
            .with_css("width: 300px; height: 100px;"),
    );
    let styled_dom = StyledDom::create(&mut dom, azul_css::css::Css::empty());
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(400.0, 300.0);
    lw.current_window_state = ws.clone();
    let mut messages = Some(Vec::new());
    lw.layout_new_generation(
        styled_dom,
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut messages,
    )
    .expect("the page lays out");
    let (dom_id, node_id) = *lw
        .virtual_view_manager
        .all_view_keys()
        .first()
        .expect("the page holds a view");
    let said = messages
        .unwrap_or_default()
        .into_iter()
        .map(|m| m.message.as_str().to_string())
        .collect();
    (lw, dom_id, node_id, said)
}

/// What the manager holds of the view's two rects: the window's size and the document's size.
fn declared(lw: &LayoutWindow, dom_id: DomId, node_id: NodeId) -> (LogicalSize, LogicalSize) {
    let (window, document) = lw.virtual_view_manager.get_declared_sizes(dom_id, node_id);
    (window.expect("a window"), document.expect("a document"))
}

#[test]
fn a_view_that_answers_1e30_is_held_to_the_limit() {
    let (lw, dom_id, node_id, _) = window_with_the_hostile_view();
    let max = LIMIT as f32;
    let (window, document) = declared(&lw, dom_id, node_id);
    assert_eq!(window, LogicalSize::new(max, max));
    assert_eq!(document, LogicalSize::new(max, max));
    let origin = lw
        .virtual_view_manager
        .materialized_window_origin(dom_id, node_id)
        .expect("a window origin");
    assert_eq!(origin, LogicalPosition::new(max, max));
}

#[test]
fn the_hold_is_said_once_for_the_view_with_the_way_to_move_the_limit() {
    let (mut lw, dom_id, node_id, said) = window_with_the_hostile_view();
    let held: Vec<&String> = said.iter().filter(|m| m.contains("held to")).collect();
    assert_eq!(held.len(), 1, "one diagnostic for the one view: {said:?}");
    assert!(held[0].contains("materialized window"), "{}", held[0]);
    assert!(held[0].contains("document"), "{}", held[0]);
    assert!(held[0].contains("AZ_MAX_VIRTUAL_VIEW_EXTENT"), "{}", held[0]);

    // A second hostile answer of the same view is held all the same and said no more.
    assert!(
        !lw.virtual_view_manager.first_held_report(dom_id, node_id),
        "the view has said it"
    );
}

#[test]
fn an_app_that_writes_a_hostile_geometry_is_held_to_the_limit() {
    let (mut lw, dom_id, node_id, _) = window_with_the_hostile_view();
    let max = LIMIT as f32;
    lw.apply_virtual_view_geometry(
        dom_id,
        node_id,
        Some(rect(0.0, 0.0, 300.0, 100.0)),
        Some(rect(0.0, 0.0, 300.0, 100.0)),
    );
    assert_eq!(
        declared(&lw, dom_id, node_id),
        (LogicalSize::new(300.0, 100.0), LogicalSize::new(300.0, 100.0))
    );
    lw.apply_virtual_view_geometry(
        dom_id,
        node_id,
        Some(rect(1e30, 1e30, 1e30, 1e30)),
        Some(rect(0.0, 0.0, 300.0, f32::INFINITY)),
    );
    let (window, document) = declared(&lw, dom_id, node_id);
    assert_eq!(window, LogicalSize::new(max, max));
    assert_eq!(document, LogicalSize::new(300.0, max));
}

#[test]
fn a_limit_of_zero_in_the_settings_lets_the_view_claim_what_it_asks() {
    let (mut lw, dom_id, node_id, _) = window_with_the_hostile_view();
    lw.settings.window.max_virtual_view_extent = 0;
    lw.apply_virtual_view_geometry(
        dom_id,
        node_id,
        Some(rect(0.0, 0.0, 1e30, 1e30)),
        Some(rect(0.0, 0.0, 1e30, 1e30)),
    );
    let (window, document) = declared(&lw, dom_id, node_id);
    assert_eq!(window, LogicalSize::new(1e30, 1e30));
    assert_eq!(document, LogicalSize::new(1e30, 1e30));
}

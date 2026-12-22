//! A window with a menu bar of its own (Linux, and an app packed as a web page): the page is `height: 100%`
//! and gets what the bar leaves. With a list longer than the window it took the height of the whole window,
//! and the buttons at its foot (OK and Cancel of an options page) stood below the edge.

use azul_core::{
    dom::{Dom, DomId, DomNodeId, NodeId, NodeType},
    geom::{LogicalRect, LogicalSize},
    resources::RendererResources,
    styled_dom::StyledDom,
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks, widgets::menubar::page_below_the_bar, window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

const WINDOW: LogicalSize = LogicalSize { width: 1280.0, height: 820.0 };
const BAR: f32 = 29.0;

/// The bar, and below it a list of categories, a pane with `lines` lines and the buttons.
fn page(lines: usize, body_css: &str, frame_css: &str) -> StyledDom {
    let mut content = Dom::create_div().with_css("display: flex; flex-direction: column; flex-shrink: 0; padding: 8px;");
    for _ in 0..lines {
        content.add_child(Dom::create_div().with_css("height: 40px; flex-shrink: 0;"));
    }
    let pane = Dom::create_div()
        .with_css(
            "display: flex; flex-direction: column; flex-grow: 1; flex-shrink: 1; min-width: 0px; min-height: 0px; \
             overflow-y: auto; overflow-x: hidden;",
        )
        .with_child(content);
    let dialog = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: 0px;")
        .with_child(Dom::create_div().with_css("height: 60px; flex-shrink: 0;"))
        .with_child(pane)
        .with_child(Dom::create_div().with_class("buttons".into()).with_css("height: 48px; flex-shrink: 0;"));
    let frame = Dom::create_div().with_css(frame_css).with_child(dialog);
    let body = Dom::create_body().with_css(body_css).with_child(frame);
    let mut html = page_below_the_bar(Dom::create_div().with_css("height: 29px;"), body);
    StyledDom::create(&mut html, azul_css::css::Css::empty())
}

fn show(lw: &mut LayoutWindow, page: StyledDom) {
    let window_state = lw.current_window_state.clone();
    lw.layout_and_generate_display_list(
        page,
        &window_state,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut Some(Vec::new()),
    )
    .expect("laid out");
}

fn window() -> LayoutWindow {
    let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a window");
    let mut state = FullWindowState::default();
    state.size.dimensions = WINDOW;
    lw.current_window_state = state;
    lw
}

fn buttons(lw: &LayoutWindow) -> LogicalRect {
    let nodes = lw.layout_results[&DomId::ROOT_ID].styled_dom.node_data.as_container();
    let is_the_foot = |n: &NodeId| nodes[*n].get_ids_and_classes().iter().any(|c| c.as_class() == Some("buttons"));
    let node = (0..nodes.len()).map(NodeId::new).find(is_the_foot).expect("the buttons");
    lw.get_node_layout_rect(DomNodeId { dom: DomId::ROOT_ID, node: Some(node).into() }).expect("laid out")
}

#[test]
fn the_buttons_stay_above_the_edge_however_long_the_list_is() {
    let column = "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;";
    for (name, body_css, frame_css) in [
        ("flex", "margin: 0px; display: flex; flex-direction: column; height: 100%;", column),
        ("flex, no overflow", "margin: 0px; display: flex; flex-direction: column; height: 100%; overflow: hidden;", column),
        ("flex, the frame 100%", "margin: 0px; display: flex; flex-direction: column; height: 100%;",
            "display: flex; flex-direction: column; height: 100%; min-height: 0px;"),
        ("block, the frame 100%", "margin: 0px; height: 100%;", "display: flex; flex-direction: column; height: 100%;"),
    ] {
        let mut lw = window();
        // A short pane, the same with more lines than fit, again, and a short one.
        for lines in [3, 60, 60, 3, 60] {
            show(&mut lw, page(lines, body_css, frame_css));
            let foot = buttons(&lw);
            let bottom = foot.origin.y + foot.size.height;
            assert!((bottom - WINDOW.height).abs() < 0.5, "{name}, {lines} lines: the foot ends at {bottom}, the bar is {BAR}");
        }
    }
}

/// A page as tall as its content (no height of its own) is not squeezed into the window: it stays whole, below
/// the bar, and the window scrolls. So does one that says itself how short it may get.
#[test]
fn a_page_as_tall_as_its_content_keeps_its_height() {
    let frame = "display: flex; flex-direction: column;";
    for body_css in ["margin: 0px;", "margin: 0px; height: 100%; min-height: 2000px;"] {
        let mut lw = window();
        show(&mut lw, page(60, body_css, frame));
        let nodes = lw.layout_results[&DomId::ROOT_ID].styled_dom.node_data.as_container();
        let is_the_body = |n: &NodeId| matches!(nodes[*n].get_node_type(), NodeType::Body);
        let node = (0..nodes.len()).map(NodeId::new).find(is_the_body).expect("the body");
        let body = lw
            .get_node_layout_rect(DomNodeId { dom: DomId::ROOT_ID, node: Some(node).into() })
            .expect("laid out");
        assert!((body.origin.y - BAR).abs() < 0.5, "{body_css}: {body:?}");
        assert!(body.size.height > 1900.0, "{body_css}: {body:?}");
    }
}

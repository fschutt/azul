//! A pill that a scrolled strip already shows leaves a page that scrolls sideways alone.
//!
//! QA's run of the iOS Simulator at the largest system text size (AX5): the page is wider than the window, so the viewport scrolls
//! sideways, and a strip of pills in it is scrolled to its far pills. A click reveals its target first: the strip shows the pill and
//! needs nothing, but the reveal compared the pill's UNscrolled place with the page and scrolled the whole page to its end (about
//! 100 px) for a pill that stood in the window all along. The target the next container out sees is taken as the strip shows it.
//!
//! The page is a 390 px window and a 490 px wide body (100 px of sideways scroll) with a 300 px strip of twenty 60 px pills in it.

use azul_core::{
    dom::{Dom, DomId, DomNodeId, NodeId},
    geom::{LogicalPosition, LogicalSize},
    resources::RendererResources,
    styled_dom::{NodeHierarchyItemId, StyledDom},
    task::Instant,
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks, managers::scroll_into_view::ScrollIntoViewOptions, window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

const SPACER: usize = 1;
const STRIP: usize = 2;
/// The pill whose content box stands at 840..900 of the strip: inside the 700..1000 the scrolled strip shows.
const FAR_PILL: usize = 3 + 14;

fn now() -> Instant {
    Instant::from(std::time::Instant::now())
}

/// body(0) > spacer(1), strip(2) > pill(3..22).
fn window() -> LayoutWindow {
    let mut strip = Dom::create_div().with_css("display: flex; width: 300px; height: 56px; margin: 0; overflow-x: scroll; overflow-y: hidden;");
    for _ in 0..20 {
        strip = strip.with_child(Dom::create_div().with_css("flex: none; width: 60px; height: 40px; margin: 0;"));
    }
    let dom = Dom::create_body()
        .with_css("margin: 0; width: 490px;")
        .with_child(Dom::create_div().with_css("height: 10px; margin: 0;"))
        .with_child(strip);
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(390.0, 844.0);
    lw.current_window_state = ws.clone();
    let mut debug = None;
    lw.layout_and_generate_display_list(
        StyledDom::create_from_dom(dom),
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut debug,
    )
    .expect("the page lays out");
    lw
}

fn node(index: usize) -> DomNodeId {
    DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(index))),
    }
}

fn offset(lw: &LayoutWindow, index: usize) -> LogicalPosition {
    lw.scroll_manager.get_current_offset(DomId::ROOT_ID, NodeId::new(index)).unwrap_or_default()
}

/// Mutation: the walk subtracting only the delta it applied (the state before QA's fix): the page is scrolled to its end, 100 px.
#[test]
fn a_pill_the_scrolled_strip_shows_leaves_a_page_that_scrolls_sideways_alone() {
    let mut lw = window();
    for i in [0usize, 1, 2, 3, 4, 5, 22] {
        eprintln!("DEBUG node {i}: {:?}", lw.get_node_layout_rect(node(i)));
    }
    eprintln!("DEBUG strip scroll state: {:?}", lw.scroll_manager.get_scroll_state(DomId::ROOT_ID, NodeId::new(STRIP)));
    let page = lw.scroll_manager.get_scroll_state(DomId::ROOT_ID, NodeId::new(0)).expect("harness: the wide body makes the page scroll");
    assert!(page.content_rect.size.width > page.container_rect.size.width + 50.0, "harness: the page is wider than the window: {page:?}");
    assert!(lw.scroll_manager.get_scroll_state(DomId::ROOT_ID, NodeId::new(STRIP)).is_some(), "harness: the strip scrolls");

    lw.scroll_manager.set_scroll_position(DomId::ROOT_ID, NodeId::new(STRIP), LogicalPosition::new(700.0, 0.0), now());
    assert!((offset(&lw, STRIP).x - 700.0).abs() < 0.5, "harness: the strip is scrolled to its far pills");

    let adjustments = lw.scroll_node_into_view(node(FAR_PILL), ScrollIntoViewOptions::nearest().with_instant(), now());
    assert!(adjustments.is_empty(), "the strip shows the pill and the page shows the strip: nothing moves ({adjustments:?})");
    assert!(offset(&lw, 0).x.abs() < 0.5, "the page stays where it is: {:?}", offset(&lw, 0));
    assert!((offset(&lw, STRIP).x - 700.0).abs() < 0.5, "and so does the strip: {:?}", offset(&lw, STRIP));
}

/// The strip not yet scrolled: the pill is far along it, the strip moves to show it, and the page needs nothing.
#[test]
fn a_pill_far_along_an_unscrolled_strip_scrolls_the_strip_and_not_the_page() {
    let mut lw = window();
    let adjustments = lw.scroll_node_into_view(node(FAR_PILL), ScrollIntoViewOptions::nearest().with_instant(), now());
    assert_eq!(adjustments.len(), 1, "{adjustments:?}");
    assert_eq!(adjustments[0].scroll_container_node_id, NodeId::new(STRIP), "the strip scrolls");
    assert!(offset(&lw, STRIP).x > 500.0, "the strip shows the pill now: {:?}", offset(&lw, STRIP));
    assert!(offset(&lw, 0).x.abs() < 0.5, "the page stays: {:?}", offset(&lw, 0));
    let _ = SPACER;
}

fn window_with(pill_css: &str) -> LayoutWindow {
    let mut strip = Dom::create_div().with_css("display: flex; width: 300px; height: 56px; margin: 0; overflow-x: scroll; overflow-y: hidden;");
    for _ in 0..20 {
        strip = strip.with_child(Dom::create_div().with_css(pill_css));
    }
    let dom = Dom::create_body()
        .with_css("margin: 0; width: 490px;")
        .with_child(Dom::create_div().with_css("height: 10px; margin: 0;"))
        .with_child(strip);
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(390.0, 844.0);
    lw.current_window_state = ws.clone();
    let mut debug = None;
    lw.layout_and_generate_display_list(
        StyledDom::create_from_dom(dom),
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut debug,
    )
    .expect("the page lays out");
    lw
}

#[test]
fn debug_flex_none_against_its_longhands() {
    for css in [
        "flex: none; width: 60px; height: 40px; margin: 0;",
        "flex-grow: 0; flex-shrink: 0; flex-basis: auto; width: 60px; height: 40px; margin: 0;",
        "flex-shrink: 0; width: 60px; height: 40px; margin: 0;",
        "flex: 0 0 auto; width: 60px; height: 40px; margin: 0;",
        "width: 60px; height: 40px; margin: 0;",
    ] {
        let lw = window_with(css);
        eprintln!("DEBUG2 {css:?}: pill 0 = {:?}, pill 19 = {:?}", lw.get_node_layout_rect(node(3)), lw.get_node_layout_rect(node(22)));
    }
}

#[test]
fn debug_flex_none_parse() {
    for css in ["flex: none", "flex: 0 0 auto", "flex: none; width: 60px"] {
        let parsed = azul_css::css::Css::parse_inline(css);
        for rule in parsed.rules.as_ref() {
            for d in rule.declarations.as_ref() {
                eprintln!("DEBUG3 {css:?} -> {d:?}");
            }
        }
    }
}

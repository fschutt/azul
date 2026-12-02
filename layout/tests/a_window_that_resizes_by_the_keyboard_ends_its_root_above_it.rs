//! A window that resizes by the keyboard ends its root above it.
//!
//! `WindowFlags::resize_by_keyboard` (like Android's `adjustResize`) takes the on-screen keyboard's height off the bottom of the
//! root's viewport, so a layout that fills the window (a bottom bar, a chat input) sits above the keyboard on its own. Without the
//! flag the keyboard overlays the window as before. The keyboard replaces the bottom inset (the navigation bar, the home
//! indicator) instead of adding to it: it covers that part of the screen too.
//!
//! Every page is a phone's 400x300 window whose body fills it.

use azul_core::{
    dom::{Dom, DomId, DomNodeId, NodeId},
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::{NodeHierarchyItemId, StyledDom},
    task::Instant,
    window::WindowFlags,
};
use azul_css::{
    props::basic::pixel::{OptionPixelValue, PixelValue},
    system::SafeAreaInsets,
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks, managers::scroll_into_view::ScrollIntoViewBehavior, window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

fn px(v: f32) -> OptionPixelValue {
    if v > 0.0 {
        OptionPixelValue::Some(PixelValue::px(v))
    } else {
        OptionPixelValue::None
    }
}

fn insets(bottom: f32, keyboard: f32) -> SafeAreaInsets {
    SafeAreaInsets {
        bottom: px(bottom),
        keyboard: px(keyboard),
        ..SafeAreaInsets::default()
    }
}

fn state(resize_by_keyboard: bool) -> FullWindowState {
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(400.0, 300.0);
    ws.flags = WindowFlags {
        resize_by_keyboard,
        ..WindowFlags::default()
    };
    ws
}

fn now() -> Instant {
    Instant::from(std::time::Instant::now())
}

fn window() -> LayoutWindow {
    LayoutWindow::new(FcFontCache::default()).expect("a layout window")
}

fn lay_out(lw: &mut LayoutWindow, ws: &FullWindowState) {
    lw.current_window_state = ws.clone();
    let dom = Dom::create_body()
        .with_css("margin: 0; height: 100%;")
        .with_child(Dom::create_div().with_css("height: 10px;"));
    let mut debug = None;
    lw.layout_and_generate_display_list(
        StyledDom::create_from_dom(dom),
        ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut debug,
    )
    .expect("the page lays out");
}

fn root_height(lw: &LayoutWindow) -> f32 {
    lw.get_node_size(DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(0))),
    })
    .map_or(f32::NAN, |size| size.height)
}

/// Mutation: the flag ignored (the root runs under the keyboard whatever the app asked for).
#[test]
fn a_root_that_resizes_by_the_keyboard_ends_above_it() {
    let (mut lw, ws) = (window(), state(true));
    lw.set_safe_area_insets(insets(0.0, 120.0), now(), ScrollIntoViewBehavior::Instant);
    lay_out(&mut lw, &ws);
    assert!((root_height(&lw) - 180.0).abs() < 0.5, "300 px less the 120 px keyboard, got {}", root_height(&lw));
}

/// The default: the keyboard overlays the window and the root keeps its height.
#[test]
fn without_the_flag_the_root_runs_under_the_keyboard() {
    let (mut lw, ws) = (window(), state(false));
    lw.set_safe_area_insets(insets(0.0, 120.0), now(), ScrollIntoViewBehavior::Instant);
    lay_out(&mut lw, &ws);
    assert!((root_height(&lw) - 300.0).abs() < 0.5, "got {}", root_height(&lw));
}

/// The keyboard covers the bar at the bottom too: it replaces that inset, it does not add to it, and a keyboard lower than the bar
/// leaves the bar's inset as it was.
#[test]
fn the_keyboard_replaces_the_bottom_inset_instead_of_adding_to_it() {
    let (mut lw, ws) = (window(), state(true));
    lw.set_safe_area_insets(insets(34.0, 120.0), now(), ScrollIntoViewBehavior::Instant);
    lay_out(&mut lw, &ws);
    assert!((root_height(&lw) - 180.0).abs() < 0.5, "not 146: the 120 px include the bar's 34, got {}", root_height(&lw));

    let (mut lw, ws) = (window(), state(true));
    lw.set_safe_area_insets(insets(34.0, 20.0), now(), ScrollIntoViewBehavior::Instant);
    lay_out(&mut lw, &ws);
    assert!((root_height(&lw) - 266.0).abs() < 0.5, "the bar's 34 px stay, got {}", root_height(&lw));
}

/// A keyboard that leaves gives the root its height back, and a layout made for the keyboard is stale once it comes or goes (the
/// shell keeps no retained layout across it) - with the flag only.
#[test]
fn the_root_follows_the_keyboard_and_a_layout_kept_across_it_is_stale() {
    let (mut lw, ws) = (window(), state(true));
    lay_out(&mut lw, &ws);
    assert!(!lw.safe_area_moved_since_layout(&ws), "no keyboard, nothing moved");
    lw.set_safe_area_insets(insets(0.0, 120.0), now(), ScrollIntoViewBehavior::Instant);
    assert!(lw.safe_area_moved_since_layout(&ws), "the keyboard came up: the root is to be laid out again");
    lay_out(&mut lw, &ws);
    assert!((root_height(&lw) - 180.0).abs() < 0.5);
    lw.set_safe_area_insets(SafeAreaInsets::default(), now(), ScrollIntoViewBehavior::Instant);
    assert!(lw.safe_area_moved_since_layout(&ws), "the keyboard left");
    lay_out(&mut lw, &ws);
    assert!((root_height(&lw) - 300.0).abs() < 0.5, "got {}", root_height(&lw));

    let (mut lw, ws) = (window(), state(false));
    lay_out(&mut lw, &ws);
    lw.set_safe_area_insets(insets(0.0, 120.0), now(), ScrollIntoViewBehavior::Instant);
    assert!(!lw.safe_area_moved_since_layout(&ws), "without the flag the keyboard moves no root");
}

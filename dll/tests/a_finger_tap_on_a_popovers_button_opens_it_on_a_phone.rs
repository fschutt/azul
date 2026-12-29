//! A finger's tap on the button of a popover opens its box on a window with ONE surface, and the box stays open.
//!
//! The overlays of a phone were proved with the debug server's `click` op, which sets the pointer by itself. A finger takes the Android shell's
//! own touch path: the pointer comes down (the cursor in the window, the left button down, the hit test at the finger), goes up (the click; the
//! scroller's gesture ends), and then the finger is gone - touch has no hover: the cursor leaves the window at its last position, the hover chain
//! is cleared and a pass of its own delivers that (`dll/src/desktop/shell2/common/first_finger.rs`, `deliver`). This test drives the SAME sequence
//! through the real `process_window_events` of the headless shell on a window put on a phone display, with the two popovers an app uses:
//!
//! - AzWidgets' Popover: a non-modal `Dialog` (`closedby="any"`) with a button as its invoker;
//! - AzMaps' layers key: `Popover::new(button, menu)` in a group that stands over a map.
//!
//! Each opens as a box over the page on the tap and is still there after the pass that follows (a frame, a regeneration); a tap outside closes it
//! and the button opens it again.
//!
//! Every test runs twice: on a plain page, and on a page with an icon that resolves to several nodes after the build (AzMaps' keys are icons). Then
//! the styled DOM holds more nodes than the build, so the pre-cascade exit of the layout pass (an identical build keeps the layout) never applies
//! and the exit that keeps the layout of a DOM that reads alike is the one every pass takes: it did not lay out the box the open asked for, and
//! the popup stayed invisible on the phone (QA's run 46970788738 of AzMaps).

use std::{cell::RefCell, sync::Arc};

use azul::desktop::shell2::{common::event::PlatformWindow, headless::HeadlessWindow};
use azul_core::{
    callbacks::{LayoutCallback, LayoutCallbackInfo},
    display_features::DisplayPreset,
    dom::{Dom, DomId, DomNodeId},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    hit_test::FullHitTest,
    icon::{IconProviderHandle, SharedIconProvider},
    refany::RefAny,
    resources::AppConfig,
    task::Instant,
    window::CursorPosition,
};
use azul_layout::{
    managers::{
        hover::InputPointId,
        scroll_state::{ScrollInputDevice, ScrollInputSource},
    },
    widgets::{
        button::Button,
        dialog::{Dialog, DialogClosedBy},
        popover::Popover,
    },
    window_state::WindowCreateOptions,
};
use rust_fontconfig::FcFontCache;

/// A Pixel 8's window: 412 x 915 dp.
const WINDOW: (f32, f32) = (412.0, 915.0);

/// The menu of the layers key: one row per map style.
fn layers_menu() -> Dom {
    Dom::create_div()
        .with_id("layers-menu".into())
        .with_child(Button::create("Streets".into()).dom())
        .with_child(Button::create("Satellite".into()).dom())
}

/// The page: a map that fills the window, AzMaps' layers key (a `Popover`) in a group over it, and AzWidgets' Popover (a non-modal `Dialog`) on a shelf.
extern "C" fn page(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let icon = data.downcast_ref::<bool>().is_some_and(|with_icon| *with_icon);
    let key = Popover::new(
        Button::create("Layers".into()).dom().with_id("layers".into()),
        layers_menu(),
    )
    .dom();
    let mut group = Dom::create_div()
        .with_css("position: absolute; right: 12px; top: 120px;".into())
        .with_child(key);
    if icon {
        group = group.with_child(Dom::create_icon("layers"));
    }

    let shelf = Dom::create_div()
        .with_css("position: absolute; left: 20px; top: 400px;".into())
        .with_child(
            Dialog::create(
                Dom::create_p_with_text("A non-modal dialog below its button.").with_id("popover-body".into()),
            )
                .with_title("Popover".into())
                .with_invoker(Button::create("Open popover".into()).dom().with_id("open-popover".into()))
                .with_closed_by(DialogClosedBy::Any)
                .with_close_button(true)
                .dom(),
        );

    let map = Dom::create_div()
        .with_id("map".into())
        .with_css("width: 412px; height: 915px; background: #9ec;".into());
    Dom::create_body()
        .with_css("margin: 0;".into())
        .with_child(map)
        .with_child(group)
        .with_child(shelf)
}

/// A headless window on a Pixel 8's display; `icon`: the page has an icon that resolves to three nodes (AzMaps' keys are icons).
fn phone(icon: bool) -> HeadlessWindow {
    let app_data = Arc::new(RefCell::new(RefAny::new(icon)));
    let mut options = WindowCreateOptions::default();
    options.window_state.size.dimensions = LogicalSize::new(WINDOW.0, WINDOW.1);
    options.window_state.flags.display_preset = DisplayPreset::Pixel8;
    let cb: extern "C" fn(RefAny, LayoutCallbackInfo) -> Dom = page;
    options.window_state.layout_callback = LayoutCallback::create(cb);

    let fc_cache = Arc::new(FcFontCache::default());
    let mut handle = IconProviderHandle::default();
    handle.set_resolver(azul_layout::icon::default_icon_resolver);
    azul_layout::icon::register_dom_icon(
        &mut handle,
        "test",
        "layers",
        Dom::create_div()
            .with_child(Dom::create_div())
            .with_child(Dom::create_div()),
    );
    let icon_provider = SharedIconProvider::from_handle(handle);
    HeadlessWindow::new(
        options,
        app_data,
        azul::desktop::shell2::common::event::SharedUndoManager::new(),
        AppConfig::default(),
        icon_provider,
        fc_cache,
        None,
    )
    .expect("HeadlessWindow construction must succeed")
}

/// The box of the node with this id, in window coordinates; `None` while it is not laid out (a closed popover's panel).
fn rect_of_id(window: &HeadlessWindow, id: &str) -> Option<LogicalRect> {
    let lw = window.get_layout_window().unwrap();
    let nodes = lw.layout_results[&DomId::ROOT_ID].styled_dom.node_data.as_container();
    let node = (0..nodes.len()).map(azul_core::id::NodeId::new).find(|n| {
        nodes[*n]
            .get_ids_and_classes()
            .iter()
            .any(|c| c.as_id() == Some(id))
    })?;
    lw.get_node_rect_in_viewport(DomNodeId {
        dom: DomId::ROOT_ID,
        node: azul_core::styled_dom::NodeHierarchyItemId::from_crate_internal(Some(node)),
    })
}

fn centre(rect: LogicalRect) -> LogicalPosition {
    LogicalPosition::new(
        rect.origin.x + rect.size.width / 2.0,
        rect.origin.y + rect.size.height / 2.0,
    )
}

/// How many popups are open as boxes over the page.
fn overlays(window: &HeadlessWindow) -> usize {
    window
        .get_layout_window()
        .unwrap()
        .transient_windows
        .open_windows()
        .iter()
        .filter(|w| w.overlay.is_some())
        .count()
}

/// What the Android shell does for a finger that taps at `at` (`android/mod.rs`, one `MotionEvent` after the other, each its own pass):
/// DOWN - the cursor in the window, the left button down, the hit test at the finger; UP - the button up, the hit test at the finger, the
/// scroller's gesture ends; then the finger is gone - the cursor out of the window at its last position, an empty hover chain, a pass of its own.
fn tap_at(window: &mut HeadlessWindow, at: LogicalPosition) {
    window.snapshot_window_state_baseline("test.touch-down");
    {
        let ms = window.common.mouse_state_mut();
        ms.cursor_position = CursorPosition::InWindow(at);
        ms.left_down = true;
    }
    window.update_hit_test_at(at);
    let _ = window.process_window_events(0);

    window.snapshot_window_state_baseline("test.touch-up");
    window.common.mouse_state_mut().left_down = false;
    window.update_hit_test_at(at);
    if let Some(lw) = window.common.layout_window.as_mut() {
        let _ = lw.scroll_manager.record_scroll_from_hit_test(
            0.0,
            0.0,
            ScrollInputSource::TrackpadEnd,
            ScrollInputDevice::Touchscreen,
            &lw.hover_manager,
            &InputPointId::Mouse,
            Instant::from(std::time::Instant::now()),
        );
    }
    let _ = window.process_window_events(0);

    // Touch has no hover: the finger that tapped is gone and leaves nothing under it.
    window.snapshot_window_state_baseline("test.touch-gone");
    {
        let ms = window.common.mouse_state_mut();
        if let CursorPosition::InWindow(p) = ms.cursor_position {
            ms.cursor_position = CursorPosition::OutOfWindow(p);
        }
    }
    if let Some(lw) = window.common.layout_window.as_mut() {
        lw.hover_manager.push_hit_test(InputPointId::Mouse, FullHitTest::empty(None));
    }
    let _ = window.process_window_events(0);
}

/// The passes the shell runs after a tap that asked for a new DOM: the layout, then a pass with nothing to do.
fn settle(window: &mut HeadlessWindow) {
    window.regenerate_layout().expect("the pass the tap asked for");
    let _ = window.process_window_events(0);
    window.regenerate_layout().expect("a pass with nothing to do");
}

fn inside(window_rect: LogicalRect) -> bool {
    window_rect.origin.x >= 0.0
        && window_rect.origin.y >= 0.0
        && window_rect.origin.x + window_rect.size.width <= WINDOW.0 + 0.5
        && window_rect.origin.y + window_rect.size.height <= WINDOW.1 + 0.5
}

#[test]
fn a_finger_tap_on_a_dialogs_invoker_opens_its_box_and_it_stays() {
    for icon in [false, true] {
        let mut window = phone(icon);
        window.regenerate_layout().expect("layout");
        assert_eq!(overlays(&window), 0, "icon={icon}: nothing is open at the start");
        assert!(window.pending_window_creates.is_empty());

        let button = centre(rect_of_id(&window, "open-popover").expect("the invoker's button is laid out"));
        tap_at(&mut window, button);
        settle(&mut window);

        assert_eq!(overlays(&window), 1, "icon={icon}: the tap opened it, as a box over the page");
        assert!(window.pending_window_creates.is_empty(), "icon={icon}: a phone opens no second window");
        let body = rect_of_id(&window, "popover-body")
            .unwrap_or_else(|| panic!("icon={icon}: its text is not laid out in this window: the box the open asked for was never laid out"));
        assert!(inside(body), "icon={icon}: the box lies inside the window: {body:?}");
        assert!(body.origin.y >= button.y, "icon={icon}: below its button: {body:?} against {button:?}");
    }
}

#[test]
fn a_finger_tap_on_a_popovers_key_over_a_map_opens_its_menu_and_it_stays() {
    for icon in [false, true] {
        let mut window = phone(icon);
        window.regenerate_layout().expect("layout");
        assert_eq!(overlays(&window), 0, "icon={icon}");

        let key = centre(rect_of_id(&window, "layers").expect("the layers key is laid out"));
        assert!(key.x > 300.0, "icon={icon}: the key stands at the right edge, over the map: {key:?}");
        tap_at(&mut window, key);
        settle(&mut window);

        assert_eq!(overlays(&window), 1, "icon={icon}: the tap opened the menu, as a box over the page");
        let menu = rect_of_id(&window, "layers-menu")
            .unwrap_or_else(|| panic!("icon={icon}: the menu is not laid out in this window: the box the open asked for was never laid out"));
        assert!(inside(menu), "icon={icon}: the menu lies inside the window: {menu:?}");
    }
}

#[test]
fn a_tap_outside_closes_it_and_a_tap_on_the_key_opens_it_again() {
    for icon in [false, true] {
        let mut window = phone(icon);
        window.regenerate_layout().expect("layout");
        let key = centre(rect_of_id(&window, "layers").expect("the layers key"));

        tap_at(&mut window, key);
        settle(&mut window);
        assert_eq!(overlays(&window), 1, "icon={icon}: opened");
        assert!(rect_of_id(&window, "layers-menu").is_some(), "icon={icon}: and laid out");

        // A finger on the map, away from the menu and the key.
        tap_at(&mut window, LogicalPosition::new(80.0, 700.0));
        settle(&mut window);
        assert_eq!(overlays(&window), 0, "icon={icon}: a tap outside closed it");

        tap_at(&mut window, key);
        settle(&mut window);
        assert_eq!(overlays(&window), 1, "icon={icon}: and the key opens it again");
        assert!(rect_of_id(&window, "layers-menu").is_some(), "icon={icon}: and laid out again");
    }
}

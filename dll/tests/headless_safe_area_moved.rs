//! Verifies that updating safe-area insets invalidates layout even when DOM and window size
//! are unchanged.
//!
//! Mobile OSes deliver `SafeAreaInsets` asynchronously after the first frame and on rotation,
//! so `regenerate_layout` must account for inset changes alongside DOM fingerprints and size.

use std::{cell::RefCell, sync::Arc};

use azul::desktop::shell2::{
    common::{event::PlatformWindow, layout::LayoutRegenerateResult},
    headless::HeadlessWindow,
};
use azul_core::{
    callbacks::{LayoutCallback, LayoutCallbackInfo},
    display_features::DisplayPreset,
    dom::{Dom, DomId, NodeId},
    geom::{LogicalRect, LogicalSize},
    icon::{IconProviderHandle, SharedIconProvider},
    refany::RefAny,
    resources::AppConfig,
};
use azul_css::{
    props::basic::pixel::{OptionPixelValue, PixelValue},
    system::SafeAreaInsets,
};
use azul_layout::{
    callbacks::CallbackChange,
    window_state::{FullWindowState, WindowCreateOptions},
};
use rust_fontconfig::FcFontCache;

struct AppState;

/// A UI that does not change between passes: a title row and a body that fills the rest, like the
/// columns of AzPaint and AzWriter. Exactly the case the pre-cascade skip is built for.
extern "C" fn a_static_ui(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    Dom::create_body()
        .with_css("margin: 0px; display: flex; flex-direction: column; height: 100%;")
        .with_child(Dom::create_div().with_css("height: 56px;"))
        .with_child(Dom::create_div().with_css("flex-grow: 1;"))
}

fn phone(width: f32, height: f32, extend_into_safe_area: bool) -> HeadlessWindow {
    let fc_cache = Arc::new(FcFontCache::default());
    let app_data = Arc::new(RefCell::new(RefAny::new(AppState)));
    let icon_provider = SharedIconProvider::from_handle(IconProviderHandle::default());

    let mut options = WindowCreateOptions::default();
    options.window_state.size.dimensions = LogicalSize { width, height };
    options.window_state.flags.extend_into_safe_area = extend_into_safe_area;
    let cb: extern "C" fn(RefAny, LayoutCallbackInfo) -> Dom = a_static_ui;
    options.window_state.layout_callback = LayoutCallback::create(cb);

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

fn insets(top: f32, bottom: f32, left: f32, right: f32) -> SafeAreaInsets {
    let px = |v: f32| {
        if v > 0.0 {
            OptionPixelValue::Some(PixelValue::px(v))
        } else {
            OptionPixelValue::None
        }
    };
    SafeAreaInsets {
        top: px(top),
        bottom: px(bottom),
        left: px(left),
        right: px(right),
        ..SafeAreaInsets::default()
    }
}

/// What the shell does when the system reports the bars: writes them into the window.
fn the_system_reports(window: &mut HeadlessWindow, insets: SafeAreaInsets) {
    window
        .common
        .layout_window
        .as_mut()
        .expect("the window has a LayoutWindow after regenerate_layout")
        .safe_area_insets = insets;
}

/// Laid-out rect of the root node in window coordinates.
fn root_rect(window: &HeadlessWindow) -> LogicalRect {
    let lw = window.common.layout_window.as_ref().expect("a layout window");
    let lr = lw.layout_results.get(&DomId::ROOT_ID).expect("the root was laid out");
    let idx = *lr
        .layout_tree
        .dom_to_layout
        .get(&NodeId::new(0))
        .and_then(|v| v.first())
        .expect("the root has a layout node");
    let hot = lr.layout_tree.get(idx).expect("layout node");
    LogicalRect {
        origin: lr.calculated_positions[idx.index()],
        size: hot.used_size.expect("the root has a size"),
    }
}

fn warm_up(window: &mut HeadlessWindow) {
    // The way `headless_decoration_flip.rs` does: the caches the skip needs (fingerprints, the
    // retained StyledDom) are populated, and the pass that follows is a steady-state one.
    for _ in 0..3 {
        window.regenerate_layout().expect("warm-up regenerate_layout");
    }
}

/// An iPhone 15 Pro in portrait: 393 x 852 pt, 59 pt on top (the Dynamic Island), 34 pt at the bottom.
const IPHONE: (f32, f32, f32, f32) = (393.0, 852.0, 59.0, 34.0);
/// A 360 x 800 dp Android phone: a 24 dp status bar, a 48 dp navigation bar.
const ANDROID: (f32, f32, f32, f32) = (360.0, 800.0, 24.0, 48.0);

#[test]
fn the_bars_that_arrive_after_the_first_frame_move_the_root_of_a_ui_that_never_changes() {
    for (width, height, top, bottom) in [IPHONE, ANDROID] {
        let mut window = phone(width, height, false);
        warm_up(&mut window);
        let before = root_rect(&window);
        assert_eq!(before.origin.y, 0.0, "no bars known yet: the root fills the window");
        assert_eq!(before.size.height, height);

        the_system_reports(&mut window, insets(top, bottom, 0.0, 0.0));
        let result = window
            .regenerate_layout_inner()
            .expect("the regeneration the insets ask for");

        assert_ne!(
            result,
            LayoutRegenerateResult::LayoutUnchanged,
            "the app's DOM is the DOM it was, but the window's insets are not what the root was \
             placed for: keeping the retained layout leaves the UI under the status bar"
        );
        let after = root_rect(&window);
        assert_eq!(after.origin.y, top, "{width}x{height}: below the status bar / the island");
        assert_eq!(
            after.size.height,
            height - top - bottom,
            "{width}x{height}: above the navigation bar / the home indicator"
        );
        assert_eq!(after.origin.x, 0.0);
        assert_eq!(after.size.width, width);
    }
}

#[test]
fn insets_that_moved_with_a_rotation_take_the_root_with_them() {
    let (width, height, top, bottom) = IPHONE;
    let mut window = phone(width, height, false);
    the_system_reports(&mut window, insets(top, bottom, 0.0, 0.0));
    warm_up(&mut window);
    assert_eq!(root_rect(&window).origin.y, top);

    // Simulate mobile rotation order: window dimensions change before updated safe-area insets arrive.
    window.simulate_resize(height, width);
    window.regenerate_layout().expect("the rotation's first pass, at the new size");
    assert_eq!(root_rect(&window).origin.y, top, "the new bars have not been told yet");
    the_system_reports(&mut window, insets(0.0, 21.0, 59.0, 59.0));
    let result = window.regenerate_layout_inner().expect("the regeneration the new bars ask for");

    assert_ne!(result, LayoutRegenerateResult::LayoutUnchanged);
    let after = root_rect(&window);
    assert_eq!((after.origin.x, after.origin.y), (59.0, 0.0));
    assert_eq!((after.size.width, after.size.height), (height - 118.0, width - 21.0));
}

#[test]
fn insets_that_did_not_move_still_take_the_skip() {
    // Steady-state frames with unchanged DOM and unchanged insets still skip layout.
    let (width, height, top, bottom) = ANDROID;
    let mut window = phone(width, height, false);
    the_system_reports(&mut window, insets(top, bottom, 0.0, 0.0));
    warm_up(&mut window);

    let result = window.regenerate_layout_inner().expect("steady-state regenerate_layout");
    assert_eq!(
        result,
        LayoutRegenerateResult::LayoutUnchanged,
        "an identical DOM under unchanged insets must still skip the rebuild"
    );
}

#[test]
fn a_window_that_draws_under_the_bars_ignores_their_arrival() {
    // With `extend_into_safe_area`, root fills the surface and inset updates skip relayout.
    let (width, height, top, bottom) = ANDROID;
    let mut window = phone(width, height, true);
    warm_up(&mut window);

    the_system_reports(&mut window, insets(top, bottom, 0.0, 0.0));
    let result = window.regenerate_layout_inner().expect("regenerate_layout");

    assert_eq!(result, LayoutRegenerateResult::LayoutUnchanged);
    let root = root_rect(&window);
    assert_eq!((root.origin.y, root.size.height), (0.0, height));
}

/// What the e2e op `set_display_preset` does, and an app that flips `extend_into_safe_area`: push a window state whose FLAGS differ,
/// through the arm every window-state change of a callback goes through.
fn pushed(window: &mut HeadlessWindow, change: impl FnOnce(&mut FullWindowState)) {
    let mut state = window.get_current_window_state().clone();
    change(&mut state);
    let _ = window.apply_user_change(&CallbackChange::ModifyWindowState { state });
}

/// A window whose passes are all served: the request it was born with is spent.
fn settled(window: &mut HeadlessWindow) {
    warm_up(window);
    let _ = window.common.take_regeneration();
}

#[test]
fn a_simulated_device_owes_the_layout_pass_that_puts_the_root_under_its_bars() {
    // The preset is a window FLAG; the size does not change. A flag alone used to ask for no pass at all, so the root stayed where
    // the last pass had put it until something else - a resize - asked for one.
    let mut window = phone(360.0, 720.0, false);
    settled(&mut window);
    assert_eq!(root_rect(&window).origin.y, 0.0, "no bars known: the root fills the window");
    assert!(!window.common.regeneration_pending(), "nothing is owed");

    pushed(&mut window, |state| state.flags.display_preset = DisplayPreset::Pixel8);
    assert!(
        window.common.regeneration_pending(),
        "the Pixel 8's bars are not the insets the root was laid out for: the pass is owed"
    );
    window.regenerate_layout().expect("the pass the preset asks for");
    let on_the_pixel = root_rect(&window);
    assert_eq!(on_the_pixel.origin.y, 48.0, "below the status bar");
    assert_eq!(on_the_pixel.size.height, 720.0 - 48.0 - 24.0, "above the navigation bar");

    let _ = window.common.take_regeneration();
    pushed(&mut window, |state| state.flags.display_preset = DisplayPreset::Off);
    assert!(window.common.regeneration_pending(), "the bars go away again: the root is laid out again");
    window.regenerate_layout().expect("the pass the end of the simulation asks for");
    assert_eq!((root_rect(&window).origin.y, root_rect(&window).size.height), (0.0, 720.0));
}

#[test]
fn a_flag_that_moves_no_insets_owes_no_pass() {
    // The preset of a window that draws under the bars moves nothing: its root fills the surface with or without a device.
    let mut window = phone(360.0, 720.0, true);
    settled(&mut window);
    pushed(&mut window, |state| state.flags.display_preset = DisplayPreset::Pixel8);
    assert!(
        !window.common.regeneration_pending(),
        "the root of a window that draws under the bars stands where it did: no pass"
    );
    // and the same state pushed again (what every repaint request of a scenario does) asks for nothing either
    pushed(&mut window, |_| {});
    assert!(!window.common.regeneration_pending());
}

#[test]
fn a_window_that_starts_and_stops_drawing_under_the_bars_owes_the_pass_for_it() {
    let mut window = phone(360.0, 720.0, false);
    pushed(&mut window, |state| state.flags.display_preset = DisplayPreset::Pixel8);
    settled(&mut window);
    assert_eq!(root_rect(&window).origin.y, 48.0, "inside the bars of the device");

    pushed(&mut window, |state| state.flags.extend_into_safe_area = true);
    assert!(window.common.regeneration_pending(), "the root is to fill the surface now: the pass is owed");
    window.regenerate_layout().expect("the pass the opt-in asks for");
    assert_eq!((root_rect(&window).origin.y, root_rect(&window).size.height), (0.0, 720.0));

    let _ = window.common.take_regeneration();
    pushed(&mut window, |state| state.flags.extend_into_safe_area = false);
    assert!(window.common.regeneration_pending(), "and inside them again");
    window.regenerate_layout().expect("the pass the opt-out asks for");
    assert_eq!(root_rect(&window).origin.y, 48.0);
}

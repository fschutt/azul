//! Verifies that window resizes re-invoke `layout()` and that
//! `LayoutCallbackInfo::relayout_reason()` reports `Initial` first, then `Resize` after
//! `simulate_resize()`, and `RefreshDom` on subsequent untagged relayouts.
//!
//! And the RESIZE POLICY the shells run for a resize the platform reports (`CommonWindowState::
//! resize_needs_full_regeneration`): a layout callback that read the window's exact size is called again for every size that
//! differs; one that only asked a threshold question (`window_width_less_than`) is called again when an answer flips.

use std::{cell::RefCell, sync::Arc};

use azul::desktop::shell2::{common::event::PlatformWindow, headless::HeadlessWindow};
use azul_core::{
    callbacks::{LayoutCallback, LayoutCallbackInfo, RelayoutReason},
    dom::Dom,
    icon::{IconProviderHandle, SharedIconProvider},
    refany::RefAny,
    resources::AppConfig,
};
use azul_layout::window_state::WindowCreateOptions;
use rust_fontconfig::FcFontCache;

/// Recorded relayout reason and window dimensions per `layout()` call (stored in `RefAny` for test isolation).
#[derive(Debug, Clone, PartialEq)]
struct LayoutObservation {
    reason: RelayoutReason,
    width: f32,
    height: f32,
}

#[derive(Default)]
struct RecordingState {
    observations: Vec<LayoutObservation>,
}

extern "C" fn recording_layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    if let Some(mut state) = data.downcast_mut::<RecordingState>() {
        state.observations.push(LayoutObservation {
            reason: info.relayout_reason(),
            width: info.window_size.dimensions.width,
            height: info.window_size.dimensions.height,
        });
    }
    // Build a trivial DOM. The layout result is irrelevant; we only
    // care that the callback ran and saw the expected size + reason.
    Dom::create_div()
}

fn read_observations(window: &HeadlessWindow) -> Vec<LayoutObservation> {
    let app_data = window.get_app_data();
    let mut app_data_ref = app_data.borrow_mut();
    app_data_ref
        .downcast_mut::<RecordingState>()
        .map(|s| s.observations.clone())
        .unwrap_or_default()
}

fn make_window() -> HeadlessWindow {
    let fc_cache = Arc::new(FcFontCache::default());
    let app_data = Arc::new(RefCell::new(RefAny::new(RecordingState::default())));
    let icon_provider = SharedIconProvider::from_handle(IconProviderHandle::default());

    let mut options = WindowCreateOptions::default();
    options.window_state.size.dimensions = azul_core::geom::LogicalSize {
        width: 1024.0,
        height: 768.0,
    };
    let cb: extern "C" fn(RefAny, LayoutCallbackInfo) -> Dom = recording_layout;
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

#[test]
fn initial_layout_call_reports_reason_initial() {
    let mut window = make_window();

    // The pending reason on a fresh window must be Initial.
    assert_eq!(window.pending_relayout_reason(), RelayoutReason::Initial);

    window
        .regenerate_layout()
        .expect("initial regenerate_layout");

    let obs = read_observations(&window);
    assert_eq!(
        obs.len(),
        1,
        "layout() must run exactly once on the first regen"
    );
    assert_eq!(obs[0].reason, RelayoutReason::Initial);
    assert_eq!(obs[0].width, 1024.0);
    assert_eq!(obs[0].height, 768.0);
}

#[test]
fn resize_re_invokes_layout_with_resize_reason_and_new_size() {
    let mut window = make_window();
    window
        .regenerate_layout()
        .expect("initial regenerate_layout");

    // Cross the 768px breakpoint so a real platform path would also
    // request a regen. simulate_resize updates the window size and
    // queues the Resize reason.
    window.simulate_resize(320.0, 600.0);
    assert_eq!(window.pending_relayout_reason(), RelayoutReason::Resize);

    window
        .regenerate_layout()
        .expect("resize regenerate_layout");

    let obs = read_observations(&window);
    assert_eq!(obs.len(), 2, "layout() must run again after a resize");

    let resize_call = &obs[1];
    assert_eq!(
        resize_call.reason,
        RelayoutReason::Resize,
        "the resize-triggered call must report RelayoutReason::Resize",
    );
    assert_eq!(
        resize_call.width, 320.0,
        "info.window_size reflects the new width"
    );
    assert_eq!(resize_call.height, 600.0);
}

#[test]
fn untagged_relayout_after_resize_reports_refresh_dom() {
    // After a resize-tagged relayout consumes the reason, the next untagged regen
    // (e.g., RefAny mutation -> Update::RefreshDom) must report RelayoutReason::RefreshDom.
    let mut window = make_window();
    window.regenerate_layout().expect("initial");

    window.simulate_resize(320.0, 600.0);
    window.regenerate_layout().expect("resize");

    // Without simulate_resize, the pending reason resets to RefreshDom.
    assert_eq!(window.pending_relayout_reason(), RelayoutReason::RefreshDom);

    window.regenerate_layout().expect("untagged");

    let obs = read_observations(&window);
    assert_eq!(obs.len(), 3);
    assert_eq!(obs[2].reason, RelayoutReason::RefreshDom);
    assert_eq!(
        obs[2].width, 320.0,
        "size still reflects the previous resize"
    );
}

// ---- the resize policy for what a layout callback read of the size --------------------------------------------------------------

/// A layout callback that computes with the window's exact size (a drawer's width in px, the height of a sheet).
extern "C" fn reads_the_exact_size(_data: RefAny, info: LayoutCallbackInfo) -> Dom {
    let _ = (info.get_window_width(), info.get_window_height());
    Dom::create_div()
}

/// A layout callback that only decides between two layouts: a phone's window and a desktop's.
extern "C" fn decides_between_two_layouts(_data: RefAny, info: LayoutCallbackInfo) -> Dom {
    let _ = info.window_width_less_than(600.0) || info.window_height_less_than(500.0);
    Dom::create_div()
}

fn window_running(cb: extern "C" fn(RefAny, LayoutCallbackInfo) -> Dom, size: azul_core::geom::LogicalSize) -> HeadlessWindow {
    let fc_cache = Arc::new(FcFontCache::default());
    let app_data = Arc::new(RefCell::new(RefAny::new(RecordingState::default())));
    let icon_provider = SharedIconProvider::from_handle(IconProviderHandle::default());

    let mut options = WindowCreateOptions::default();
    options.window_state.size.dimensions = size;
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

#[test]
fn a_layout_that_read_the_exact_size_is_called_again_for_every_other_size() {
    use azul_core::geom::LogicalSize;
    let desktop = LogicalSize { width: 1280.0, height: 800.0 };
    let mut window = window_running(reads_the_exact_size, desktop);
    window.regenerate_layout().expect("initial regenerate_layout");

    // 1280 x 800 -> 914 x 411: both landscape, and no breakpoint of the DOM lies between them. The engine re-flowed the DOM it had
    // and never called layout() again: an app that sizes things in px from the window (a sheet, a drawer) kept the desktop's.
    for (width, height) in [(914.0, 411.0), (1279.0, 800.0), (1280.0, 799.0), (1100.0, 700.0)] {
        assert!(
            window.common.resize_needs_full_regeneration(desktop, LogicalSize { width, height }),
            "{width} x {height}: the callback computed with 1280 x 800"
        );
    }
    assert!(
        !window.common.resize_needs_full_regeneration(desktop, desktop),
        "the size it read: nothing to rebuild"
    );
}

#[test]
fn a_layout_that_only_decides_between_two_layouts_is_re_flowed_inside_each_of_them() {
    use azul_core::geom::LogicalSize;
    let desktop = LogicalSize { width: 1280.0, height: 800.0 };
    let mut window = window_running(decides_between_two_layouts, desktop);
    window.regenerate_layout().expect("initial regenerate_layout");

    assert!(
        !window.common.resize_needs_full_regeneration(desktop, LogicalSize { width: 1100.0, height: 700.0 }),
        "a smaller desktop window: the DOM it has is re-flowed, no rebuild for each step of a drag"
    );
    assert!(
        window.common.resize_needs_full_regeneration(desktop, LogicalSize { width: 914.0, height: 411.0 }),
        "short: a phone on its side - the answer flipped, though the orientation did not"
    );
    assert!(window.common.resize_needs_full_regeneration(desktop, LogicalSize { width: 411.0, height: 914.0 }), "narrow");
}

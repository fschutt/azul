//! End-to-end proof that lifecycle events (`Mount` / `Unmount` / `Update` /
//! `Resize`) reach user callbacks through the full event-loop pipeline.
//!
//! The unit tests in `core/tests/reconciliation/deep_reconciliation.rs` only
//! verify that `reconcile_dom` *produces* the right `SyntheticEvent`s. They
//! cannot verify that those events make it through:
//!
//!   1. `regenerate_layout` queueing into `LayoutWindow.pending_lifecycle_events`,
//!   2. `dispatch_pending_lifecycle_events` draining the queue,
//!   3. `dispatch_events_propagated` matching by `EventFilter::Component(...)`,
//!   4. The user callback actually being invoked.
//!
//! This integration test exercises that whole chain by driving a real
//! `HeadlessWindow` whose layout callback returns different DOMs on
//! successive frames. A shared `Arc<AtomicU32>` smuggled through `RefAny`
//! lets us count callback invocations.

use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc,
    },
};

use azul::desktop::shell2::{common::PlatformWindow, headless::HeadlessWindow};
use azul_core::{
    callbacks::{LayoutCallback, LayoutCallbackInfo, Update},
    dom::{Dom, NodeData},
    events::{ComponentEventFilter, EventFilter},
    icon::{IconProviderHandle, SharedIconProvider},
    refany::RefAny,
    resources::AppConfig,
};
use azul_layout::{
    callbacks::{Callback, CallbackInfo},
    window_state::WindowCreateOptions,
};
use rust_fontconfig::FcFontCache;

#[derive(Clone)]
struct Counters {
    mounts: Arc<AtomicU32>,
    unmounts: Arc<AtomicU32>,
    updates: Arc<AtomicU32>,
    /// Toggle the layout callback returns to force reconciliation deltas
    /// across successive `regenerate_layout` calls.
    frame: Arc<AtomicU32>,
}

impl Counters {
    fn new() -> Self {
        Self {
            mounts: Arc::new(AtomicU32::new(0)),
            unmounts: Arc::new(AtomicU32::new(0)),
            updates: Arc::new(AtomicU32::new(0)),
            frame: Arc::new(AtomicU32::new(0)),
        }
    }
}

extern "C" fn on_mount(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(c) = data.downcast_ref::<Counters>() {
        c.mounts.fetch_add(1, Ordering::SeqCst);
    }
    Update::DoNothing
}

extern "C" fn on_unmount(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(c) = data.downcast_ref::<Counters>() {
        c.unmounts.fetch_add(1, Ordering::SeqCst);
    }
    Update::DoNothing
}

extern "C" fn on_update(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(c) = data.downcast_ref::<Counters>() {
        c.updates.fetch_add(1, Ordering::SeqCst);
    }
    Update::DoNothing
}

extern "C" fn layout_cb(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let counters = match data.downcast_ref::<Counters>() {
        Some(c) => c.clone(),
        None => return Dom::create_body(),
    };
    let frame = counters.frame.fetch_add(1, Ordering::SeqCst);

    let mount_cb = Callback {
        cb: on_mount,
        ctx: azul_core::refany::OptionRefAny::None,
    }
    .to_core();
    let unmount_cb = Callback {
        cb: on_unmount,
        ctx: azul_core::refany::OptionRefAny::None,
    }
    .to_core();
    let update_cb = Callback {
        cb: on_update,
        ctx: azul_core::refany::OptionRefAny::None,
    }
    .to_core();

    // Frame 0: empty body. Frame 1: mount A (AfterMount) and B (BeforeUnmount).
    // Frame 2: remove A and B (fires B's BeforeUnmount), add keyed C (AfterMount + Updated).
    // Frame 3: update keyed C's text (fires C's Updated).
    match frame {
        0 => Dom::create_body(),
        1 => {
            let mut a = NodeData::create_text_do_not_use_without_block_level_wrapper("A");
            a.add_callback(
                EventFilter::Component(ComponentEventFilter::AfterMount),
                RefAny::new(counters.clone()),
                mount_cb,
            );
            let mut b = NodeData::create_text_do_not_use_without_block_level_wrapper("B");
            b.add_callback(
                EventFilter::Component(ComponentEventFilter::BeforeUnmount),
                RefAny::new(counters.clone()),
                unmount_cb,
            );
            Dom::create_body()
                .with_child(Dom::create_from_data(a))
                .with_child(Dom::create_from_data(b))
        }
        2 => {
            // Remove A and B (firing B's BeforeUnmount) and add keyed C.
            let mut c = NodeData::create_text_do_not_use_without_block_level_wrapper("v1")
                .with_key(0xC0FFEEu64);
            c.add_callback(
                EventFilter::Component(ComponentEventFilter::AfterMount),
                RefAny::new(counters.clone()),
                mount_cb,
            );
            c.add_callback(
                EventFilter::Component(ComponentEventFilter::Updated),
                RefAny::new(counters.clone()),
                update_cb,
            );
            Dom::create_body().with_child(Dom::create_from_data(c))
        }
        _ => {
            // Same keyed C, but with new content — this is the Updated path.
            let mut c = NodeData::create_text_do_not_use_without_block_level_wrapper("v2")
                .with_key(0xC0FFEEu64);
            c.add_callback(
                EventFilter::Component(ComponentEventFilter::AfterMount),
                RefAny::new(counters.clone()),
                mount_cb,
            );
            c.add_callback(
                EventFilter::Component(ComponentEventFilter::Updated),
                RefAny::new(counters.clone()),
                update_cb,
            );
            Dom::create_body().with_child(Dom::create_from_data(c))
        }
    }
}

fn make_window_with(
    counters: Counters,
    layout_callback: extern "C" fn(RefAny, LayoutCallbackInfo) -> Dom,
) -> HeadlessWindow {
    let fc_cache = Arc::new(FcFontCache::default());
    let app_data = Arc::new(RefCell::new(RefAny::new(counters)));
    let icon_provider = SharedIconProvider::from_handle(IconProviderHandle::default());

    let mut options = WindowCreateOptions::default();
    options.window_state.layout_callback = LayoutCallback {
        cb: layout_callback,
        ctx: azul_core::refany::OptionRefAny::None,
    };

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

fn make_window(counters: Counters) -> HeadlessWindow {
    make_window_with(counters, layout_cb)
}

/// Layout callback whose initial DOM already contains `widget_count` AfterMount widgets.
extern "C" fn layout_cb_widgets_on_first_frame(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let counters = match data.downcast_ref::<Counters>() {
        Some(c) => c.clone(),
        None => return Dom::create_body(),
    };
    // `frame` doubles as the widget count and stays fixed so every call returns the same DOM.
    let widget_count = counters.frame.load(Ordering::SeqCst).max(1);
    let mount_cb = Callback {
        cb: on_mount,
        ctx: azul_core::refany::OptionRefAny::None,
    }
    .to_core();
    let mut body = Dom::create_body();
    for i in 0..widget_count {
        // Distinct keys keep nodes stable across relayout (Tier-1 match).
        let mut w = NodeData::create_text_do_not_use_without_block_level_wrapper("widget")
            .with_key(0xA000u64 + i as u64);
        w.add_callback(
            EventFilter::Component(ComponentEventFilter::AfterMount),
            RefAny::new(counters.clone()),
            mount_cb.clone(),
        );
        body = body.with_child(Dom::create_from_data(w));
    }
    body
}

#[test]
fn lifecycle_callbacks_fire_through_headless_event_loop() {
    let counters = Counters::new();
    let mut window = make_window(counters.clone());

    // Frame 0: empty body diffs against an empty prior DOM; body has no lifecycle callbacks.
    window
        .regenerate_layout()
        .expect("frame 0 regenerate_layout");

    // Frame 1: A (AfterMount) + B (BeforeUnmount) mount; only A has a Mount callback.
    window
        .regenerate_layout()
        .expect("frame 1 regenerate_layout");
    assert_eq!(
        counters.mounts.load(Ordering::SeqCst),
        1,
        "frame 0→1: child A's AfterMount callback must fire exactly once (mount={}, unmount={}, \
         update={})",
        counters.mounts.load(Ordering::SeqCst),
        counters.unmounts.load(Ordering::SeqCst),
        counters.updates.load(Ordering::SeqCst),
    );
    assert_eq!(
        counters.unmounts.load(Ordering::SeqCst),
        0,
        "frame 0→1: nothing was removed yet, BeforeUnmount must not fire"
    );

    // Frame 2: remove A and B (+1 unmount from B) and add keyed C (+1 mount).
    window
        .regenerate_layout()
        .expect("frame 2 regenerate_layout");
    assert_eq!(
        counters.mounts.load(Ordering::SeqCst),
        2,
        "frame 1→2: C's AfterMount must fire (running mount total = 2). (mount={}, unmount={}, \
         update={})",
        counters.mounts.load(Ordering::SeqCst),
        counters.unmounts.load(Ordering::SeqCst),
        counters.updates.load(Ordering::SeqCst),
    );
    assert_eq!(
        counters.unmounts.load(Ordering::SeqCst),
        1,
        "frame 1→2: B's BeforeUnmount must fire exactly once"
    );

    // Frame 3: same keyed C with new text fires Updated via Tier-1 key match.
    window
        .regenerate_layout()
        .expect("frame 3 regenerate_layout");
    assert_eq!(
        counters.updates.load(Ordering::SeqCst),
        1,
        "frame 2→3: keyed text change on C must fire Updated exactly once. (mount={}, unmount={}, \
         update={})",
        counters.mounts.load(Ordering::SeqCst),
        counters.unmounts.load(Ordering::SeqCst),
        counters.updates.load(Ordering::SeqCst),
    );
    // No new Mount or Unmount on this frame.
    assert_eq!(counters.mounts.load(Ordering::SeqCst), 2);
    assert_eq!(counters.unmounts.load(Ordering::SeqCst), 1);
}

/// First-frame render diffs against an empty old DOM so `AfterMount` fires without a warm-up frame.
#[test]
fn after_mount_fires_on_initial_render_with_widget_in_first_dom() {
    let counters = Counters::new();
    // widget_count = 1 (frame starts at 0, max(1) -> 1).
    let mut window = make_window_with(counters.clone(), layout_cb_widgets_on_first_frame);

    // The initial `regenerate_layout` must fire `AfterMount` without a prior frame.
    window
        .regenerate_layout()
        .expect("initial regenerate_layout");

    assert_eq!(
        counters.mounts.load(Ordering::SeqCst),
        1,
        "initial render: the widget's AfterMount must fire on the very first frame (was 0 before \
         the initial-reconcile fix). mount={}, unmount={}",
        counters.mounts.load(Ordering::SeqCst),
        counters.unmounts.load(Ordering::SeqCst),
    );
}

/// Initial render mounts all `AfterMount`-wired nodes in the first DOM.
#[test]
fn initial_render_mounts_all_widgets_in_first_dom() {
    let counters = Counters::new();
    // Pre-seed `frame` (doubles as widget count in the layout cb) to 3.
    counters.frame.store(3, Ordering::SeqCst);
    let mut window = make_window_with(counters.clone(), layout_cb_widgets_on_first_frame);

    window
        .regenerate_layout()
        .expect("initial regenerate_layout");

    assert_eq!(
        counters.mounts.load(Ordering::SeqCst),
        3,
        "initial render: all 3 widgets' AfterMount must fire on the first frame. mount={}",
        counters.mounts.load(Ordering::SeqCst),
    );
}

/// Keyed nodes mounted on frame 0 do not re-fire `AfterMount` on an identical frame 1.
#[test]
fn initial_mount_does_not_refire_on_identical_relayout() {
    let counters = Counters::new();
    let mut window = make_window_with(counters.clone(), layout_cb_widgets_on_first_frame);

    window
        .regenerate_layout()
        .expect("frame 0 regenerate_layout");
    assert_eq!(
        counters.mounts.load(Ordering::SeqCst),
        1,
        "frame 0: AfterMount fires once"
    );

    // Identical DOM again: the keyed widget matches its prior node and does not remount.
    window
        .regenerate_layout()
        .expect("frame 1 regenerate_layout");
    assert_eq!(
        counters.mounts.load(Ordering::SeqCst),
        1,
        "frame 1 (identical DOM): AfterMount must NOT fire a second time (mount={})",
        counters.mounts.load(Ordering::SeqCst),
    );
}

/// Layout callback for the refresh test: same DOM every call (one keyed node
/// wired to AfterMount), so a second regeneration cannot re-fire the mount by
/// accident. `frame` counts how many times layout actually ran.
extern "C" fn layout_cb_counting(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let counters = match data.downcast_ref::<Counters>() {
        Some(c) => c.clone(),
        None => return Dom::create_body(),
    };
    counters.frame.fetch_add(1, Ordering::SeqCst);

    let cb = Callback {
        cb: on_mount_asking_for_refresh,
        ctx: azul_core::refany::OptionRefAny::None,
    }
    .to_core();
    let mut w = NodeData::create_text_do_not_use_without_block_level_wrapper("widget")
        .with_key(0xBEEF_0001u64);
    w.add_callback(
        EventFilter::Component(ComponentEventFilter::AfterMount),
        RefAny::new(counters.clone()),
        cb,
    );
    Dom::create_body().with_child(Dom::create_from_data(w))
}

/// `AfterMount` callback that returns `Update::RefreshDom` on its first invocation only.
extern "C" fn on_mount_asking_for_refresh(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(c) = data.downcast_ref::<Counters>() {
        let n = c.mounts.fetch_add(1, Ordering::SeqCst);
        if n == 0 {
            return Update::RefreshDom;
        }
    }
    Update::DoNothing
}

/// `AfterMount` returning `Update::RefreshDom` must trigger another layout pass
/// (`dispatch_pending_lifecycle_events` return value must not be discarded).
#[test]
fn a_mount_callback_asking_for_refresh_gets_another_layout_pass() {
    let counters = Counters::new();
    let mut window = make_window_with(counters.clone(), layout_cb_counting);

    window
        .regenerate_layout()
        .expect("regenerate_layout must succeed");

    let mounts = counters.mounts.load(Ordering::SeqCst);
    let frames = counters.frame.load(Ordering::SeqCst);

    assert!(
        mounts >= 1,
        "the AfterMount callback never fired, so this test proves nothing about its return value \
         (mounts={mounts}, layout passes={frames})",
    );
    assert!(
        frames >= 2,
        "an AfterMount callback returned Update::RefreshDom and NO second layout pass happened: \
         layout ran {frames} time(s). dispatch_pending_lifecycle_events' return value is being \
         discarded — its doc says the caller should regenerate again.",
    );
}

/// System theme changes must update window state and request regeneration
/// (behavioral counterpart to `backend_feature_parity`).
#[test]
fn a_theme_switch_changes_the_theme_and_requests_a_frame() {
    use azul_core::window::DarkLightMode;

    if azul_css::dynamic_selector::mode_pinned_by_env().is_some() {
        return; // AZ_MODE overrides desktop theme changes.
    }
    let counters = Counters::new();
    let mut window = make_window(counters);
    window
        .regenerate_layout()
        .expect("regenerate_layout must succeed");

    let before = window.common.current_window_state().mode;
    let switch_to = match before {
        DarkLightMode::Dark => DarkLightMode::Light,
        DarkLightMode::Light => DarkLightMode::Dark,
    };

    assert!(
        window.set_system_theme(switch_to),
        "set_system_theme reported no change while switching from {before:?} to {switch_to:?}",
    );
    assert_eq!(
        window.common.current_window_state().mode,
        switch_to,
        "the window kept its old theme after a switch, so prefers-color-scheme styling would \
         still evaluate against {before:?}",
    );
    assert!(
        window.common.regeneration_pending(),
        "a theme switch requested no regeneration, so the new theme would not reach the screen \
         until something else happened to ask for a frame",
    );
}

/// Setting the already-active theme must be a no-op so polling backends do not relayout every frame.
#[test]
fn re_asserting_the_current_theme_costs_nothing() {
    let counters = Counters::new();
    let mut window = make_window(counters);
    window
        .regenerate_layout()
        .expect("regenerate_layout must succeed");

    let current = window.common.current_window_state().mode;
    // Retire whatever the initial layout raised, so the assertion below is about
    // the no-op switch and not about leftover startup state.
    let epoch = window.common.regen_epoch();
    window.common.clear_regeneration_unless_reraised(epoch);

    assert!(
        !window.set_system_theme(current),
        "set_system_theme reported a change when handed the theme already in effect",
    );
    assert!(
        !window.common.regeneration_pending(),
        "a no-op theme switch requested a regeneration — a backend that re-asserts the current \
         theme each frame would relayout forever",
    );
}

/// `WindowCreateOptions::mode` seeds the initial window theme across backends.
#[test]
fn window_create_options_theme_seeds_the_initial_window_theme() {
    use azul_core::window::{OptionDarkLightMode, DarkLightMode};

    if azul_css::dynamic_selector::mode_pinned_by_env().is_some() {
        return; // AZ_MODE overrides the initial mode request.
    }

    let counters = Counters::new();
    let fc_cache = Arc::new(FcFontCache::default());
    let app_data = Arc::new(RefCell::new(RefAny::new(counters)));
    let icon_provider = SharedIconProvider::from_handle(IconProviderHandle::default());

    let mut options = WindowCreateOptions::default();
    options.window_state.layout_callback = LayoutCallback {
        cb: layout_cb,
        ctx: azul_core::refany::OptionRefAny::None,
    };
    // Options mode overrides the default LightMode in window_state.
    options.mode = OptionDarkLightMode::Some(DarkLightMode::Dark);

    let window = HeadlessWindow::new(
        options,
        app_data,
        azul::desktop::shell2::common::event::SharedUndoManager::new(),
        AppConfig::default(),
        icon_provider,
        fc_cache,
        None,
    )
    .expect("HeadlessWindow construction must succeed");

    assert_eq!(
        window.common.current_window_state().mode,
        DarkLightMode::Dark,
        "the requested theme must seed the window at creation"
    );
}

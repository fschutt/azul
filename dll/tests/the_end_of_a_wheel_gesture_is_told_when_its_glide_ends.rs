//! The end of a wheel gesture is told to the box under the pointer when its glide ends, with no
//! input after it.
//!
//! A discrete wheel reports no end of its own: the physics timer that glides the box to its target
//! closes the gesture when it runs dry (`CallbackChange::SettleScrollGesture`). The end is an event
//! (`HoverEventFilter::ScrollEnd`), and an event is told by a pass - which that timer does not run: the
//! end waited for the next input (a pointer move), and a list that renders the rows in view once a
//! scroll settled showed blank rows until then. Driven through the window's own loop turn
//! (`HeadlessWindow::pump_once`: injected events, then the timers), the way the shells run.

use std::{
    cell::RefCell,
    sync::{Arc, Mutex},
};

use azul::desktop::shell2::{
    common::event::{PlatformWindow, SharedUndoManager},
    headless::{HeadlessEvent, HeadlessWindow},
};
use azul_core::{
    callbacks::{LayoutCallback, LayoutCallbackInfo, Update},
    dom::{Dom, DomId, NodeId},
    events::{EventFilter, HoverEventFilter},
    geom::LogicalSize,
    icon::{IconProviderHandle, SharedIconProvider},
    refany::{OptionRefAny, RefAny},
    resources::AppConfig,
};
use azul_layout::{
    callbacks::{Callback, CallbackInfo},
    window_state::WindowCreateOptions,
};
use rust_fontconfig::FcFontCache;

/// How often the box was told that a gesture started and that one ended.
#[derive(Default)]
struct Told {
    started: u32,
    ended: u32,
}

#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Told>>);

impl Shared {
    fn told(&self) -> (u32, u32) {
        let told = self.0.lock().unwrap_or_else(|e| e.into_inner());
        (told.started, told.ended)
    }
}

extern "C" fn a_gesture_started(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(shared) = data.downcast_ref::<Shared>() {
        shared.0.lock().unwrap_or_else(|e| e.into_inner()).started += 1;
    }
    Update::DoNothing
}

extern "C" fn a_gesture_ended(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(shared) = data.downcast_ref::<Shared>() {
        shared.0.lock().unwrap_or_else(|e| e.into_inner()).ended += 1;
    }
    Update::DoNothing
}

/// `body > div` (300 x 200 at the origin, scrolls, hears the start and the end of a gesture) >
/// `div` (300 x 2000).
extern "C" fn layout(data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let the_box = Dom::create_div()
        .with_css("width: 300px; height: 200px; overflow-y: scroll;")
        .with_child(Dom::create_div().with_css("width: 300px; height: 2000px;"))
        .with_callback(
            EventFilter::Hover(HoverEventFilter::ScrollStart),
            data.clone(),
            Callback {
                cb: a_gesture_started,
                ctx: OptionRefAny::None,
            }
            .to_core(),
        )
        .with_callback(
            EventFilter::Hover(HoverEventFilter::ScrollEnd),
            data,
            Callback {
                cb: a_gesture_ended,
                ctx: OptionRefAny::None,
            }
            .to_core(),
        );
    Dom::create_body()
        .with_css("margin: 0px;")
        .with_child(the_box)
}

fn window(shared: Shared) -> HeadlessWindow {
    let mut options = WindowCreateOptions::default();
    options.window_state.size.dimensions = LogicalSize {
        width: 400.0,
        height: 400.0,
    };
    options.window_state.layout_callback = LayoutCallback {
        cb: layout,
        ctx: OptionRefAny::None,
    };

    HeadlessWindow::new(
        options,
        Arc::new(RefCell::new(RefAny::new(shared))),
        SharedUndoManager::new(),
        AppConfig::default(),
        SharedIconProvider::from_handle(IconProviderHandle::default()),
        Arc::new(FcFontCache::default()),
        None,
    )
    .expect("HeadlessWindow construction must succeed")
}

/// How far the box (the first child of the body) has scrolled.
fn scrolled(window: &HeadlessWindow) -> f32 {
    window
        .common
        .layout_window
        .as_ref()
        .and_then(|lw| {
            lw.scroll_manager
                .get_current_offset(DomId::ROOT_ID, NodeId::new(1))
        })
        .map_or(0.0, |offset| offset.y)
}

#[test]
fn the_end_of_a_wheel_gesture_is_told_when_its_glide_ends() {
    let shared = Shared::default();
    let mut window = window(shared.clone());
    window.regenerate_layout().expect("initial layout");

    // The pointer over the box, then a wheel step towards the user (the test driver's: a velocity
    // that the physics timer lets run out).
    window.inject_event(HeadlessEvent::MouseMove { x: 40.0, y: 30.0 });
    window.pump_once(false);
    window.inject_event(HeadlessEvent::Scroll {
        delta_x: 0.0,
        delta_y: -10.0,
    });
    window.pump_once(false);
    assert_eq!(
        shared.told(),
        (1, 0),
        "the wheel starts a gesture for the box under the pointer, and it has not ended"
    );

    // Nothing but the clock moves: the glide runs, and when it is over the box is told.
    let mut ended_after = None;
    for turn in 1..=600_u32 {
        let _ = azul_core::task::advance_test_clock_ms(16);
        window.pump_once(false);
        if shared.told().1 > 0 {
            ended_after = Some(turn);
            break;
        }
    }
    let at = scrolled(&window);
    azul_core::task::reset_test_clock();

    let turn = ended_after.expect("the glide ended and the box was never told, with no input after it");
    assert!(turn > 1, "the end comes when the glide is over, not at once (turn {turn})");
    assert!(at > 0.0, "the wheel scrolled the box before its gesture ended: {at}");

    // Once, and not again by the turns that follow.
    for _ in 0..10 {
        let _ = azul_core::task::advance_test_clock_ms(16);
        window.pump_once(false);
    }
    azul_core::task::reset_test_clock();
    assert_eq!(shared.told(), (1, 1), "one start and one end for the one gesture");
}

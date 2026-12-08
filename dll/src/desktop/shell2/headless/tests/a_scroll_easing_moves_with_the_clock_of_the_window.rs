//! A scroll easing (a smooth `scroll_into_view`, the glide of a key that scrolls a box) is moved by the frame of a window, on the
//! engine's clock. The headless window moved it never: a scripted `wait` or `wait_settled` waited for a box that stayed where it
//! began, and so did every scripted tick (`CallbackChange::TickAnimations`).

use azul_core::{
    dom::{DomId, NodeId},
    events::{EasingFunction, ProcessEventResult},
    task::{Duration, Instant, SystemTimeDiff},
};
use azul_layout::callbacks::CallbackChange;

use super::*;
use crate::desktop::shell2::common::event::PlatformWindow;

/// The scroll box: 300 x 200, over 1000 px of content.
extern "C" fn page_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    Dom::create_body().with_css("margin: 0;").with_child(
        Dom::create_div()
            .with_class("page".into())
            .with_css("width: 300px; height: 200px; overflow-y: auto;")
            .with_child(Dom::create_div().with_css("height: 1000px;")),
    )
}

/// The length of the glide the tests start, in ms.
const GLIDE_MS: u64 = 300;

/// A settled window on a frozen test clock, with a linear glide of the box to 400 px just started.
fn gliding_window() -> (HeadlessWindow, NodeId) {
    azul_core::task::reset_test_clock();
    azul_core::task::freeze_test_clock();
    let state = Arc::new(RefCell::new(RefAny::new(())));
    let mut window = make_window_with(&state, page_layout);
    window.regenerate_layout().expect("initial layout");
    window.regenerate_layout().expect("settle");
    let _ = window.common.take_regeneration();
    let page = node_with_class(&window, "page").expect("the page box is laid out");
    let lw = window.common.layout_window.as_mut().expect("layout window");
    lw.scroll_manager.scroll_to(
        DomId::ROOT_ID,
        page,
        LogicalPosition::new(0.0, 400.0),
        Duration::System(SystemTimeDiff::from_millis(GLIDE_MS)),
        EasingFunction::Linear,
        Instant::now(),
    );
    assert!(lw.scroll_manager.has_active_animations(), "premise: the glide runs");
    (window, page)
}

fn offset_y(window: &HeadlessWindow, page: NodeId) -> f32 {
    window
        .common
        .layout_window
        .as_ref()
        .expect("layout window")
        .scroll_manager
        .get_current_offset(DomId::ROOT_ID, page)
        .map_or(f32::NAN, |o| o.y)
}

fn gliding(window: &HeadlessWindow) -> bool {
    window
        .common
        .layout_window
        .as_ref()
        .is_some_and(|lw| lw.scroll_manager.has_active_animations())
}

/// A scripted tick (`tick_ms`, `wait_settled`) moves the glide to where the clock the scenario moved puts it, and asks for the
/// frame that shows it.
#[test]
fn a_scripted_tick_moves_the_glide() {
    let (mut window, page) = gliding_window();

    let _ = azul_core::task::advance_test_clock_ms(GLIDE_MS / 2);
    let tier = PlatformWindow::apply_user_change(
        &mut window,
        &CallbackChange::TickAnimations {
            dt_micros: 16_667,
            steps: 1,
        },
    );
    assert!(
        tier >= ProcessEventResult::ShouldReRenderCurrentWindow,
        "the tick owes the frame that shows the move: {tier:?}"
    );
    assert!(
        (offset_y(&window, page) - 200.0).abs() < 0.5,
        "half of the glide, half of 400 px: {}",
        offset_y(&window, page)
    );

    let _ = azul_core::task::advance_test_clock_ms(GLIDE_MS / 2);
    let _ = PlatformWindow::apply_user_change(
        &mut window,
        &CallbackChange::TickAnimations {
            dt_micros: 16_667,
            steps: 1,
        },
    );
    assert!(
        (offset_y(&window, page) - 400.0).abs() < 0.5,
        "the glide landed: {}",
        offset_y(&window, page)
    );
    assert!(!gliding(&window), "no easing runs once it has landed: `wait_settled` can end");
    azul_core::task::reset_test_clock();
}

/// A turn of the window's loop on a clock a scenario moved (a plain `wait`) moves the glide, and the window asks to be woken
/// for the next frame while it runs.
#[test]
fn a_turn_of_the_window_moves_the_glide() {
    let (mut window, page) = gliding_window();
    assert!(gliding(&window), "a glide that runs owes frames");

    let _ = azul_core::task::advance_test_clock_ms(GLIDE_MS / 2);
    window.pump_once(true);
    assert!(
        (offset_y(&window, page) - 200.0).abs() < 0.5,
        "half of the glide, half of 400 px: {}",
        offset_y(&window, page)
    );

    let _ = azul_core::task::advance_test_clock_ms(GLIDE_MS);
    window.pump_once(true);
    assert!(
        (offset_y(&window, page) - 400.0).abs() < 0.5,
        "the glide landed: {}",
        offset_y(&window, page)
    );
    assert!(!gliding(&window), "a landed glide owes no frame");
    azul_core::task::reset_test_clock();
}

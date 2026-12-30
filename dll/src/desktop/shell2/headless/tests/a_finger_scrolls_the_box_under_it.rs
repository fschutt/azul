//! A finger on the screen of a Linux tablet moved no list: Wayland and X11 told the page the finger and the mouse it is, and only
//! Android and iOS made a scroll of it. The way of a finger is one function (`first_finger::contact`), and this file walks it over
//! a list that is longer than its box.

use azul_core::{
    dom::{DomId, NodeId},
    geom::LogicalPosition,
    window::{TouchPoint, TouchToolType, PRIMARY_POINTER_SEAT},
};

use super::*;

/// The list: 300 x 200, over 1000 px of content.
extern "C" fn page(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    Dom::create_body().with_css("margin: 0;").with_child(
        Dom::create_div()
            .with_class("list".into())
            .with_css("width: 300px; height: 200px; overflow-y: auto;")
            .with_child(Dom::create_div().with_css("height: 1000px;")),
    )
}

/// A settled window on a frozen clock, and its list.
fn window_with_a_list() -> (HeadlessWindow, NodeId) {
    azul_core::task::reset_test_clock();
    azul_core::task::freeze_test_clock();
    let state = Arc::new(RefCell::new(RefAny::new(())));
    let mut window = make_window_with(&state, page);
    window.regenerate_layout().expect("initial layout");
    window.regenerate_layout().expect("settle");
    let _ = window.common.take_regeneration();
    let list = node_with_class(&window, "list").expect("the list is laid out");
    (window, list)
}

/// `ms` go by, a frame at a time.
fn wait(window: &mut HeadlessWindow, ms: u64) {
    for _ in 0..ms / 10 {
        let _ = azul_core::task::advance_test_clock_ms(10);
        let _ = window.process_timers_and_threads();
    }
}

/// The finger does something at `y`, 20 ms after what was before.
fn finger(window: &mut HeadlessWindow, phase: TouchPhase, y: f32) {
    wait(window, 20);
    window.touch(
        phase,
        TouchPoint {
            id: 0,
            seat_id: PRIMARY_POINTER_SEAT,
            position: LogicalPosition::new(50.0, y),
            force: 1.0,
            major: 0.0,
            minor: 0.0,
            orientation_rad: 0.0,
            tool_type: TouchToolType::Unknown,
        },
        MouseAfter::IsGone,
    );
}

/// It lands at `from` and moves to `to` in ten steps.
fn pull(window: &mut HeadlessWindow, from: f32, to: f32) {
    finger(window, TouchPhase::Began, from);
    for step in 1..=10_u8 {
        finger(
            window,
            TouchPhase::Moved,
            from + (to - from) * f32::from(step) / 10.0,
        );
    }
}

fn offset(window: &HeadlessWindow, list: NodeId) -> f32 {
    window
        .common
        .layout_window
        .as_ref()
        .and_then(|lw| lw.scroll_manager.get_current_offset(DomId::ROOT_ID, list))
        .map_or(0.0, |offset| offset.y)
}

/// The list goes with the finger, by its way beyond a tap, and stays where a finger that rested leaves it.
///
/// Mutation: no pan in `contact` (the list stays at 0).
#[test]
fn a_list_goes_with_the_finger_and_stays_where_it_is_left() {
    let (mut window, list) = window_with_a_list();
    pull(&mut window, 150.0, 50.0);
    wait(&mut window, 300);
    let pulled = offset(&window, list);
    assert!(
        (pulled - 92.0).abs() < 1.0,
        "100 px less the 8 of a tap: {pulled}"
    );
    finger(&mut window, TouchPhase::Ended, 50.0);
    wait(&mut window, 500);
    assert!(
        (offset(&window, list) - pulled).abs() < 1.0,
        "a finger that rested lets nothing roll"
    );

    // and back
    pull(&mut window, 50.0, 100.0);
    wait(&mut window, 300);
    let back = offset(&window, list);
    assert!(
        (back - (pulled - 42.0)).abs() < 1.0,
        "50 px less the 8: {back}"
    );
    finger(&mut window, TouchPhase::Ended, 100.0);
    azul_core::task::reset_test_clock();
}

/// A finger that lifts while it moves lets the list roll on, and the next finger that lands stops it.
///
/// Mutation: the lift told without the speed; or `TouchPhase::Began` that does not ask whether a list rolls.
#[test]
fn a_fast_finger_lets_the_list_roll_until_the_next_one_lands() {
    let (mut window, list) = window_with_a_list();
    pull(&mut window, 180.0, 80.0);
    finger(&mut window, TouchPhase::Ended, 80.0);
    wait(&mut window, 100);
    let rolls = offset(&window, list);
    assert!(rolls > 97.0, "further than the finger took it: {rolls}");
    finger(&mut window, TouchPhase::Began, 100.0);
    wait(&mut window, 50);
    let caught = offset(&window, list);
    wait(&mut window, 300);
    assert!(
        (offset(&window, list) - caught).abs() < 1.0,
        "the finger holds it"
    );
    finger(&mut window, TouchPhase::Ended, 100.0);
    azul_core::task::reset_test_clock();
}

/// The lift is further on than the last move was (a swipe whose moves the app was too slow to take).
///
/// Mutation: the way from the last move to the lift not asked for.
#[test]
fn the_way_up_to_the_lift_scrolls_too() {
    let (mut window, list) = window_with_a_list();
    finger(&mut window, TouchPhase::Began, 150.0);
    finger(&mut window, TouchPhase::Ended, 100.0);
    wait(&mut window, 500);
    let pulled = offset(&window, list);
    assert!(pulled > 41.0, "50 px less the 8 of a tap: {pulled}");
    azul_core::task::reset_test_clock();
}

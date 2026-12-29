//! A touch the system takes away (Android's `ACTION_CANCEL`, iOS's `touchesCancelled`: the shade, the back
//! gesture, a parent that intercepted) fires nothing: no click on what it was on, no long press, no drag of
//! the page or of a selection (`LayoutWindow::cancel_touch_gestures`, the call a shell makes for the cancel
//! instead of the release it would make of a lift).
//!
//! The engine derives no `TouchCancel` from the window state (a cancelled point and a lifted one are the
//! same delta), so each shell used to emulate it with what it had (the Android shell moves the pointer out
//! of the window); this is the one place that says what a cancel means for every recogniser the engine owns.

use std::time::{Duration, Instant};

use azul_core::{
    dom::{DomId, DomNodeId},
    events::{
        EventData, EventSource, EventType, KeyModifiers, MouseButton, MouseEventData,
        SyntheticEvent,
    },
    geom::LogicalPosition,
    id::NodeId,
    styled_dom::NodeHierarchyItemId,
    task::{Instant as CoreInstant, SystemTick},
    window::WindowPosition,
};
use azul_layout::window::LayoutWindow;
use rust_fontconfig::FcFontCache;

fn window() -> LayoutWindow {
    LayoutWindow::new(FcFontCache::default()).expect("a window")
}

fn at(base: Instant, ms: u64) -> CoreInstant {
    (base + Duration::from_millis(ms)).into()
}

fn finger_down(lw: &mut LayoutWindow, base: Instant, p: LogicalPosition) {
    lw.gesture_drag_manager
        .start_input_session(p, at(base, 0), 0x01, WindowPosition::Uninitialized, p);
}

/// Held 600 ms without moving, a touch is a long press; cancelled, it was never one.
///
/// Mutation: `cancel_touch_gestures` without `cancel_current_session` (the session stays live): the premise's
/// answer stays after the cancel.
#[test]
fn a_touch_cancelled_while_held_is_no_long_press() {
    let mut lw = window();
    let base = Instant::now();
    finger_down(&mut lw, base, LogicalPosition::new(50.0, 50.0));
    let _ = lw.gesture_drag_manager.record_hold_sample(at(base, 600));
    assert!(
        lw.gesture_drag_manager.detect_long_press().is_some(),
        "premise: a touch held for 600 ms is a long press"
    );

    lw.cancel_touch_gestures();

    assert!(lw.gesture_drag_manager.detect_long_press().is_none());
}

/// Moved 30 px, a touch is a drag; cancelled, it was never one (no drag of the page follows).
#[test]
fn a_touch_cancelled_after_a_pan_is_no_drag() {
    let mut lw = window();
    let base = Instant::now();
    let p = LogicalPosition::new(50.0, 50.0);
    finger_down(&mut lw, base, p);
    let q = LogicalPosition::new(80.0, 50.0);
    let _ = lw.gesture_drag_manager.record_input_sample(q, at(base, 100), 0x01, q);
    assert!(
        lw.gesture_drag_manager.detect_drag().is_some(),
        "premise: a touch moved 30 px is a drag"
    );

    lw.cancel_touch_gestures();

    assert!(lw.gesture_drag_manager.detect_drag().is_none());
}

/// The shell releases a cancelled touch over nothing, so the release is aimed at the root of the page. It is no
/// click, and the node that was pressed still hears it: a slider that never heard its release went on with
/// every move of the pointer.
///
/// Mutation: `cancel_touch_gestures` that forgets the press target: the pressed node hears no release.
#[test]
fn the_release_of_a_cancelled_touch_is_no_click_and_the_pressed_node_hears_it() {
    let mut lw = window();
    let target = DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(3))),
    };
    let root = DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::ZERO)),
    };
    let left_button = |event_type: EventType, on: DomNodeId, buttons: u8| {
        SyntheticEvent::new(
            event_type,
            EventSource::User,
            on,
            CoreInstant::Tick(SystemTick { tick_counter: 0 }),
            EventData::Mouse(MouseEventData {
                position: LogicalPosition::new(50.0, 50.0),
                button: MouseButton::Left,
                buttons,
                modifiers: KeyModifiers::default(),
                ..Default::default()
            }),
        )
    };
    let mut events = vec![left_button(EventType::MouseDown, target, 1)];
    lw.hover_manager.apply_press_target_capture(&mut events, &|_, _| true);
    assert_eq!(
        lw.hover_manager.press_target(MouseButton::Left),
        Some(target),
        "premise: the press is on file"
    );

    lw.cancel_touch_gestures();
    let mut events = vec![left_button(EventType::MouseUp, root, 0)];
    lw.hover_manager
        .apply_press_target_capture(&mut events, &|_, _| false);

    let of = |event_type: EventType| {
        events
            .iter()
            .filter(|e| e.event_type == event_type)
            .collect::<Vec<_>>()
    };
    assert!(
        of(EventType::Click).is_empty(),
        "a cancelled touch clicks nothing"
    );
    assert!(
        of(EventType::MouseUp).iter().any(|e| e.target == target),
        "the pressed node hears its release"
    );
    assert_eq!(
        lw.hover_manager.press_target(MouseButton::Left),
        None,
        "the press is over"
    );
}

/// A press on selectable text latches the anchor of a selection drag; a cancel lets go of it, so no later
/// move extends a selection from where the touch landed.
#[test]
fn a_touch_cancelled_lets_go_of_the_anchor_of_a_selection_drag() {
    let mut lw = window();
    lw.text_selection_drag_anchor = Some(LogicalPosition::new(12.0, 8.0));

    lw.cancel_touch_gestures();

    assert_eq!(lw.text_selection_drag_anchor, None);
}

/// A cancel with nothing pending is harmless, and twice is as good as once.
#[test]
fn a_cancel_with_nothing_pending_changes_nothing() {
    let mut lw = window();
    lw.cancel_touch_gestures();
    lw.cancel_touch_gestures();
    assert!(lw.gesture_drag_manager.detect_drag().is_none());
    assert!(lw.gesture_drag_manager.detect_long_press().is_none());
    assert_eq!(lw.hover_manager.press_target(MouseButton::Left), None);
}

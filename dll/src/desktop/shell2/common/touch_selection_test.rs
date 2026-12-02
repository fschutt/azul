//! Unit tests for drag-based text selection initiation by contact tool type.

use azul_core::{
    geom::LogicalPosition,
    window::{TouchPoint, TouchToolType, PRIMARY_POINTER_SEAT},
};

use super::*;

fn contact(tool_type: TouchToolType) -> TouchPoint {
    TouchPoint {
        seat_id: PRIMARY_POINTER_SEAT,
        id: 0,
        position: LogicalPosition::new(10.0, 20.0),
        force: 0.5,
        major: 0.0,
        minor: 0.0,
        orientation_rad: 0.0,
        tool_type,
    }
}

static AT: Option<LogicalPosition> = Some(LogicalPosition { x: 10.0, y: 20.0 });

/// Finger drags scroll rather than drag-selecting text; touch selection starts via double-tap,
/// long press, or handle drag.
///
/// Mutation: latching the selection anchor for any press on selectable text regardless of tool type.
#[test]
fn a_finger_that_presses_on_text_does_not_start_a_selection_drag() {
    assert_eq!(press_selection_anchor(true, false, true, AT), None);
    assert_eq!(press_selection_anchor(true, false, false, AT), AT, "a mouse press on text does");
}

/// Pressing a selection handle latches the anchor even when no text lies directly beneath it.
///
/// Mutation: dropping the handle exemption alongside the text rule.
#[test]
fn a_finger_that_presses_a_selection_handle_drags_it() {
    assert_eq!(press_selection_anchor(false, true, true, AT), AT);
    assert_eq!(press_selection_anchor(true, true, true, AT), AT);
    assert_eq!(press_selection_anchor(false, true, false, AT), AT);
}

/// Pressing outside selectable text or handles does not latch a selection anchor for touch or mouse.
#[test]
fn a_press_on_nothing_selectable_latches_nothing() {
    assert_eq!(press_selection_anchor(false, false, true, AT), None);
    assert_eq!(press_selection_anchor(false, false, false, AT), None);
}

/// `Finger` and `Unknown` (used by iOS and X11 touch streams) count as touch; `Mouse`, `Stylus`,
/// `Eraser`, and `Palm` do not.
///
/// Mutation: counting `Mouse` contacts in the touch stream as fingers.
#[test]
fn a_fingertip_and_an_unnamed_contact_are_fingers_a_mouse_and_a_stylus_are_not() {
    assert!(finger_is_down(&[contact(TouchToolType::Finger)]));
    assert!(finger_is_down(&[contact(TouchToolType::Unknown)]));
    assert!(!finger_is_down(&[contact(TouchToolType::Mouse)]));
    assert!(!finger_is_down(&[contact(TouchToolType::Stylus)]));
    assert!(!finger_is_down(&[contact(TouchToolType::Eraser)]));
    assert!(!finger_is_down(&[contact(TouchToolType::Palm)]));
    assert!(!finger_is_down(&[]), "no contact at all is a mouse");
    // a finger among others still counts
    assert!(finger_is_down(&[contact(TouchToolType::Stylus), contact(TouchToolType::Finger)]));
}

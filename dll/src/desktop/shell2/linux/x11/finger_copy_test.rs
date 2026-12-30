//! A finger and the server's copy of it, the pointer events, are one press.

use azul_core::window::{TouchPoint, TouchToolType, PRIMARY_POINTER_SEAT};

use super::*;

const DOWN: TouchPoint = TouchPoint {
    id: 7,
    seat_id: PRIMARY_POINTER_SEAT,
    position: LogicalPosition::new(40.0, 120.0),
    force: 0.5,
    major: 0.0,
    minor: 0.0,
    orientation_rad: 0.0,
    tool_type: TouchToolType::Unknown,
};

const COPY: c_int = defines::XIPointerEmulated;

/// Mutation: the copy of the press goes on to the mouse (one tap clicks twice), or the copy of the lift is dropped (after a menu
/// took the finger the button stays down, and no later tap clicks).
#[test]
fn the_copy_of_a_finger_that_is_down_presses_nothing_and_tells_its_lift() {
    let of = |evtype, detail| copy_of_the_finger(evtype, detail, COPY, Some(DOWN));
    assert_eq!(
        of(defines::XI_ButtonPress, 1),
        Some(FingerCopy::PressedAlready)
    );
    assert_eq!(
        of(defines::XI_Motion, 0),
        Some(FingerCopy::Did(TouchPhase::Moved, DOWN))
    );
    assert_eq!(
        of(defines::XI_ButtonRelease, 1),
        Some(FingerCopy::Did(TouchPhase::Ended, DOWN))
    );
}

/// In a window that follows no finger the copy is all that tells of it, so it has to press like a mouse.
///
/// Mutation: every event with `XIPointerEmulated` dropped (such a finger could press nothing).
#[test]
fn a_copy_without_a_finger_in_the_window_is_a_mouse() {
    for (evtype, detail) in [
        (defines::XI_ButtonPress, 1),
        (defines::XI_Motion, 0),
        (defines::XI_ButtonRelease, 1),
    ] {
        assert_eq!(copy_of_the_finger(evtype, detail, COPY, None), None);
    }
}

/// A real mouse goes on working while a finger is down, and so does a wheel, whose buttons 4 to 7 carry the flag of a copy.
#[test]
fn a_mouse_and_a_wheel_beside_the_finger_are_no_copy() {
    assert_eq!(
        copy_of_the_finger(defines::XI_ButtonPress, 1, 0, Some(DOWN)),
        None
    );
    assert_eq!(
        copy_of_the_finger(defines::XI_Motion, 0, 0, Some(DOWN)),
        None
    );
    for wheel in 4..=7 {
        assert_eq!(
            copy_of_the_finger(defines::XI_ButtonPress, wheel, COPY, Some(DOWN)),
            None,
            "button {wheel}"
        );
    }
}

/// The server marks the one touch that is the mouse. A second finger and a finger on a touchpad are not marked.
#[test]
fn only_the_touch_that_the_server_marks_presses() {
    assert_eq!(
        toucher_of(defines::XITouchEmulatingPointer),
        Toucher::Finger
    );
    assert_eq!(toucher_of(0), Toucher::PressesNothing);
}

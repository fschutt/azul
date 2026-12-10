//! The lift of a contact is a sample of its own: a pan owes it a move when it lies away from where the pan was fed.
//! No window, no clock.

use super::*;

fn finger(down: (f32, f32)) -> TapSlop {
    let mut tap = TapSlop::default();
    tap.down(true, down, TOUCH_SLOP_DP);
    tap
}

/// An injected swipe on a slow app: the finger went down, no move came through, and the lift is at the end of the path.
/// The lift is the move that starts the pan.
///
/// Mutation: a lift with no move before it was a tap that clicked where the finger landed (`adb shell input swipe` of
/// the QA moved the page by 3 dp for a path of 366 dp).
#[test]
fn a_lift_far_from_the_landing_with_no_move_before_it_owes_the_pan_a_move() {
    let tap = finger((16.0, 640.0));
    assert!(tap.lift_owes_a_move((16.0, 274.0), Some((16.0, 640.0))));
}

/// A swipe that lost the end of its path: the moves stopped part of the way, the lift is at the end.
#[test]
fn a_lift_beyond_the_last_move_of_a_pan_owes_the_pan_a_move() {
    let mut tap = finger((16.0, 640.0));
    let Move::Start { .. } = tap.moved((16.0, 520.0)) else {
        panic!("a move of 120 dp starts the pan");
    };
    assert!(tap.lift_owes_a_move((16.0, 274.0), Some((16.0, 520.0))));
}

/// A finger that rests when it lifts: the lift is where the last move was, nothing is owed.
///
/// Mutation: a move after every lift (each tap and each pan would run one more event pass).
#[test]
fn a_lift_where_the_last_move_was_owes_nothing() {
    let mut tap = finger((16.0, 640.0));
    let _ = tap.moved((16.0, 520.0));
    assert!(!tap.lift_owes_a_move((16.0, 520.0), Some((16.0, 520.0))));
    assert!(!tap.lift_owes_a_move((16.2, 520.2), Some((16.0, 520.0))), "a fifth of a dp is the same place");
}

/// A tap that wobbles inside the slop stays a tap: no move is made for it, so the click stays at the landing.
#[test]
fn a_lift_inside_the_slop_of_a_tap_owes_nothing() {
    let tap = finger((100.0, 200.0));
    assert!(!tap.lift_owes_a_move((104.0, 203.0), Some((100.0, 200.0))));
    // exactly the slop is still a tap, as the moves of `moved` read it
    assert!(!tap.lift_owes_a_move((108.0, 200.0), Some((100.0, 200.0))));
    assert!(tap.lift_owes_a_move((108.1, 200.0), Some((100.0, 200.0))), "a hair past the slop starts the pan");
}

/// A mouse or a stylus has no slop: its lift at a new place is a move like any other.
#[test]
fn a_lift_of_a_contact_without_slop_owes_the_move_to_where_it_lifted() {
    let mut tap = TapSlop::default();
    tap.down(false, (10.0, 10.0), TOUCH_SLOP_DP);
    assert!(tap.lift_owes_a_move((10.0, 90.0), Some((10.0, 10.0))));
}

/// No pan tracks the finger (a second finger, a lift after a cancel): nothing is owed, and a NaN position is no move.
#[test]
fn a_lift_nobody_tracks_or_with_no_position_owes_nothing() {
    let tap = finger((0.0, 0.0));
    assert!(!tap.lift_owes_a_move((0.0, 300.0), None));
    assert!(!tap.lift_owes_a_move((f32::NAN, f32::NAN), Some((0.0, 0.0))));
}

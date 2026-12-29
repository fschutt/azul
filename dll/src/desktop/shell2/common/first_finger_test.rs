//! The rules of the first finger without a window. What they do to a real page is in
//! `headless/tests/the_first_finger_is_the_mouse_of_its_window.rs`.

use super::*;

// What a phase does to the mouse (`mouse_plan`).

const LANDED: (f32, f32) = (40.0, 120.0);

/// Keeps the cursor anchored at the touchdown point inside touch slop to prevent finger jitter from scrolling or dropping taps.
#[test]
fn a_move_inside_the_slop_leaves_the_pointer_where_the_finger_landed() {
    let plan = mouse_plan(TouchPhase::Moved, true, Some(Move::Hold), None);
    assert_eq!(
        plan.cursor,
        CursorPlan::Stay,
        "the pointer stays at the landing point"
    );
    assert_eq!(plan.left_down, None);
    assert_eq!(
        plan.hit,
        HitPlan::Keep,
        "the hit test of the landing point stands"
    );
}

#[test]
fn the_move_that_crosses_the_slop_and_every_move_after_it_carry_the_pointer() {
    for slop in [
        Some(Move::Start { delta: (3.0, 0.0) }),
        Some(Move::Follow),
        None,
    ] {
        let plan = mouse_plan(TouchPhase::Moved, true, slop, None);
        assert_eq!(plan.cursor, CursorPlan::Follow, "{slop:?}");
        assert_eq!(plan.hit, HitPlan::AtCursor, "{slop:?}");
    }
}

#[test]
fn a_tap_lifts_as_a_click_where_the_finger_landed_not_where_the_jitter_left_it() {
    let plan = mouse_plan(
        TouchPhase::Ended,
        true,
        None,
        Some(Lift::Click { at: Some(LANDED) }),
    );
    assert_eq!(plan.left_down, Some(false));
    assert_eq!(plan.cursor, CursorPlan::At(LANDED));
    assert_eq!(plan.hit, HitPlan::AtCursor);
}

/// Touch has no hover: a finger that tapped is gone, and the control it tapped must not keep its hover face (the
/// phone showed the hovered face on the tapped button until another touch landed elsewhere). The click is delivered
/// first, then the pointer leaves. A pan, a cancelled gesture (the pointer leaves with them) and a contact the slop
/// does not apply to (a stylus still points where it is) do not ask for it.
///
/// Mutation: `leaves_after` true for every lift (a stylus lost its hover under the pen after each click).
#[test]
fn a_finger_that_tapped_leaves_no_hover_behind_it() {
    let tap = mouse_plan(
        TouchPhase::Ended,
        true,
        None,
        Some(Lift::Click { at: Some(LANDED) }),
    );
    assert!(
        tap.leaves_after,
        "the tapped control is not hovered after the click"
    );
    for lift in [Some(Lift::Pan), Some(Lift::Click { at: None }), None] {
        assert!(
            !mouse_plan(TouchPhase::Ended, true, None, lift).leaves_after,
            "{lift:?}"
        );
    }
    for phase in [TouchPhase::Began, TouchPhase::Moved, TouchPhase::Cancelled] {
        assert!(
            !mouse_plan(phase, true, None, None).leaves_after,
            "{phase:?}"
        );
    }
}

#[test]
fn a_contact_the_slop_does_not_apply_to_lifts_where_it_is() {
    let plan = mouse_plan(
        TouchPhase::Ended,
        true,
        None,
        Some(Lift::Click { at: None }),
    );
    assert_eq!(plan.left_down, Some(false));
    assert_eq!(plan.cursor, CursorPlan::Follow);
    assert_eq!(plan.hit, HitPlan::AtCursor);
}

/// Lifting after a pan releases the mouse off-target (`HitTest::Nowhere`) without triggering a click.
#[test]
fn the_lift_of_a_pan_is_no_click() {
    let plan = mouse_plan(TouchPhase::Ended, true, None, Some(Lift::Pan));
    assert_eq!(plan.left_down, Some(false));
    assert_eq!(plan.cursor, CursorPlan::Leave);
    assert_eq!(plan.hit, HitPlan::Nowhere);
}

/// `touchesCancelled:` releases the button off-target (`HitPlan::Nowhere`) so system-aborted gestures never click.
#[test]
fn a_cancelled_gesture_releases_the_button_over_nothing() {
    let plan = mouse_plan(TouchPhase::Cancelled, true, None, None);
    assert_eq!(plan.left_down, Some(false));
    assert_eq!(plan.cursor, CursorPlan::Leave);
    assert_eq!(plan.hit, HitPlan::Nowhere);
}

#[test]
fn the_first_finger_presses_and_a_second_finger_is_nothing_to_the_mouse() {
    let first = mouse_plan(TouchPhase::Began, true, None, None);
    assert_eq!(
        first,
        MousePlan {
            left_down: Some(true),
            cursor: CursorPlan::Follow,
            hit: HitPlan::AtCursor,
            leaves_after: false
        }
    );
    for phase in [
        TouchPhase::Began,
        TouchPhase::Moved,
        TouchPhase::Ended,
        TouchPhase::Cancelled,
    ] {
        let other = mouse_plan(phase, false, None, None);
        assert_eq!(
            other,
            MousePlan {
                left_down: None,
                cursor: CursorPlan::Stay,
                hit: HitPlan::Keep,
                leaves_after: false
            },
            "{phase:?} of a finger that is not the primary"
        );
    }
}

// Which finger is the first, and what it does from its landing to its lift (`FirstFinger::step`).

const A: u64 = 0xA;
const B: u64 = 0xB;
const C: u64 = 0xC;

fn finger(key: u64, x: f32, y: f32) -> FingerAt {
    FingerAt {
        key,
        at: LogicalPosition::new(x, y),
        is: Toucher::Finger,
    }
}

/// One event of the primary seat: `down` is how many fingers are down before and after it.
fn event(phase: TouchPhase, fingers: &[FingerAt], down: (usize, usize)) -> FingerEvent<'_> {
    FingerEvent {
        seat_id: PRIMARY_POINTER_SEAT,
        phase,
        fingers,
        down_before: down.0,
        down_after: down.1,
        slop: TOUCH_SLOP_DP,
        mouse_after: MouseAfter::IsGone,
    }
}

/// No list rolls.
fn still() -> bool {
    false
}

#[test]
fn a_finger_that_trembles_is_a_tap_where_it_landed() {
    let mut first = FirstFinger::default();
    let down = first.step(
        &event(TouchPhase::Began, &[finger(A, 10.0, 10.0)], (0, 1)),
        still,
    );
    assert_eq!(down.mouse.left_down, Some(true));
    assert!(first.is_down());
    let moved = first.step(
        &event(TouchPhase::Moved, &[finger(A, 13.0, 10.0)], (1, 1)),
        still,
    );
    assert_eq!(moved.slop_move, Some(Move::Hold));
    assert_eq!(moved.mouse.cursor, CursorPlan::Stay);
    let up = first.step(
        &event(TouchPhase::Ended, &[finger(A, 14.0, 11.0)], (1, 0)),
        still,
    );
    assert_eq!(up.mouse.left_down, Some(false));
    assert_eq!(up.mouse.cursor, CursorPlan::At((10.0, 10.0)));
    assert!(up.mouse.leaves_after);
    assert!(!first.is_down());
}

#[test]
fn a_finger_that_scrolls_lifts_without_a_click() {
    let mut first = FirstFinger::default();
    let _ = first.step(
        &event(TouchPhase::Began, &[finger(A, 10.0, 10.0)], (0, 1)),
        still,
    );
    let moved = first.step(
        &event(TouchPhase::Moved, &[finger(A, 10.0, 40.0)], (1, 1)),
        still,
    );
    assert!(
        matches!(moved.slop_move, Some(Move::Start { .. })),
        "{:?}",
        moved.slop_move
    );
    // Back to where it landed: it scrolled, and stays no tap.
    let _ = first.step(
        &event(TouchPhase::Moved, &[finger(A, 10.0, 10.0)], (1, 1)),
        still,
    );
    let up = first.step(
        &event(TouchPhase::Ended, &[finger(A, 10.0, 10.0)], (1, 0)),
        still,
    );
    assert_eq!(up.mouse.left_down, Some(false));
    assert_eq!(up.mouse.hit, HitPlan::Nowhere);
}

/// Two fingers are down, the first lifts and the second stays; a third lands. The mouse does not jump to the third one, and
/// nothing it does presses a button. When all have lifted, the next one is a first finger again.
#[test]
fn a_finger_that_lands_while_another_is_down_is_never_the_first() {
    let nothing = |told: Told| {
        assert_eq!(told.mouse.left_down, None);
        assert_eq!(told.mouse.cursor, CursorPlan::Stay);
        assert_eq!(told.first_at, None);
    };
    let mut first = FirstFinger::default();
    let _ = first.step(
        &event(TouchPhase::Began, &[finger(A, 10.0, 10.0)], (0, 1)),
        still,
    );
    nothing(first.step(
        &event(TouchPhase::Began, &[finger(B, 90.0, 90.0)], (1, 2)),
        still,
    ));
    nothing(first.step(
        &event(TouchPhase::Moved, &[finger(B, 95.0, 90.0)], (2, 2)),
        still,
    ));
    let up = first.step(
        &event(TouchPhase::Ended, &[finger(A, 10.0, 10.0)], (2, 1)),
        still,
    );
    assert_eq!(
        up.mouse.left_down,
        Some(false),
        "the first finger lifted, though another is down"
    );
    nothing(first.step(
        &event(TouchPhase::Began, &[finger(C, 50.0, 50.0)], (1, 2)),
        still,
    ));
    nothing(first.step(
        &event(TouchPhase::Ended, &[finger(B, 95.0, 90.0)], (2, 1)),
        still,
    ));
    nothing(first.step(
        &event(TouchPhase::Ended, &[finger(C, 50.0, 50.0)], (1, 0)),
        still,
    ));
    let next = first.step(
        &event(TouchPhase::Began, &[finger(C, 50.0, 50.0)], (0, 1)),
        still,
    );
    assert_eq!(next.mouse.left_down, Some(true));
}

/// Two fingers that land in one event (iOS tells them so): the first of them.
#[test]
fn of_two_fingers_that_land_together_one_presses() {
    let mut first = FirstFinger::default();
    let two = [finger(B, 10.0, 10.0), finger(C, 60.0, 10.0)];
    let down = first.step(&event(TouchPhase::Began, &two, (0, 2)), still);
    assert_eq!(down.first_at, Some(LogicalPosition::new(10.0, 10.0)));
    let up = first.step(&event(TouchPhase::Ended, &two, (2, 0)), still);
    assert_eq!(up.mouse.cursor, CursorPlan::At((10.0, 10.0)));
}

/// A finger that stops a rolling list presses nothing, and it takes the list along from its first move. A pen presses.
#[test]
fn a_finger_that_stops_a_rolling_list_presses_nothing() {
    let mut first = FirstFinger::default();
    let down = first.step(
        &event(TouchPhase::Began, &[finger(A, 10.0, 10.0)], (0, 1)),
        || true,
    );
    assert_ne!(down.mouse.left_down, Some(true));
    let moved = first.step(
        &event(TouchPhase::Moved, &[finger(A, 10.0, 11.0)], (1, 1)),
        still,
    );
    assert_eq!(moved.slop_move, Some(Move::Follow));
    let up = first.step(
        &event(TouchPhase::Ended, &[finger(A, 10.0, 11.0)], (1, 0)),
        still,
    );
    assert_eq!(up.mouse.hit, HitPlan::Nowhere);

    let mut pen = FirstFinger::default();
    let tip = FingerAt {
        is: Toucher::Pointer,
        ..finger(A, 10.0, 10.0)
    };
    let down = pen.step(&event(TouchPhase::Began, &[tip], (0, 1)), || true);
    assert_eq!(down.mouse.left_down, Some(true));
}

/// A second finger that lands does not stop a list that rolls: only the first is asked.
#[test]
fn only_the_first_finger_stops_a_rolling_list() {
    let mut first = FirstFinger::default();
    let _ = first.step(
        &event(TouchPhase::Began, &[finger(A, 10.0, 10.0)], (0, 1)),
        still,
    );
    let _ = first.step(
        &event(TouchPhase::Began, &[finger(B, 90.0, 90.0)], (1, 2)),
        || panic!("the second finger stopped the list"),
    );
}

/// A palm rests on the glass, or a finger on the touchpad: it presses nothing, and a finger that lands beside it is still the
/// first finger.
#[test]
fn a_finger_beside_a_resting_palm_is_the_first_finger() {
    let mut first = FirstFinger::default();
    let palm = FingerAt {
        is: Toucher::PressesNothing,
        ..finger(A, 200.0, 200.0)
    };
    let rests = first.step(&event(TouchPhase::Began, &[palm], (0, 1)), still);
    assert_eq!(rests.mouse.left_down, None);
    let down = first.step(
        &event(TouchPhase::Began, &[finger(B, 10.0, 10.0)], (1, 2)),
        still,
    );
    assert_eq!(down.mouse.left_down, Some(true));
    let up = first.step(
        &event(TouchPhase::Ended, &[finger(B, 10.0, 10.0)], (2, 1)),
        still,
    );
    assert_eq!(up.mouse.cursor, CursorPlan::At((10.0, 10.0)));
    let gone = first.step(&event(TouchPhase::Ended, &[palm], (1, 0)), still);
    assert_eq!(gone.mouse.left_down, None);
}

/// Nobody told the lift of the first finger. The button does not stay down once no finger is left, and the next finger is a
/// first finger again.
#[test]
fn a_lift_that_nobody_told_leaves_no_button_down() {
    let mut first = FirstFinger::default();
    let _ = first.step(
        &event(TouchPhase::Began, &[finger(A, 10.0, 10.0)], (0, 1)),
        still,
    );
    let _ = first.step(
        &event(TouchPhase::Began, &[finger(B, 90.0, 90.0)], (1, 2)),
        still,
    );
    let last = first.step(
        &event(TouchPhase::Ended, &[finger(B, 90.0, 90.0)], (1, 0)),
        still,
    );
    assert_eq!(last.mouse.left_down, Some(false));
    assert_eq!(last.mouse.hit, HitPlan::Nowhere, "it is no click");

    let _ = first.step(
        &event(TouchPhase::Began, &[finger(A, 10.0, 10.0)], (0, 1)),
        still,
    );
    let next = first.step(
        &event(TouchPhase::Began, &[finger(C, 50.0, 50.0)], (0, 1)),
        still,
    );
    assert_eq!(next.first_at, Some(LogicalPosition::new(50.0, 50.0)));
}

#[test]
fn what_touches_says_whether_it_presses() {
    assert_eq!(Toucher::from(TouchToolType::Finger), Toucher::Finger);
    assert_eq!(Toucher::from(TouchToolType::Unknown), Toucher::Finger);
    assert_eq!(Toucher::from(TouchToolType::Stylus), Toucher::Pointer);
    assert_eq!(Toucher::from(TouchToolType::Eraser), Toucher::Pointer);
    assert_eq!(Toucher::from(TouchToolType::Mouse), Toucher::Pointer);
    assert_eq!(Toucher::from(TouchToolType::Palm), Toucher::PressesNothing);
}

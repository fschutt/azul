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

/// Lifting after a pan releases the mouse off-target (`HitPlan::Nowhere`) without triggering a click.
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

/// Mutation: `false` for the mouse of a finger: one tap on a Windows touch screen is a double click.
#[test]
fn only_the_mouse_of_a_finger_that_is_told_too_is_recorded_already() {
    assert!(is_recorded_as_a_finger(PointerSource::Touchscreen, true));
    // Windows 7 has no `WM_POINTER`: the mouse is all there is of the finger.
    assert!(!is_recorded_as_a_finger(PointerSource::Touchscreen, false));
    for source in [
        PointerSource::Unknown,
        PointerSource::Mouse,
        PointerSource::Touchpad,
        PointerSource::Pen,
    ] {
        assert!(!is_recorded_as_a_finger(source, true), "{source:?}");
    }
}

// Every platform goes through here.

/// The code of `source` without its comments and without white space (rustfmt breaks calls over lines).
fn code_of(source: &str) -> String {
    source
        .lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<String>()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

/// The source files under `dir` that are no tests: their path below `shell2` and their code.
fn sources_under(dir: &std::path::Path, below: &str, found: &mut Vec<(String, String)>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    for entry in entries {
        let path = entry
            .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
            .path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let place = format!("{below}{name}");
        if path.is_dir() {
            if name != "tests" {
                sources_under(&path, &format!("{place}/"), found);
            }
        } else if name.ends_with(".rs") && !name.ends_with("_test.rs") {
            let source = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            found.push((place, code_of(&source)));
        }
    }
}

/// A platform that keeps the list of the fingers itself and forgets the mouse has buttons that no finger can press: that is
/// what Wayland and X11 did. So a shell that writes the list, or changes it, tells the first finger here.
///
/// Mutation: `ts.touch_points = ..` in a shell that calls neither `first_finger::contact` nor `first_finger::tell_the_mouse`.
#[test]
fn every_platform_with_a_touch_screen_tells_the_first_finger_here() {
    let shell2 = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/desktop/shell2");
    let mut sources = Vec::new();
    sources_under(&shell2, "", &mut sources);

    let tells = |code: &str| {
        code.contains("first_finger::contact(")
            || (code.contains("first_finger::tell_the_mouse(")
                && code.contains("first_finger::deliver("))
    };
    for shell in [
        "android/mod.rs",
        "headless/mod.rs",
        "ios/mod.rs",
        "linux/wayland/mod.rs",
        "linux/x11/mod.rs",
    ] {
        let (_, code) = sources
            .iter()
            .find(|(place, _)| place == shell)
            .unwrap_or_else(|| panic!("{shell} is not among {} files", sources.len()));
        assert!(
            tells(code),
            "{shell}: a finger is told to the page and not to the mouse"
        );
    }

    // They hear of one finger at a time and keep no list of their own: what they write into it beside `contact` is a change that
    // nobody told, and in a debug build the next event stops on it (Wayland did that with the shape of a finger).
    for shell in [
        "headless/mod.rs",
        "linux/wayland/mod.rs",
        "linux/x11/mod.rs",
    ] {
        for (place, code) in &sources {
            assert!(
                place != shell || !code.contains("touch_state_mut()"),
                "{place} writes the list of the fingers beside `first_finger::contact`"
            );
        }
    }

    // Windows makes `WM_LBUTTONDOWN` and `WM_LBUTTONUP` for the first finger itself, in `DefWindowProc`: a press made here too
    // would be a second click.
    const MAKES_THE_MOUSE_ITSELF: &str = "windows/mod.rs";
    let mut windows_seen = false;
    for (place, code) in &sources {
        if place == "common/first_finger.rs" || !code.contains("touch_points=") {
            continue;
        }
        if place == MAKES_THE_MOUSE_ITSELF {
            windows_seen = true;
            // What the window does with a message, up to the next one.
            let arm = |message: &str| {
                let after = code
                    .split(&format!("{message}=>{{"))
                    .nth(1)
                    .unwrap_or_else(|| panic!("{place} handles {message}"));
                &after[..after.find("WM_").unwrap_or(after.len())]
            };
            assert!(
                arm("WM_POINTERUP").contains("def_window_proc_w("),
                "{place}: without DefWindowProc nobody makes the mouse for the finger"
            );
            assert!(
                !tells(code),
                "{place}: the system makes the mouse already, this would be a second click"
            );
            // A lift ends no drag while the button is held (`event_determination`), so every way to lose the button lets go of it.
            for message in ["WM_POINTERUP", "WM_CANCELMODE", "WM_CAPTURECHANGED"] {
                assert!(
                    arm(message).contains("let_go_of_the_lost_button("),
                    "{place}: a drag stays held for ever after {message}"
                );
            }
            assert!(code.contains("first_finger::the_button_is_lost("));
            // A pan can end without a word from Windows: the finger that lands next is alone all the same.
            assert!(code.contains(".first_touch_down("));
            // One finger is one press for the gestures: every sample of the mouse goes through the method that asks.
            assert!(code.contains("first_finger::is_recorded_as_a_finger("));
            assert_eq!(
                code.matches(".record_input_sample(").count(),
                1,
                "{place}: only `record_mouse_sample` records the mouse, or one tap is a double click"
            );
            continue;
        }
        assert!(
            tells(code),
            "{place} writes the list of the fingers and does not tell the first finger"
        );
    }
    assert!(
        windows_seen,
        "{MAKES_THE_MOUSE_ITSELF} was not found: the exception has to follow it"
    );
}

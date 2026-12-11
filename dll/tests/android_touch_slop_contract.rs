//! Source-level contract tests verifying that the Android shell applies `android_core::slop` to
//! the primary touch contact (`target_os = "android"` cannot run on host).
//!
//! - Moves inside the 8 dp slop hold the pointer at landing and do not pan; crossing starts panning
//!   with only the excess delta.
//! - Lifting a panned gesture sends an aborted/cancel mouse event (no click); mouse/stylus/eraser
//!   bypass touch slop.
//!
//!     CARGO_MANIFEST_DIR=$PWD/dll rustc --edition 2021 --test dll/tests/android_touch_slop_contract.rs -o /tmp/t && /tmp/t

use std::{fs, path::Path};

/// The code of the Android shell: comments dropped, whitespace removed (rustfmt breaks the calls over lines).
fn shell() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../dll/src/desktop/shell2/android/mod.rs");
    let src = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    src.lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<String>()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

#[test]
fn a_contact_is_told_to_the_slop_and_a_mouse_or_a_stylus_has_none() {
    let code = shell();
    assert!(code.contains("window.tap.down(applies,"), "the primary contact's landing is told to the slop rule");
    assert!(
        code.contains("TouchToolType::Finger|azul_core::window::TouchToolType::Unknown"),
        "the slop applies to a finger and to a contact the platform did not name, not to a mouse, a stylus or an eraser"
    );
    assert!(code.contains("window.tap.moved("), "every move of the primary is asked of the rule");
    assert!(code.contains("window.tap.cancel()"), "a cancelled gesture leaves nothing behind");
}

/// Moves inside the touch slop keep the pointer at the landing position without panning; crossing
/// the slop starts panning with only the excess displacement.
#[test]
fn a_move_inside_the_slop_moves_neither_the_pointer_nor_the_pan() {
    let code = shell();
    assert!(
        code.contains("if!matches!(slop_move,Some(SlopMove::Hold)){"),
        "the pointer follows the finger only once it is past the slop"
    );
    assert!(
        code.contains("Some(_)ifmatches!(slop_move,Some(SlopMove::Hold))=>{(None,"),
        "the pan is not fed inside the slop"
    );
    assert!(
        code.contains("Some(SlopMove::Start{delta})=>Some(delta)"),
        "the first pan delta is the displacement beyond the slop"
    );
}

/// Lifting after a pan triggers an aborted gesture (`MotionAction::Cancel` semantics: empty hit
/// test, pointer leaves) so the starting node is not clicked.
#[test]
fn the_lift_of_a_pan_is_an_aborted_gesture_to_the_mouse() {
    let code = shell();
    assert!(
        code.contains(
            "let lift = window.tap.up(); if matches!(lift, SlopLift::Pan) { mouse_action = MotionAction::Cancel; }"
                .replace(' ', "")
                .as_str()
        ),
        "the lift of a pan must reach the mouse as a cancel (the lift is a value: the same answer says whether a finger tapped)"
    );
    assert!(
        code.contains("finger_tapped=lift.is_a_finger_tap();"),
        "a finger that tapped leaves no hover behind it: the lift's own answer is read"
    );
    assert!(code.contains("matchmouse_action{"), "the mouse state follows `mouse_action`, not the raw action");
    assert!(
        code.contains("mouse_effect(phase_of(mouse_action),primary_lifting)"),
        "the hit test follows `mouse_action` too (a cancel hits nothing)"
    );
}

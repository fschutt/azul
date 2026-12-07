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

/// The mouse's hit test is taken away where a pan lifts, and the touch events fall back to the mouse's target where no hit test
/// was published for the finger: the end of every pan then had no node to go to, and a pull of the tab panel stayed pulled on a
/// phone (QA's held pull on the Pixel 8 image: 100 px, released, the same picture 1.5 s later). A finger has a hit test of its own.
#[test]
fn a_finger_has_a_hit_test_of_its_own_so_the_end_of_a_pan_finds_its_node() {
    let code = shell();
    assert!(
        code.contains("touch_point_key(tp.seat_id,tp.id)"),
        "every finger of the motion is named by the key the touch events are determined by"
    );
    let published = code
        .find("window.update_touch_hit_test_at(*key,*position)")
        .expect("the node under each finger is published");
    let pan = code
        .find("record_scroll_from_hit_test(")
        .expect("the pan is recorded from the mouse's hit test");
    let events = code[published..]
        .find("window.process_window_events(0)")
        .map(|at| at + published)
        .expect("the events of the motion are determined");
    assert!(published < pan && pan < events, "the finger's hit test is published before the pan and before the events");
    assert!(
        code.contains("if!finger_gone{"),
        "a finger that left the screen publishes nothing new: the hit test of its last move stands for its end"
    );
    assert!(
        code.contains(".map_or(InputPointId::Mouse,|(key,_)|InputPointId::Touch(*key))"),
        "the end of a pan is recorded against the finger's hit test (the mouse's is gone): the gesture ends, and the next pan is a new one"
    );
    let forgotten = code
        .find("window.forget_touch_hit_tests(&keys)")
        .expect("the hit tests of the fingers that left are forgotten");
    assert!(forgotten > events, "they are forgotten after the pass that delivered the ends");
}

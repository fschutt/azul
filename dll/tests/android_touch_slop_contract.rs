//! Source-level contract tests of the Android shell's touch path (`target_os = "android"` cannot run on host).
//!
//! What a finger does to the mouse (the slop of 8 dp, the tap, the lift of a pan that clicks nothing, a second finger) is
//! `common/first_finger.rs`, for every platform, with its own tests. This file pins what is left to the shell: that it tells the
//! first finger every event, that it moves no mouse itself, and that its pan waits for the slop.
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
fn every_touch_is_told_to_the_first_finger_with_what_touches() {
    let code = shell();
    for (action, phase) in [
        ("MotionAction::Down|MotionAction::PointerDown", "Began"),
        ("MotionAction::Move", "Moved"),
        ("MotionAction::Up|MotionAction::PointerUp", "Ended"),
        ("MotionAction::Cancel", "Cancelled"),
    ] {
        let arm = format!("{action}=>Some(TouchPhase::{phase}),");
        assert!(code.contains(&arm), "`{arm}` is missing");
    }
    assert!(
        code.contains("|tp|Toucher::from(tp.tool_type)"),
        "a mouse, a stylus or an eraser has no slop: what touches is told with it"
    );
    assert!(
        code.contains("slop:TOUCH_SLOP_DP,"),
        "the slop is Android's 8 dp"
    );
    assert!(
        code.contains("MotionAction::Down=>0,"),
        "ACTION_DOWN begins a new gesture: its finger is the first whatever was there before"
    );
}

/// Moves inside the touch slop do not pan; crossing the slop starts panning with only the excess displacement.
#[test]
fn a_move_inside_the_slop_does_not_move_the_pan() {
    let code = shell();
    assert!(
        code.contains("letslop_move=told.as_ref().and_then(|told|told.slop_move);"),
        "the pan reads what the first finger said of the move"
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

/// The lift of a pan, a cancelled touch and the leave after a tap are the first finger's: the touch path of the shell presses
/// and releases no button itself.
#[test]
fn the_shell_presses_no_button_of_its_own() {
    let code = shell();
    let path = &code[code.find("fndrain_input(").expect("the touch path")..];
    let path = &path[..path
        .find("fntouch_phase_of(")
        .expect("the end of the touch path")];
    assert!(
        !path.contains("left_down="),
        "the button is the first finger's"
    );
    assert!(
        path.contains("first_finger::deliver("),
        "the page is told by the same function on every platform"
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
        .find("first_finger::tell_the_mouse(window,touch)")
        .expect(
        "the node under each finger is published by the first finger's function, with the mouse's",
    );
    let pan = code
        .find("record_scroll_from_hit_test(")
        .expect("the pan is recorded from the mouse's hit test");
    let events = code[published..]
        .find("first_finger::deliver(window,touch,told,")
        .map(|at| at + published)
        .expect("the events of the motion are determined");
    assert!(published < pan && pan < events, "the finger's hit test is published before the pan and before the events");
    assert!(
        code.contains(".map_or(InputPointId::Mouse,|(key,_)|InputPointId::Touch(*key))"),
        "the end of a pan is recorded against the finger's hit test (the mouse's is gone): the gesture ends, and the next pan is a new one"
    );
    assert!(
        code.contains(
            ".pan_pointer_id.map_or(InputPointId::Mouse,|id|InputPointId::Touch(key_of(id)))"
        ),
        "a second finger that goes on with the pan scrolls what is under IT: it has no mouse"
    );
}

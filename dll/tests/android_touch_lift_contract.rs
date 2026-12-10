//! Source-level contract tests: the Android shell feeds the lift of a pan to the pan as one more move.
//!
//! `ACTION_UP` carries "the final release location". A swipe that a tool injects, or one whose moves the app was too slow to take,
//! has its end only in the lift: the QA's `adb shell input swipe` on an emulator whose frames take a second moved the page 3 dp for
//! a path of 366 dp, and 222 dp where it should have been 358. The rule that says when the lift owes a move is
//! `android_core::slop::TapSlop::lift_owes_a_move` (host tests in `slop_lift_test.rs`); this file pins that the shell asks it.
//! (`target_os = "android"` cannot run on host.)
//!
//!     CARGO_MANIFEST_DIR=$PWD/dll rustc --edition 2021 --test dll/tests/android_touch_lift_contract.rs -o /tmp/t && /tmp/t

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

/// The lift of the pan's finger is looked at before anything else of its update is done with it, and a lift that owes a move
/// is put behind a move of its own at the same place.
#[test]
fn the_lift_of_the_pans_finger_is_asked_for_a_move_before_it_is_handled() {
    let code = shell();
    let loop_head = code
        .find("whileletSome(update)=motion_updates.pop_front(){")
        .expect("the updates of a drain are taken one at a time, so one can be put in front of another");
    let asked = code
        .find("window.tap.lift_owes_a_move(lift,last)")
        .expect("the slop rule is asked whether the lift owes the pan a move");
    let handled = code
        .find("window.snapshot_window_state_baseline(\"android.drain_input.motion\")")
        .expect("the update is handled");
    assert!(loop_head < asked && asked < handled, "the question comes before the update is handled");
    assert!(
        code.contains("matches!(update.action,MotionAction::Up|MotionAction::PointerUp)"),
        "the last finger's lift and the lift of one finger of several are both samples of that finger"
    );
    assert!(
        code.contains("window.pan_pointer_id==Some(update.action_pointer_id)"),
        "only the finger that pans is asked: the lift of any other finger moves nothing"
    );
    assert!(
        code.contains("action:MotionAction::Move,") && code.contains("lift_sampled:true,"),
        "the sample is a move, and a lift that was looked at is not looked at again"
    );
    assert!(
        code.contains("motion_updates.push_front(sample);"),
        "the move comes first, the lift after it"
    );
}

/// A cancel is no sample: its coordinates are not a place the finger went to.
#[test]
fn a_cancel_is_never_looked_at_for_a_sample() {
    let code = shell();
    assert!(
        !code.contains("MotionAction::Up|MotionAction::PointerUp|MotionAction::Cancel"),
        "a cancelled gesture ends where it was, not where the system says it would have gone"
    );
}

//! The first frame of a window runs no layout of its own where one has run.

use super::*;

/// A window laid out during construction builds its first display list without re-running `layout()`.
///
/// Mutation: checking `!display_list_initialized` alone.
#[test]
fn a_window_that_was_laid_out_at_creation_asks_for_no_second_layout() {
    assert!(!first_frame_owes_layout(false, true));
}

/// A window whose initial layout failed still requires a layout pass for its first frame.
///
/// Mutation: never requesting a first-frame layout.
#[test]
fn a_window_without_any_layout_asks_for_one() {
    assert!(first_frame_owes_layout(false, false));
}

/// After the first frame the question is closed: later layouts come from the requests that raise
/// them, whether or not a layout exists.
///
/// Mutation: a rule that asks again once the display list exists.
#[test]
fn a_window_past_its_first_frame_never_asks() {
    assert!(!first_frame_owes_layout(true, true));
    assert!(!first_frame_owes_layout(true, false));
}

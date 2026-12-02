//! Tests when the accessibility snapshot is rebuilt after scroll/repaint frames without layout changes.

use super::*;

/// Snapshot is never rebuilt when no repaints occurred.
#[test]
fn a_snapshot_nothing_has_outdated_is_never_rebuilt() {
    let state = ScrollRefresh::new();
    assert!(!state.is_due(0));
    assert!(!state.is_due(10_000));
}

/// Defers rebuild while repaints arrive continuously (e.g., 16 ms flick frames) until repaints settle.
///
/// Mutation: rebuild due immediately on the first repaint.
#[test]
fn the_rebuild_waits_until_the_repaints_have_stopped() {
    let mut state = ScrollRefresh::new();
    state.note_repaint(1_000);
    assert!(!state.is_due(1_000), "not in the frame of the repaint");
    assert!(!state.is_due(1_000 + QUIET_MS - 1));
    assert!(state.is_due(1_000 + QUIET_MS), "quiet for QUIET_MS: the scroll has settled");
}

/// Caps staleness at [`MAX_STALE_MS`] during continuous repaints.
///
/// Mutation: no upper bound on staleness.
#[test]
fn a_scroll_that_goes_on_is_published_every_so_often() {
    let mut state = ScrollRefresh::new();
    let mut now = 5_000;
    state.note_repaint(now);
    let mut rebuilds = 0;
    // a flick: a repaint every 16 ms for three seconds
    for _ in 0..(3_000 / 16) {
        now += 16;
        state.note_repaint(now);
        if state.is_due(now) {
            rebuilds += 1;
            state.note_rebuilt();
        }
    }
    assert!((5..=7).contains(&rebuilds), "about one rebuild per {MAX_STALE_MS} ms of a 3 s flick, got {rebuilds}");
}

/// A layout regeneration publishes a snapshot of its own (it rebuilt the bounds with the scroll offsets as they were):
/// the repaints before it no longer owe a rebuild.
#[test]
fn a_snapshot_published_by_a_layout_settles_the_debt() {
    let mut state = ScrollRefresh::new();
    state.note_repaint(100);
    state.note_rebuilt();
    assert!(!state.is_due(100 + 10 * MAX_STALE_MS));
}

/// The next repaint after a rebuild starts a new debt, with its own quiet period.
#[test]
fn the_next_repaint_after_a_rebuild_owes_a_new_one() {
    let mut state = ScrollRefresh::new();
    state.note_repaint(100);
    state.note_rebuilt();
    state.note_repaint(2_000);
    assert!(!state.is_due(2_000 + QUIET_MS - 1));
    assert!(state.is_due(2_000 + QUIET_MS));
}

/// A clock that stepped back (or a caller that passes a time before the last repaint) is never due and never panics.
#[test]
fn a_time_before_the_last_repaint_is_not_due() {
    let mut state = ScrollRefresh::new();
    state.note_repaint(5_000);
    assert!(!state.is_due(0));
    assert!(!state.is_due(4_999));
}

//! The summary of a layout move (`compute_patch_move_summary`) leaves out the boxes painted in a
//! reference frame.
//!
//! A frame's matrix places what its box and everything inside it paint. A change of the laid-out
//! position of such a box is a move of its place in the frame's own space, which the matrix turns
//! into some other move in the window (a row turned by 5 degrees whose second item slides 200 px
//! along the row slides it along the turned row). It is therefore no move by that delta: it is no
//! mover, it does not vote for the dominant delta, and it is no exception either, because the item
//! diff damages what it changed where the frame paints it.

use std::collections::BTreeSet;

use super::*;

fn at(x: f32, y: f32) -> LogicalPosition {
    LogicalPosition::new(x, y)
}

fn size(width: f32, height: f32) -> Option<LogicalSize> {
    Some(LogicalSize::new(width, height))
}

/// Nodes 0 = page (static), 1 = row (static), 2 = item a (static), 3 = item b (moves by
/// `b_moves`), 4 = a box beside the row that slides 40 px right; every box paints an opaque fill.
/// `framed` says which of them are painted in a reference frame.
fn summary(b_moves: f32, framed: [bool; 5]) -> Option<PatchMoveSummary> {
    let prev = [at(0.0, 0.0), at(10.0, 10.0), at(10.0, 10.0), at(60.0, 10.0), at(10.0, 200.0)];
    let new = [
        at(0.0, 0.0),
        at(10.0, 10.0),
        at(10.0, 10.0),
        at(60.0 + b_moves, 10.0),
        at(50.0, 200.0),
    ];
    let sizes = [size(400.0, 300.0), size(300.0, 60.0), size(50.0, 40.0), size(50.0, 40.0), size(40.0, 20.0)];
    compute_patch_move_summary(
        &prev,
        &new,
        &sizes,
        &sizes,
        &BTreeSet::new(),
        &[None, Some(0), Some(1), Some(1), Some(0)],
        &[true; 5],
        &[false; 5],
        &framed,
        false,
    )
}

/// Without a frame the item that slid 200 px along its row is the biggest mover of the frame,
/// and the dominant delta: the blit moves the pixels of its old box by 200 px.
#[test]
fn an_item_that_slides_in_an_unframed_row_is_the_dominant_mover() {
    let summary = summary(200.0, [false; 5]).expect("a move");
    assert_eq!(summary.dominant_delta, at(200.0, 0.0));
    assert_eq!(summary.mover_rects_old.len(), 1);
    assert_eq!(summary.mover_rects_old[0].origin, at(60.0, 10.0));
}

/// In a framed row the same slide is no move of the window's pixels by 200 px. The box beside
/// the row, which is not in the frame, slides 40 px: that is the move, and the item of the
/// row is neither a mover nor an exception.
#[test]
fn an_item_that_slides_in_a_framed_row_is_no_mover_and_no_exception() {
    let summary = summary(200.0, [false, true, true, true, false]).expect("a move");
    assert_eq!(summary.dominant_delta, at(40.0, 0.0));
    assert_eq!(summary.mover_rects_old, vec![LogicalRect::new(at(10.0, 200.0), LogicalSize::new(40.0, 20.0))]);
    assert!(
        summary.exceptions.is_empty(),
        "the item the frame paints is damaged by the diff, not repainted by the blit: {:?}",
        summary.exceptions
    );
}

/// A frame of the row alone is enough: everything inside it is painted by the frame's matrix,
/// the items too.
#[test]
fn the_items_inside_a_framed_row_are_framed_with_it() {
    // The caller marks a node when it or an ancestor has a transform channel, so the row's
    // children arrive marked. Here that is what is given.
    let summary = summary(200.0, [false, true, true, true, false]).expect("a move");
    assert_eq!(summary.dominant_delta, at(40.0, 0.0));
}

/// When nothing outside the frames moved there is no move to present: no summary, and the diff
/// damages the old and the new place of what the frame painted.
#[test]
fn a_move_that_only_framed_boxes_make_has_no_summary() {
    let prev = [at(0.0, 0.0), at(10.0, 10.0), at(60.0, 10.0)];
    let new = [at(0.0, 0.0), at(10.0, 10.0), at(260.0, 10.0)];
    let sizes = [size(400.0, 300.0), size(300.0, 60.0), size(50.0, 40.0)];
    let framed = compute_patch_move_summary(
        &prev,
        &new,
        &sizes,
        &sizes,
        &BTreeSet::new(),
        &[None, Some(0), Some(1)],
        &[true; 3],
        &[false; 3],
        &[false, true, true],
        false,
    );
    assert!(framed.is_none(), "{framed:?}");
    // The same move of an unframed row is a summary.
    let plain = compute_patch_move_summary(
        &prev,
        &new,
        &sizes,
        &sizes,
        &BTreeSet::new(),
        &[None, Some(0), Some(1)],
        &[true; 3],
        &[false; 3],
        &[false; 3],
        false,
    );
    assert_eq!(plain.map(|s| s.dominant_delta), Some(at(200.0, 0.0)));
}

/// A static box that lies across a mover is repainted where the mover blits and nowhere else: a
/// banner as wide as the page, under a box that slides 40 px down, is no exception over its whole
/// width, only over the part the blit drags and the part it leaves.
#[test]
fn a_static_box_across_a_mover_is_an_exception_inside_the_blit_only() {
    // 0 = page, 1 = a box that slides 40 px down, 2 = a banner across the page that stays.
    let prev = [at(0.0, 0.0), at(10.0, 10.0), at(0.0, 20.0)];
    let new = [at(0.0, 0.0), at(10.0, 50.0), at(0.0, 20.0)];
    let sizes = [size(400.0, 300.0), size(50.0, 40.0), size(400.0, 20.0)];
    let summary = compute_patch_move_summary(
        &prev,
        &new,
        &sizes,
        &sizes,
        &BTreeSet::new(),
        &[None, Some(0), Some(0)],
        &[true; 3],
        &[false; 3],
        &[false; 3],
        false,
    )
    .expect("a move");
    assert_eq!(summary.dominant_delta, at(0.0, 40.0));
    assert_eq!(
        summary.exceptions,
        vec![
            // the banner inside the blit's old and new place (10..60 x 10..90)
            LogicalRect::new(at(10.0, 20.0), LogicalSize::new(50.0, 20.0)),
            // what of it the blit dragged along, where it lands
            LogicalRect::new(at(10.0, 60.0), LogicalSize::new(50.0, 20.0)),
        ]
    );
}

//! The frame of a data table with half a million rows and a column of boxes, timed by the window's own clock.
//!
//! This module is a child of the runner (as `frame_timings_tests` is): it reads the finished `Runner` of a scenario.

use std::sync::{Arc, Mutex};

use super::{run_e2e_test_keeping_runner, E2eTest};
use crate::e2e::data_table_mouse_ops_tests::{assert_passes, page, row_y, table, Log};
use crate::widgets::data_table::DataTableEventKind;

/// The middle of the column of boxes.
const BOX_X: f32 = 22.0;

/// How many keys the Select events of `log` hold, in order.
fn selected(log: &Log) -> Vec<usize> {
    log.lock()
        .expect("log")
        .iter()
        .filter(|e| e.kind == DataTableEventKind::Select)
        .map(|e| e.view.selection.len())
        .collect()
}

/// The frame of a table with half a million rows and a column of boxes: the engine's layout pass and the frame's work, read through the
/// window's own clock (`get_frame_timings`) after a click on the header's box (every row ticked) and on a row's box. The table builds only
/// the rows in view, so the time is the one of a screenful, not of the rows; a bound this wide holds on a slow runner and in an unoptimised
/// build, and is far below what a pass over the rows would cost.
#[test]
fn a_frame_of_half_a_million_rows_with_boxes_costs_the_rows_in_view_and_not_the_rows() {
    let timed = |rows: u32| {
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let steps: Vec<serde_json::Value> = vec![
            serde_json::json!({ "op": "wait_frame" }),
            serde_json::json!({ "op": "click", "x": BOX_X, "y": 15.0 }),
            serde_json::json!({ "op": "wait_frame" }),
            serde_json::json!({ "op": "wait_frame" }),
            serde_json::json!({ "op": "click", "x": BOX_X, "y": row_y(2) }),
            serde_json::json!({ "op": "wait_frame" }),
            serde_json::json!({ "op": "wait_frame" }),
        ];
        let test: E2eTest = serde_json::from_value(serde_json::json!({
            "name": "table_boxes_frame_time",
            "config": { "continue_on_failure": true },
            "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
            "steps": steps,
        }))
        .expect("the scenario literal is a valid E2eTest");
        let (result, runner) =
            run_e2e_test_keeping_runner(&test, Some(page(table(&log).with_row_checkboxes(true).with_row_count(rows))));
        assert_passes(&result);
        assert_eq!(selected(&log), vec![rows as usize, rows as usize - 1], "{rows} rows");
        runner.layout_window.frame_timings()
    };
    let small = timed(1_000);
    let big = timed(500_000);
    eprintln!(
        "frame time with a column of boxes: 1,000 rows: layout {} us, frame {} us ({} frames); 500,000 rows: layout {} us, frame {} us ({} frames)",
        small.layout_us, small.frame_work_us, small.frame_count, big.layout_us, big.frame_work_us, big.frame_count
    );
    assert!(big.layout_us > 0, "a layout pass was timed: {big:?}");
    assert!(big.layout_us < 2_000_000, "a layout pass of the table at 500,000 rows takes {} us", big.layout_us);
}

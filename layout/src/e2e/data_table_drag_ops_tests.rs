//! The data table's drag over rows through the engine's dispatcher on a headless window, with the window's clock driven by `tick_ms`:
//! the pointer held past the bottom or the top edge of the rows scrolls them and extends the selection although it stands still, faster
//! the farther it is, until the release or Escape; Ctrl / Cmd+drag adds the range to the rows selected before; and an order that
//! changes while the pointer is down moves the range with the rows (the drag's origin is an app row). The pure halves are in
//! `widgets/data_table_drag_test.rs`. The page is the one of `data_table_mouse_ops_tests.rs`: the rows of 26 px from y = 56, the last
//! whole row ends at y = 264 (8 rows), and a row's part that is cut off lies under it.

use std::sync::{Arc, Mutex};

use super::data_table_copy_ops_tests::shortcut;
use super::data_table_mouse_ops_tests::{
    assert_passes, click, events, hold, keys, of_kind, page, primary_key, release_all, row_y, run, table, Log, X,
};
use crate::widgets::data_table::{DataTableDragKind, DataTableEvent, DataTableEventKind};

/// A pointer move to `y` at the table's `X`.
fn move_to(y: f32) -> serde_json::Value {
    serde_json::json!({ "op": "mouse_move", "x": X, "y": y })
}

fn down_at(y: f32) -> serde_json::Value {
    serde_json::json!({ "op": "mouse_down", "x": X, "y": y })
}

fn up_at(y: f32) -> serde_json::Value {
    serde_json::json!({ "op": "mouse_up", "x": X, "y": y })
}

/// One step of the window's clock, a little more than a tick of the autoscroll.
fn tick() -> serde_json::Value {
    serde_json::json!({ "op": "tick_ms", "ms": 40 })
}

fn focus_table() -> serde_json::Value {
    serde_json::json!({ "op": "focus_node", "selector": "#data-table" })
}

fn selects(log: &Log) -> Vec<DataTableEvent> {
    of_kind(log, DataTableEventKind::Select)
}

/// The first row in view after each of `events`, in order.
fn tops(events: &[DataTableEvent]) -> Vec<u32> {
    events.iter().map(|e| e.view.top).collect()
}

#[test]
fn a_pointer_held_below_the_last_whole_row_scrolls_the_rows_and_extends_the_selection_though_it_stands_still() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let result = run(
        "table_drag_autoscroll_down",
        page(table(&log)),
        vec![
            focus_table(),
            move_to(row_y(2)),
            down_at(row_y(2)),
            // over the cut-off part of the ninth row: outside the rows that lie wholly in view
            move_to(275.0),
            tick(),
            tick(),
            tick(),
            tick(),
            up_at(275.0),
            tick(),
            tick(),
        ],
    );
    assert_passes(&result);
    let all = selects(&log);
    assert_eq!(keys(&all[0]), vec![2], "the press");
    let scrolled: Vec<DataTableEvent> = all.iter().filter(|e| e.view.top > 0).cloned().collect();
    assert!(scrolled.len() >= 3, "the ticks scrolled the rows while the pointer stood still: {:?}", tops(&all));
    let steps: Vec<u32> = tops(&scrolled).windows(2).map(|w| w[1] - w[0]).collect();
    assert!(steps.iter().all(|d| *d == 1), "close to the edge it is one row a tick: {:?}", tops(&scrolled));
    let last = scrolled.last().expect("a scrolled event");
    assert_eq!(
        keys(last),
        (2..=u64::from(last.view.top) + 7).collect::<Vec<u64>>(),
        "the selection reaches the last whole row in view (the first in view is {})",
        last.view.top
    );
    assert_eq!(last.view.drag.kind, DataTableDragKind::Select);

    let after_release = selects(&log).len();
    let ends = of_kind(&log, DataTableEventKind::Drag);
    assert!(ends.iter().any(|e| e.view.drag.kind == DataTableDragKind::None), "the release ended the drag");
    assert_eq!(after_release, all.len(), "the ticks after the release scroll nothing");
}

#[test]
fn the_farther_the_pointer_is_from_the_edge_the_faster_the_rows_scroll() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let result = run(
        "table_drag_autoscroll_far",
        page(table(&log)),
        vec![
            focus_table(),
            move_to(row_y(2)),
            down_at(row_y(2)),
            // 186 px under the last whole row, and below the window: the pointer is out of the table
            move_to(450.0),
            tick(),
            tick(),
            tick(),
            up_at(450.0),
        ],
    );
    assert_passes(&result);
    let scrolled: Vec<DataTableEvent> = selects(&log).into_iter().filter(|e| e.view.top > 0).collect();
    let tops = tops(&scrolled);
    assert!(tops.len() >= 2, "the ticks scrolled: {tops:?}");
    let steps: Vec<u32> = tops.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(steps.iter().all(|d| *d == 8), "186 px away is 1 + 7 rows a tick: {tops:?}");
    assert_eq!(tops[0], 8);
}

#[test]
fn a_pointer_held_over_the_header_scrolls_up_to_the_first_row_and_the_selection_follows() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let mut t = table(&log);
    t.view.top = 100;
    let result = run(
        "table_drag_autoscroll_up",
        page(t),
        vec![
            focus_table(),
            move_to(row_y(3)),
            down_at(row_y(3)),
            // over the header: 16 px above the rows
            move_to(40.0),
            tick(),
            tick(),
            tick(),
            up_at(40.0),
        ],
    );
    assert_passes(&result);
    let all = selects(&log);
    assert_eq!(keys(&all[0]), vec![103], "the press is on the row shown fourth: the app row 103");
    let scrolled: Vec<DataTableEvent> = all.iter().filter(|e| e.view.top < 100).cloned().collect();
    assert!(scrolled.len() >= 2, "the ticks scrolled up: {:?}", tops(&all));
    let steps: Vec<u32> = tops(&scrolled).windows(2).map(|w| w[0] - w[1]).collect();
    assert!(steps.iter().all(|d| *d == 1), "one row a tick: {:?}", tops(&scrolled));
    let last = scrolled.last().expect("a scrolled event");
    assert_eq!(
        keys(last),
        (u64::from(last.view.top)..=103).collect::<Vec<u64>>(),
        "the selection runs from the first row in view to the row pressed"
    );
}

#[test]
fn escape_ends_the_drag_and_the_timer_scrolls_no_more() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let result = run(
        "table_drag_autoscroll_escape",
        page(table(&log)),
        vec![
            focus_table(),
            move_to(row_y(2)),
            down_at(row_y(2)),
            move_to(275.0),
            tick(),
            tick(),
            serde_json::json!({ "op": "key_down", "key": "escape" }),
            serde_json::json!({ "op": "key_up", "key": "escape" }),
            tick(),
            tick(),
            tick(),
        ],
    );
    assert_passes(&result);
    let all = events(&log);
    let escape = all
        .iter()
        .position(|e| e.kind == DataTableEventKind::Drag && e.view.drag.kind == DataTableDragKind::None)
        .expect("Escape ended the drag");
    assert!(
        all[escape + 1..].iter().all(|e| e.kind != DataTableEventKind::Select),
        "no row is selected after it: {:?}",
        all[escape + 1..].iter().map(|e| e.kind).collect::<Vec<_>>()
    );
    let before = tops(&all[..escape].iter().filter(|e| e.kind == DataTableEventKind::Select).cloned().collect::<Vec<_>>());
    assert!(before.iter().any(|t| *t > 0), "it had scrolled before: {before:?}");
}

#[test]
fn a_drag_that_starts_with_ctrl_adds_its_range_to_the_rows_selected_before() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let result = run(
        "table_drag_ctrl",
        page(table(&log)),
        vec![
            click(1),
            hold(primary_key(), false),
            click(3),
            move_to(row_y(5)),
            down_at(row_y(5)),
            move_to(row_y(7)),
            up_at(row_y(7)),
            release_all(),
        ],
    );
    assert_passes(&result);
    let seen: Vec<Vec<u64>> = selects(&log).iter().map(keys).collect();
    assert_eq!(
        seen,
        vec![vec![1], vec![1, 3], vec![1, 3, 5], vec![1, 3, 5, 6, 7]],
        "a click, Ctrl+click, Ctrl+press on row 5, the drag to row 7 adds the rows 5 to 7"
    );
}

#[test]
fn an_order_that_changes_while_the_pointer_is_down_moves_the_range_with_the_rows() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    // The pointer is in the City column (x = 350), so the cursor's column is City and Ctrl+F edits its filter. Typed "paris" shows the rows
    // 1, 4, 7, 10 ...: app row 4 was pressed at position 4 and is shown at position 1 now, and position 4 shows app row 13.
    let at = |y: f32, op: &str| serde_json::json!({ "op": op, "x": 350.0, "y": y });
    let mut steps = vec![focus_table(), at(row_y(4), "mouse_move"), at(row_y(4), "mouse_down")];
    steps.extend(shortcut("f"));
    steps.push(serde_json::json!({ "op": "text_input", "text": "paris" }));
    steps.push(at(row_y(3), "mouse_move"));
    steps.push(at(row_y(3), "mouse_up"));
    let result = run("table_drag_order_change", page(table(&log)), steps);
    assert_passes(&result);
    let filtered = of_kind(&log, DataTableEventKind::Filter);
    assert!(!filtered.is_empty(), "the filter was typed: {:?}", events(&log).iter().map(|e| e.kind).collect::<Vec<_>>());
    let last = selects(&log).pop().expect("a selection after the move");
    assert_eq!(
        keys(&last),
        vec![4, 7, 10],
        "the range from app row 4 (at position 1 now) to the row at position 3 (app row 10), not from app row 13 that position 4 shows now"
    );
}

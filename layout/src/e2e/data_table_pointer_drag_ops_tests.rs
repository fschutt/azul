//! The data table under a real drag of the pointer, through the engine's dispatcher on a headless window: the press, the moves past the drag
//! threshold and the release reach the table as a window delivers them, with the engine's own `DragStart` between them.
//!
//! A drag that began on a box takes no row out and selects no range: the box is a click and not a handle. A drag from a cell does what it
//! did before the boxes: with `rows_draggable` off it selects the rows it passes over, and with it on it takes the selected rows out (the
//! app hears `DragStart`, with the rows in its `text`).
//!
//! The page is the one of `data_table_mouse_ops_tests.rs`: the table alone in a 400 x 300 px box at the window's corner, a header of 30 px,
//! a filter row of 26 px, rows of 26 px, and the boxes in the first 44 px.

use std::sync::{Arc, Mutex};

use super::data_table_mouse_ops_tests::{assert_passes, events, keys, of_kind, page, row_y, run, table, Log};
use crate::widgets::data_table::DataTableEventKind;

/// The middle of the column of boxes.
const BOX_X: f32 = 22.0;

/// A point of the first column, which starts after the boxes.
const CELL_X: f32 = 100.0;

/// A press at `x` on the row at `from`. The pointer moves down one row at a time to the row at `to`, so it passes every row on its way.
/// The release is there.
fn drag(x: f32, from: u32, to: u32) -> Vec<serde_json::Value> {
    let mv = |position: u32| serde_json::json!({ "op": "mouse_move", "x": x, "y": row_y(position) });
    let mut steps = vec![mv(from), serde_json::json!({ "op": "mouse_down", "x": x, "y": row_y(from) })];
    for position in from + 1..=to {
        steps.push(mv(position));
    }
    steps.push(serde_json::json!({ "op": "mouse_up", "x": x, "y": row_y(to) }));
    steps
}

fn selects(log: &Log) -> Vec<Vec<u64>> {
    of_kind(log, DataTableEventKind::Select).iter().map(keys).collect()
}

#[test]
fn a_drag_from_a_box_takes_no_row_out_and_selects_no_range() {
    for draggable in [false, true] {
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let result = run(
            "table_drag_from_a_box",
            page(table(&log).with_row_checkboxes(true).with_rows_draggable(draggable)),
            drag(BOX_X, 2, 6),
        );
        assert_passes(&result);
        assert!(
            of_kind(&log, DataTableEventKind::DragStart).is_empty(),
            "rows_draggable {draggable}: a drag from a box takes no row out: {:?}",
            events(&log).iter().map(|e| e.kind).collect::<Vec<_>>()
        );
        assert!(
            selects(&log).iter().all(|k| k.len() <= 1),
            "rows_draggable {draggable}: a drag from a box selects no range: {:?}",
            selects(&log)
        );
    }
}

#[test]
fn a_drag_from_a_cell_selects_the_range_when_the_rows_are_not_draggable() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let result = run("table_drag_from_a_cell", page(table(&log).with_row_checkboxes(true)), drag(CELL_X, 2, 5));
    assert_passes(&result);
    assert!(of_kind(&log, DataTableEventKind::DragStart).is_empty(), "rows that are not draggable go nowhere");
    assert_eq!(
        selects(&log).last().cloned(),
        Some(vec![2, 3, 4, 5]),
        "the drag over the rows 2 to 5 selects them: {:?}",
        selects(&log)
    );
}

#[test]
fn a_drag_from_a_selected_cell_takes_the_selected_rows_out_when_the_rows_are_draggable() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let mut steps = vec![serde_json::json!({ "op": "click", "x": CELL_X, "y": row_y(2) })];
    steps.extend(drag(CELL_X, 2, 5));
    let result = run(
        "table_drag_out_from_a_cell",
        page(table(&log).with_row_checkboxes(true).with_rows_draggable(true)),
        steps,
    );
    assert_passes(&result);
    let out = of_kind(&log, DataTableEventKind::DragStart);
    assert_eq!(out.len(), 1, "the drag takes the rows out once: {:?}", events(&log).iter().map(|e| e.kind).collect::<Vec<_>>());
    assert_eq!(out[0].text.as_str(), "2", "the row that was selected goes, and no range is selected by the drag");
}

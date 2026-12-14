//! The data table's column of boxes under the real mouse, the real keyboard and a screen reader's default action, through the engine's
//! dispatcher on a headless window: a click on a box ticks its row ONCE (the click of the box's own node is the only press), Shift adds
//! the range, a click on a cell of the row still selects the row alone, a press on a box starts no drag, Space ticks the cursor's row
//! and starts no edit, and the default action of a box node (what a screen reader sends) reaches the same handler.
//!
//! The page is the one of `data_table_mouse_ops_tests.rs`: the table alone in a 400 x 300 px box at the window's corner, a header of 30 px,
//! a filter row of 26 px, rows of 26 px, and the boxes in the first 44 px.

use std::sync::{Arc, Mutex};

use super::{run_e2e_test_keeping_runner, E2eTest};
use super::data_table_mouse_ops_tests::{assert_passes, events, hold, keys, of_kind, page, release_all, row_y, run, table, Log};
use crate::widgets::data_table::{DataTableDragKind, DataTableEventKind};

/// The middle of the column of boxes.
const BOX_X: f32 = 22.0;

fn tick(position: u32) -> serde_json::Value {
    serde_json::json!({ "op": "click", "x": BOX_X, "y": row_y(position) })
}

fn selects(log: &Log) -> Vec<Vec<u64>> {
    of_kind(log, DataTableEventKind::Select).iter().map(keys).collect()
}

#[test]
fn a_click_on_a_box_ticks_its_row_once_and_shift_adds_the_range() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let result = run(
        "table_boxes_click",
        page(table(&log).with_row_checkboxes(true)),
        vec![
            tick(2),
            tick(5),
            hold("shift", false),
            tick(7),
            release_all(),
            tick(5),
            // a click on a cell of a row (the first column starts after the boxes) is the plain click of a row: the row alone
            serde_json::json!({ "op": "click", "x": 100.0, "y": row_y(4) }),
        ],
    );
    assert_passes(&result);
    assert_eq!(
        selects(&log),
        vec![vec![2], vec![2, 5], vec![2, 5, 6, 7], vec![2, 6, 7], vec![4]],
        "one Select for each click (a box is pressed once, not by the table's press and by its own click): a box ticks, a second box adds, \
         Shift adds the rows from the anchor 5 to 7, the ticked box 5 takes its row out, a cell selects its row alone"
    );
    // the clicks on boxes started no drag: only the click on the cell did
    let drags: Vec<bool> = of_kind(&log, DataTableEventKind::Select)
        .iter()
        .map(|e| e.view.drag.kind == DataTableDragKind::Select)
        .collect();
    assert_eq!(drags, vec![false, false, false, false, true]);
}

#[test]
fn the_layout_puts_the_boxes_in_the_first_44_px_and_the_columns_after_them() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let layout = |selector: &str, property: &str, expected: f64| {
        serde_json::json!({
            "op": "assert_layout", "dom_id": 1, "selector": selector, "property": property, "expected": expected, "tolerance": 0.6
        })
    };
    let result = run(
        "table_boxes_layout",
        page(table(&log).with_row_checkboxes(true)),
        vec![
            layout(".__azul-native-data-table-check", "x", 0.0),
            layout(".__azul-native-data-table-check", "width", 44.0),
            layout(".__azul-native-data-table-cell", "x", 44.0),
            layout(".__azul-native-data-table-checkbox", "width", 43.0),
        ],
    );
    assert_passes(&result);
}

#[test]
fn a_press_on_a_box_starts_no_drag_select() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let mv = |position: u32| serde_json::json!({ "op": "mouse_move", "x": BOX_X, "y": row_y(position) });
    let result = run(
        "table_boxes_no_drag",
        page(table(&log).with_row_checkboxes(true)),
        vec![
            mv(2),
            serde_json::json!({ "op": "mouse_down", "x": BOX_X, "y": row_y(2) }),
            mv(6),
            serde_json::json!({ "op": "mouse_up", "x": BOX_X, "y": row_y(6) }),
        ],
    );
    assert_passes(&result);
    assert!(
        selects(&log).iter().all(|k| k.len() <= 1),
        "a drag from a box selects no range: {:?}",
        selects(&log)
    );
    assert!(events(&log).iter().all(|e| e.view.drag.kind == DataTableDragKind::None), "no drag of the table is in flight");
}

#[test]
fn a_right_click_on_a_box_is_the_menu_of_its_row() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let result = run(
        "table_boxes_menu",
        page(table(&log).with_row_checkboxes(true)),
        vec![
            tick(2),
            serde_json::json!({ "op": "click", "x": BOX_X, "y": row_y(2), "button": "right" }),
            serde_json::json!({ "op": "click", "x": BOX_X, "y": row_y(6), "button": "right" }),
        ],
    );
    assert_passes(&result);
    let menus = of_kind(&log, DataTableEventKind::ContextMenu);
    assert_eq!(menus.len(), 2, "one menu for each right click: {:?}", events(&log).iter().map(|e| e.kind).collect::<Vec<_>>());
    assert_eq!((menus[0].cell.row, keys(&menus[0])), (2, vec![2]), "a ticked row keeps its selection");
    assert_eq!((menus[1].cell.row, keys(&menus[1])), (6, vec![6]), "a row outside the selection is selected alone");
}

#[test]
fn space_ticks_the_cursor_row_and_starts_no_edit_in_an_editable_cell() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let space = serde_json::json!({ "op": "key_down", "key": "space", "text": " " });
    let up = serde_json::json!({ "op": "key_up", "key": "space" });
    let result = run(
        "table_boxes_space",
        page(table(&log).with_row_checkboxes(true)),
        vec![
            // the Amount column (the second after the boxes) is editable: its cell is the cursor's
            serde_json::json!({ "op": "click", "x": 44.0 + 120.0 + 20.0, "y": row_y(3) }),
            space.clone(),
            up.clone(),
            space,
            up,
        ],
    );
    assert_passes(&result);
    let kinds: Vec<DataTableEventKind> = events(&log).iter().map(|e| e.kind).collect();
    assert!(
        !kinds.iter().any(|k| matches!(k, DataTableEventKind::EditStart | DataTableEventKind::EditText)),
        "a space typed in a table with boxes ticks the row and starts no edit of the editable cell: {kinds:?}"
    );
    assert_eq!(
        selects(&log),
        vec![vec![3], vec![], vec![3]],
        "the click on the cell selects row 3, the first Space takes it out, the second brings it back"
    );
}

#[test]
fn the_default_action_of_a_box_node_ticks_its_row_as_a_screen_reader_does() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let act = |index: u32| {
        // the boxes are `CheckButton` nodes named by their row; the node is addressed by the name a screen reader says
        serde_json::json!({
            "op": "accessibility_action", "dom_id": 1, "accessible_name": format!("Select row {}", index + 1),
            "action": "default"
        })
    };
    let result = run(
        "table_boxes_default_action",
        page(table(&log).with_row_checkboxes(true)),
        vec![act(1), act(3), act(1)],
    );
    assert_passes(&result);
    assert_eq!(
        selects(&log),
        vec![vec![1], vec![1, 3], vec![3]],
        "the default action on a box is a click on it: it ticks, it ticks another, it unticks"
    );
}

#[test]
fn a_click_on_the_header_box_ticks_every_row_and_a_second_click_none() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let header = serde_json::json!({ "op": "click", "x": BOX_X, "y": 15.0 });
    let result = run(
        "table_boxes_header",
        page(table(&log).with_row_checkboxes(true)),
        vec![tick(3), header.clone(), header.clone(), header],
    );
    assert_passes(&result);
    let counts: Vec<usize> = selects(&log).iter().map(Vec::len).collect();
    assert_eq!(
        counts,
        vec![1, 1000, 0, 1000],
        "one row ticked, the box over a part ticks all 1000 rows, over all it clears, over none it ticks all again"
    );
    let cleared = &of_kind(&log, DataTableEventKind::Select)[2];
    assert_eq!(cleared.view.selection.focus.into_option(), Some(3), "clearing keeps the cursor on the row it was on");
}

#[test]
fn the_default_action_of_the_header_box_selects_all_rows_as_a_screen_reader_does() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let act = serde_json::json!({
        "op": "accessibility_action", "dom_id": 1, "accessible_name": "Select all rows", "action": "default"
    });
    let result = run("table_boxes_header_action", page(table(&log).with_row_checkboxes(true)), vec![act.clone(), act]);
    assert_passes(&result);
    let counts: Vec<usize> = selects(&log).iter().map(Vec::len).collect();
    assert_eq!(counts, vec![1000, 0]);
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
        assert_eq!(selects(&log).iter().map(Vec::len).collect::<Vec<_>>(), vec![rows as usize, rows as usize - 1], "{rows} rows");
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

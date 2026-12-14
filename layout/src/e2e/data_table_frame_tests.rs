//! The frame of a data table with half a million rows and a column of boxes, timed by the window's own clock.
//!
//! This module is a child of the runner (as `frame_timings_tests` is): it reads the finished `Runner` of a scenario.

use std::{
    sync::{Arc, Mutex},
    time::Instant,
};

use azul_core::refany::RefAny;
use azul_css::AzString;

use super::{run_e2e_test_keeping_runner, E2eTest, FrameWork};
use crate::e2e::data_table_mouse_ops_tests::{assert_passes, page, row_y, table, Log};
use crate::widgets::data_table::{DataTableCell, DataTableCellRef, DataTableDataSourceCallbackType, DataTableEventKind};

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

/// A table's text as an app holds it: the strings of every cell made before the table is built, as the register of AzERP does
/// (`apps/erp/src/ui/table.rs`): the data callback only hands a clone of one cell back.
struct Grid {
    text: Vec<Vec<String>>,
    sort: Vec<Vec<f64>>,
}

impl Grid {
    /// `rows` rows of the five columns of the fixture, as the fixture's callback would make them.
    fn made(rows: u32) -> Self {
        let cell = |row: u32, column: u32| crate::widgets::data_table::fixtures::cells(RefAny::new(()), DataTableCellRef::create(row, column));
        let mut text = Vec::with_capacity(rows as usize);
        let mut sort = Vec::with_capacity(rows as usize);
        for row in 0..rows {
            let cells: Vec<_> = (0..5).map(|column| cell(row, column)).collect();
            text.push(cells.iter().map(|c| c.text.as_str().to_string()).collect());
            sort.push(cells.iter().map(|c| c.value).collect());
        }
        Self { text, sort }
    }
}

/// The data callback of an app that holds its cells as [`Grid`] does.
extern "C" fn grid_cell(mut source: RefAny, at: DataTableCellRef) -> DataTableCell {
    let Some(grid) = source.downcast_ref::<Grid>() else {
        return DataTableCell::empty();
    };
    let (row, column) = (at.row as usize, at.column as usize);
    let text = grid.text.get(row).and_then(|r| r.get(column)).cloned().unwrap_or_default();
    let value = grid.sort.get(row).and_then(|r| r.get(column)).copied().unwrap_or(f64::NAN);
    DataTableCell { text: AzString::from(text), value, icon: AzString::from_const_str("") }
}

/// What one run of the page costs: the app's part (the table's DOM and the styled document), and the window's own clock for the frames
/// that started with a layout pass.
struct Cost {
    build_us: u128,
    work: FrameWork,
}

/// The frame of a table with `rows` rows and a column of boxes, with the data of the fixture's callback or of a grid the app holds: a click
/// on the header's box (every row ticked) and on a row's box.
fn timed(rows: u32, held: bool) -> Cost {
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
    let mut table = table(&log).with_row_checkboxes(true).with_row_count(rows);
    if held {
        table = table.with_data_source(RefAny::new(Grid::made(rows)), grid_cell as DataTableDataSourceCallbackType);
    }
    let started = Instant::now();
    let page = page(table);
    let build_us = started.elapsed().as_micros();
    let (result, runner) = run_e2e_test_keeping_runner(&test, Some(page));
    assert_passes(&result);
    assert_eq!(selected(&log), vec![rows as usize, rows as usize - 1], "{rows} rows");
    Cost { build_us, work: runner.frame_work }
}

/// The frame of a table with half a million rows and a column of boxes, timed by the window's own clock. The table builds only the rows in
/// view, so the time is the one of a screenful, not of the rows; a bound this wide holds on a slow runner and in an unoptimised build, and
/// is far below what a pass over the rows would cost. The numbers are printed: `cargo test --release -p azul-layout --lib frame_of_half`
/// gives the ones of a release build.
#[test]
fn a_frame_of_half_a_million_rows_with_boxes_costs_the_rows_in_view_and_not_the_rows() {
    for (what, held) in [("the fixture's callback", false), ("a grid the app holds", true)] {
        let small = timed(1_000, held);
        let big = timed(500_000, held);
        eprintln!(
            "frame of a table with a column of boxes, {what}: 1,000 rows: table and document built in {} us, {} frames with a layout pass, \
             the dearest {} us (layout {} us); 500,000 rows: built in {} us, {} frames, the dearest {} us (layout {} us)",
            small.build_us,
            small.work.frames,
            small.work.worst.frame_work_us,
            small.work.worst.layout_us,
            big.build_us,
            big.work.frames,
            big.work.worst.frame_work_us,
            big.work.worst.layout_us,
        );
        assert!(big.work.frames >= 1, "{what}: a frame with a layout pass was timed: {:?}", big.work);
        assert!(big.work.worst.layout_us > 0, "{what}: a layout pass was timed: {:?}", big.work.worst);
        assert!(
            big.work.worst.frame_work_us >= big.work.worst.layout_us,
            "{what}: the work of a frame holds its layout pass: {:?}",
            big.work.worst
        );
        assert!(
            big.work.worst.frame_work_us < 2_000_000,
            "{what}: a frame of the table at 500,000 rows takes {} us",
            big.work.worst.frame_work_us
        );
    }
}

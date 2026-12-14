//! The data table under the real mouse and the real keyboard, through the engine's dispatcher on a headless window: a click, Shift+click,
//! Ctrl/Cmd+click, a drag from one row to another and a right click reach the table's own handlers (the hit test of the layout, the
//! pointer capture of a drag, the modifier keys the window holds), and the app hears the next view of each. The pure halves of the same
//! handlers are pinned in `widgets/data_table_mouse_test.rs`; this is the path from the pointer to them.
//!
//! The page is the table alone in a 400 x 300 px box at the window's corner (a header of 30 px, a filter row of 26 px, rows of 26 px), so
//! a point of the window is a point of the table: the row at position `n` is hit at `y = 56 + 26 n + 13`. The app does not rebuild the page
//! (its callback answers `DoNothing`): the table keeps the view of each event for the next, as it does between two rebuilds.

use std::sync::{Arc, Mutex};

use azul_core::{callbacks::Update, dom::Dom, refany::RefAny, styled_dom::StyledDom};

use super::{runner::run_e2e_test_with_dom, E2eTest, E2eTestResult};
use crate::{
    callbacks::CallbackInfo,
    widgets::{
        data_table::{fixtures::small, DataTable, DataTableEvent, DataTableEventKind, DataTableOnEventCallbackType},
        themes::UiTheme,
    },
};

pub(super) type Log = Arc<Mutex<Vec<DataTableEvent>>>;

pub(super) extern "C" fn record(mut data: RefAny, _: CallbackInfo, event: DataTableEvent) -> Update {
    if let Some(log) = data.downcast_ref::<Log>() {
        log.lock().expect("log").push(event);
    }
    Update::DoNothing
}

/// The table of the fixture (1000 rows, five columns) telling its events to `log`.
pub(super) fn table(log: &Log) -> DataTable {
    small()
        .with_theme(UiTheme::Flat)
        .with_on_event(RefAny::new(log.clone()), record as DataTableOnEventCallbackType)
}

/// The table in a 400 x 300 px box at the corner of the window.
pub(super) fn page(table: DataTable) -> StyledDom {
    let mut dom = Dom::create_body().with_child(
        Dom::create_div()
            .with_css("display: flex; flex-direction: column; width: 400px; height: 300px;")
            .with_child(table.dom()),
    );
    let (css, _) = azul_css::parser2::new_from_str(
        "* { margin: 0; padding: 0; } body { width: 400px; height: 300px; }",
    );
    StyledDom::create(&mut dom, css)
}

/// The last row that lies wholly in the window: 56 px of header and filter row, then rows of 26 px up to the 300 px of the window.
pub(super) const LAST_ROW_IN_VIEW: u32 = 8;

/// The y of the middle of the row shown at `position` (the first row in view is position 0 while the table is not scrolled). A point
/// below the window hits nothing, so a row past the last one in view is refused here and not found by a missing event.
pub(super) fn row_y(position: u32) -> f32 {
    assert!(position <= LAST_ROW_IN_VIEW, "row {position} is below the window of 300 px");
    56.0 + 26.0 * position as f32 + 13.0
}

pub(super) const X: f32 = 50.0;

pub(super) fn click(position: u32) -> serde_json::Value {
    serde_json::json!({ "op": "click", "x": X, "y": row_y(position) })
}

pub(super) fn right_click(position: u32) -> serde_json::Value {
    serde_json::json!({ "op": "click", "x": X, "y": row_y(position), "button": "right" })
}

/// Presses `key`. A `key_down` says the WHOLE modifier state at its key: `shift_held` keeps a Shift pressed before it.
pub(super) fn hold(key: &str, shift_held: bool) -> serde_json::Value {
    serde_json::json!({ "op": "key_down", "key": key, "modifiers": { "shift": shift_held } })
}

/// Lets go of every modifier (a `key_up` lists the modifiers still held after it: none).
pub(super) fn release_all() -> serde_json::Value {
    serde_json::json!({ "op": "key_up", "key": "shift" })
}

/// The key of the host's primary shortcut modifier: Cmd on a Mac's conventions, Ctrl elsewhere.
pub(super) fn primary_key() -> &'static str {
    if azul_core::window::mac_shortcut_conventions() {
        "lwin"
    } else {
        "lctrl"
    }
}

pub(super) fn frames() -> [serde_json::Value; 2] {
    [serde_json::json!({ "op": "wait_frame" }), serde_json::json!({ "op": "wait_frame" })]
}

/// Runs `steps` on `page`; every step is followed by two frames, so the pass of one op is done before the next op reads the window.
pub(super) fn run(name: &str, page: StyledDom, steps: Vec<serde_json::Value>) -> E2eTestResult {
    let mut all = vec![serde_json::json!({ "op": "wait_frame" }), serde_json::json!({ "op": "wait_frame" })];
    for step in steps {
        all.push(step);
        all.extend(frames());
    }
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": name,
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": all,
    }))
    .expect("the scenario literal is a valid E2eTest");
    run_e2e_test_with_dom(&test, Some(page))
}

pub(super) fn assert_passes(result: &E2eTestResult) {
    let failures: Vec<String> = result
        .steps
        .iter()
        .filter(|s| s.status != "pass")
        .map(|s| format!("  step {} `{}`: {}", s.step_index, s.op, s.error.clone().unwrap_or_default()))
        .collect();
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "scenario '{}' failed:\n{}",
        result.name,
        failures.join("\n")
    );
}

pub(super) fn events(log: &Log) -> Vec<DataTableEvent> {
    log.lock().expect("log").clone()
}

/// The events of one kind, in the order the app heard them.
pub(super) fn of_kind(log: &Log, kind: DataTableEventKind) -> Vec<DataTableEvent> {
    events(log).into_iter().filter(|e| e.kind == kind).collect()
}

pub(super) fn keys(e: &DataTableEvent) -> Vec<u64> {
    e.view.selection.keys.as_slice().to_vec()
}

#[test]
fn a_click_shift_click_and_ctrl_click_on_rows_select_as_a_list_does() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let result = run(
        "table_click_shift_ctrl",
        page(table(&log)),
        vec![
            click(2),
            hold("shift", false),
            click(5),
            release_all(),
            hold(primary_key(), false),
            click(8),
            click(3),
            release_all(),
            hold("shift", false),
            hold(primary_key(), true),
            click(7),
            release_all(),
        ],
    );
    assert_passes(&result);
    let selects = of_kind(&log, DataTableEventKind::Select);
    let seen: Vec<Vec<u64>> = selects.iter().map(keys).collect();
    assert_eq!(
        seen,
        vec![
            vec![2],
            vec![2, 3, 4, 5],
            vec![2, 3, 4, 5, 8],
            vec![2, 4, 5, 8],
            vec![2, 3, 4, 5, 6, 7, 8],
        ],
        "a plain click, Shift to row 5, Ctrl on 8 adds, Ctrl on 3 takes out, Ctrl+Shift to 7 adds the rows from the anchor 3"
    );
    assert!(selects[1].shift && !selects[1].ctrl, "the event says Shift was held");
    assert!(selects[2].ctrl && !selects[2].shift, "and that the primary key was");
    assert!(selects[4].shift && selects[4].ctrl, "and both");
}

#[test]
fn a_drag_from_one_row_to_another_selects_the_range_and_the_release_ends_it() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let mv = |position: u32| serde_json::json!({ "op": "mouse_move", "x": X, "y": row_y(position) });
    let result = run(
        "table_drag_select",
        page(table(&log)),
        vec![
            mv(2),
            serde_json::json!({ "op": "mouse_down", "x": X, "y": row_y(2) }),
            mv(6),
            mv(4),
            serde_json::json!({ "op": "mouse_up", "x": X, "y": row_y(4) }),
        ],
    );
    assert_passes(&result);
    let selects = of_kind(&log, DataTableEventKind::Select);
    let seen: Vec<Vec<u64>> = selects.iter().map(keys).collect();
    assert_eq!(
        seen,
        vec![vec![2], vec![2, 3, 4, 5, 6], vec![2, 3, 4]],
        "the press selects row 2, the move to row 6 the range, the move back to row 4 the shorter one"
    );
    let drags = of_kind(&log, DataTableEventKind::Drag);
    let release = drags.last().expect("the release is told to the app");
    assert_eq!(release.view.drag.kind, crate::widgets::data_table::DataTableDragKind::None, "no drag is left");
    assert_eq!(keys(release), vec![2, 3, 4], "the release keeps the selection the drag made");
}

#[test]
fn a_right_click_keeps_the_selection_of_a_selected_row_and_replaces_it_on_another() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let result = run(
        "table_right_click",
        page(table(&log)),
        vec![click(2), hold("shift", false), click(5), release_all(), right_click(3), right_click(7)],
    );
    assert_passes(&result);
    let menus = of_kind(&log, DataTableEventKind::ContextMenu);
    assert_eq!(menus.len(), 2, "one menu per right click: {:?}", events(&log).iter().map(|e| e.kind).collect::<Vec<_>>());
    assert_eq!(menus[0].cell.row, 3, "the cell under the pointer");
    assert_eq!(keys(&menus[0]), vec![2, 3, 4, 5], "a click on a selected row keeps the whole selection");
    assert_eq!(menus[1].cell.row, 7);
    assert_eq!(keys(&menus[1]), vec![7], "a row outside the selection is selected alone");
    assert!(menus[0].x > 0.0 && menus[0].y > 0.0, "the menu is asked for at the pointer: ({}, {})", menus[0].x, menus[0].y);
}

#[test]
fn ctrl_a_through_the_keyboard_of_the_window_selects_every_row() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let modifiers = if azul_core::window::mac_shortcut_conventions() {
        serde_json::json!({ "meta": true })
    } else {
        serde_json::json!({ "ctrl": true })
    };
    let result = run(
        "table_select_all",
        page(table(&log)),
        vec![
            serde_json::json!({ "op": "focus_node", "selector": "#data-table" }),
            serde_json::json!({ "op": "key_down", "key": "a", "modifiers": modifiers }),
            serde_json::json!({ "op": "key_up", "key": "a", "modifiers": modifiers }),
        ],
    );
    assert_passes(&result);
    let selects = of_kind(&log, DataTableEventKind::Select);
    assert_eq!(selects.len(), 1, "one Select for the key");
    assert_eq!(selects[0].view.selection.len(), 1000, "every row");
}

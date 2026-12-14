//! The data table's copy under the real keyboard, through the engine's dispatcher on a headless window: Ctrl+A and Ctrl+C on a table of
//! half a million rows put the first 50,000 rows on the clipboard and tell the app so (rows copied, rows selected), the next action takes
//! the note away, and `set_copy_rows` moves the limit. The page is the one of `data_table_mouse_ops_tests.rs`.

use std::sync::{Arc, Mutex};

use super::data_table_mouse_ops_tests::{assert_passes, click, of_kind, page, release_all, run, table, Log};
use crate::widgets::data_table::DataTableEventKind;

/// The modifiers of the window's primary shortcut key: Cmd on a Mac's conventions, Ctrl elsewhere.
pub(super) fn primary() -> serde_json::Value {
    if azul_core::window::mac_shortcut_conventions() {
        serde_json::json!({ "meta": true })
    } else {
        serde_json::json!({ "ctrl": true })
    }
}

/// `primary` + `key`, pressed and let go.
pub(super) fn shortcut(key: &str) -> [serde_json::Value; 2] {
    [
        serde_json::json!({ "op": "key_down", "key": key, "modifiers": primary() }),
        serde_json::json!({ "op": "key_up", "key": key, "modifiers": primary() }),
    ]
}

fn steps_of(parts: Vec<[serde_json::Value; 2]>) -> Vec<serde_json::Value> {
    let mut steps = vec![serde_json::json!({ "op": "focus_node", "selector": "#data-table" })];
    steps.extend(parts.into_iter().flatten());
    steps
}

#[test]
fn ctrl_c_on_half_a_million_selected_rows_copies_50_000_and_the_event_says_so() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let mut t = table(&log);
    t.row_count = 500_000;
    let mut steps = steps_of(vec![shortcut("a"), shortcut("c")]);
    steps.push(release_all());
    steps.push(click(2));
    let result = run("table_copy_cut", page(t), steps);
    assert_passes(&result);

    let selects = of_kind(&log, DataTableEventKind::Select);
    assert_eq!(selects[0].view.selection.len(), 500_000, "Ctrl+A selected every row");

    let copies = of_kind(&log, DataTableEventKind::Copy);
    assert_eq!(copies.len(), 1, "one Copy for one Ctrl+C");
    let copy = &copies[0];
    assert_eq!((copy.index, copy.total), (50_000, 500_000), "50,000 rows copied of 500,000 selected");
    assert_eq!(copy.text.as_str().lines().count(), 50_001, "the titles and 50,000 rows");
    assert_eq!(
        (copy.view.copied_rows, copy.view.copied_of),
        (50_000, 500_000),
        "the view carries the note the table shows as its hint"
    );
    assert_eq!(copy.view.selection.len(), 500_000, "a copy keeps the selection");

    let after = selects.last().expect("the click after the copy");
    assert_eq!(after.view.selection.len(), 1, "the click on a row selects it alone");
    assert_eq!((after.view.copied_rows, after.view.copied_of), (0, 0), "the next action takes the hint away");
}

#[test]
fn the_limit_of_set_copy_rows_is_the_rows_the_copy_holds() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let result = run(
        "table_copy_limit",
        page(table(&log).with_copy_rows(3)),
        steps_of(vec![shortcut("a"), shortcut("c")]),
    );
    assert_passes(&result);
    let copies = of_kind(&log, DataTableEventKind::Copy);
    assert_eq!(copies.len(), 1);
    assert_eq!((copies[0].index, copies[0].total), (3, 1000), "3 rows copied of the 1000 selected");
    assert_eq!(copies[0].text.as_str().lines().count(), 4, "the titles and 3 rows");
}

#[test]
fn a_copy_under_the_limit_leaves_no_hint() {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let result = run(
        "table_copy_whole",
        page(table(&log)),
        vec![
            click(2),
            serde_json::json!({ "op": "key_down", "key": "c", "modifiers": primary() }),
            serde_json::json!({ "op": "key_up", "key": "c", "modifiers": primary() }),
        ],
    );
    assert_passes(&result);
    let copies = of_kind(&log, DataTableEventKind::Copy);
    assert_eq!(copies.len(), 1);
    assert_eq!((copies[0].index, copies[0].total), (1, 1));
    assert_eq!((copies[0].view.copied_rows, copies[0].view.copied_of), (0, 0), "nothing was cut");
}

//! The data table's drag over rows, the pure halves: the drag's origin is an app ROW (it holds when the order changes while the pointer is
//! down), Ctrl / Cmd+drag adds the range to the rows selected before, the pointer held past the top or the bottom edge of the rows scrolls
//! them on a timer tick (`autoscroll_step`), and the rule between a drag-select and a drag out (`rows_draggable`). The real mouse and the
//! timer through the engine's dispatcher are `e2e/data_table_drag_ops_tests.rs`.

use azul_core::window::VirtualKeyCode as K;
use azul_css::AzString;

use super::{fixtures::small, *};

fn keys(view: &DataTableView) -> Vec<u64> {
    view.selection.keys.as_slice().to_vec()
}

/// `small()` shown in the order of its `column`, descending when asked.
fn sorted_by(column: u32, descending: bool) -> DataTable {
    let t = small();
    let mut view = DataTableView::create();
    view.click_sort(column, false);
    if descending {
        view.click_sort(column, false);
    }
    let plan = plan_of(&view, t.columns.as_slice());
    let view = order_now(&t, view, &plan);
    t.with_view(view)
}

/// The app's row shown at `position`.
fn shown(t: &DataTable, position: u32) -> u64 {
    u64::from(t.view.row_at(position, t.row_count).into_option().expect("a row is shown there"))
}

/// The rows shown at the positions `from` to `to` (both ways round), ascending as a selection keeps them.
fn shown_between(t: &DataTable, from: u32, to: u32) -> Vec<u64> {
    let (a, b) = if from <= to { (from, to) } else { (to, from) };
    let mut rows: Vec<u64> = (a..=b).map(|p| shown(t, p)).collect();
    rows.sort_unstable();
    rows
}

/// A press on the cell at `position` x column 0 with the modifiers held.
fn pressed(t: &DataTable, position: u32, shift: bool, ctrl: bool) -> DataTableEvent {
    press(t, &geometry(t), Hit::Cell(position, 0), shift, ctrl, (0.0, 0.0)).expect("a press on a cell")
}

/// `t` with the view of `event`.
fn after(t: &DataTable, event: DataTableEvent) -> DataTable {
    t.clone().with_view(event.view)
}

#[test]
fn the_origin_of_a_drag_is_an_app_row_and_holds_when_the_order_changes_under_the_pointer() {
    let plain = small();
    let down = pressed(&plain, 3, false, false);
    assert_eq!(down.view.drag.kind, DataTableDragKind::Select);
    assert_eq!(down.view.drag.column, 3, "the app row pressed (an unsorted table shows row 3 at position 3)");

    // The press on a sorted table: the drag keeps the app row, which is not the position.
    let sorted = sorted_by(1, true);
    let at_four = pressed(&sorted, 4, false, false);
    assert_eq!(u64::from(at_four.view.drag.column), shown(&sorted, 4));
    assert_ne!(u64::from(at_four.view.drag.column), 4, "the row, not the position");

    // The order changes while the pointer is down: the table is sorted now, and the drag goes on in it.
    let mut changed = sorted_by(1, true);
    changed.view.drag = down.view.drag;
    changed.view.selection = down.view.selection.clone();
    let moved = drag_move(&changed, &geometry(&changed), Some(6), (0.0, 0.0)).expect("a move to the row shown at 6");
    let from = changed.view.position_of(3, changed.row_count).into_option().expect("row 3 is shown");
    assert_eq!(
        keys(&moved.view),
        shown_between(&changed, from, 6),
        "the rows between app row 3 (wherever it is shown now) and the row under the pointer"
    );
    assert_ne!(keys(&moved.view), shown_between(&changed, 3, 6), "not the rows between the positions");
    assert_eq!(moved.view.selection.anchor.into_option(), Some(3), "the anchor is the app row of the press");
}

#[test]
fn a_drag_whose_origin_a_filter_hides_selects_the_row_under_the_pointer_alone() {
    let down = pressed(&small(), 3, false, false);
    let t = small();
    let mut view = DataTableView::create();
    view.set_filter(3, DataTableSortKind::Text, AzString::from("paris"));
    let plan = plan_of(&view, t.columns.as_slice());
    let mut t = t.clone().with_view(order_now(&t, view, &plan));
    assert!(t.view.position_of(3, t.row_count).is_none(), "row 3 is Berlin: the filter hides it");
    t.view.drag = down.view.drag;
    let moved = drag_move(&t, &geometry(&t), Some(2), (0.0, 0.0)).expect("a move");
    assert_eq!(keys(&moved.view), vec![shown(&t, 2)], "the row under the pointer, alone");
    assert_eq!(moved.view.selection.anchor.into_option(), Some(shown(&t, 2)), "and it is the anchor: no row that is not shown is");
}

#[test]
fn a_shift_press_keeps_the_anchor_the_drag_grows_from() {
    let mut t = small();
    t.view = pressed(&t, 2, false, false).view;
    let down = pressed(&t, 6, true, false);
    assert_eq!(keys(&down.view), vec![2, 3, 4, 5, 6], "Shift selects from the anchor to the pressed row");
    assert_eq!(down.view.drag.kind, DataTableDragKind::Select);
    assert_eq!(down.view.drag.column, 2, "the drag grows from the anchor of the rows before it");
    let t = after(&t, down);
    let back = drag_move(&t, &geometry(&t), Some(4), (0.0, 0.0)).expect("a move");
    assert_eq!(keys(&back.view), vec![2, 3, 4]);
}

#[test]
fn a_ctrl_drag_adds_the_range_a_plain_drag_replaces_and_the_release_forgets_the_rows_kept() {
    let mut t = small();
    t.view = pressed(&t, 1, false, false).view;
    t.view = pressed(&t, 8, false, true).view;
    assert_eq!(keys(&t.view), vec![1, 8]);

    let ctrl = pressed(&t, 4, false, true);
    assert_eq!(keys(&ctrl.view), vec![1, 4, 8], "Ctrl+press adds the row");
    assert_eq!(ctrl.view.drag_base.as_slice(), &[1, 8], "the rows selected before the press are kept for the drag");
    let ctrl_table = after(&t, ctrl);
    let geo = geometry(&ctrl_table);

    let down_to_six = drag_move(&ctrl_table, &geo, Some(6), (0.0, 0.0)).expect("a move");
    assert_eq!(keys(&down_to_six.view), vec![1, 4, 5, 6, 8], "the range 4 to 6 is added to the rows before");
    let ctrl_table = after(&ctrl_table, down_to_six);
    let back = drag_move(&ctrl_table, &geo, Some(5), (0.0, 0.0)).expect("back toward the origin");
    assert_eq!(keys(&back.view), vec![1, 4, 5, 8], "the range shrinks, the rows before stay");
    let ctrl_table = after(&ctrl_table, back);
    let above = drag_move(&ctrl_table, &geo, Some(2), (0.0, 0.0)).expect("above the origin");
    assert_eq!(keys(&above.view), vec![1, 2, 3, 4, 8], "the range runs the other way round the origin");
    let ctrl_table = after(&ctrl_table, above);
    let end = drag_end(&ctrl_table).expect("the release");
    assert_eq!(keys(&end.view), vec![1, 2, 3, 4, 8], "the release keeps the selection");
    assert!(end.view.drag_base.is_empty(), "and forgets the rows kept for the drag");
    assert_eq!(end.view.drag.kind, DataTableDragKind::None);

    let plain = pressed(&t, 4, false, false);
    assert!(plain.view.drag_base.is_empty(), "a plain press keeps no rows");
    let plain_table = after(&t, plain);
    let moved = drag_move(&plain_table, &geometry(&plain_table), Some(6), (0.0, 0.0)).expect("a move");
    assert_eq!(keys(&moved.view), vec![4, 5, 6], "a plain drag replaces the rows before");
}

#[test]
fn a_ctrl_drag_over_a_table_that_is_filtered_keeps_only_rows_that_are_shown() {
    let t = small();
    let mut view = DataTableView::create();
    view.set_filter(3, DataTableSortKind::Text, AzString::from("paris"));
    let plan = plan_of(&view, t.columns.as_slice());
    let mut t = t.clone().with_view(order_now(&t, view, &plan));
    // the rows shown are 1, 4, 7, 10, ...: positions 1 and 2 are the app rows 4 and 7
    t.view = pressed(&t, 1, false, false).view;
    t.view = pressed(&t, 2, false, true).view;
    assert_eq!(keys(&t.view), vec![4, 7]);
    let ctrl = pressed(&t, 5, false, true);
    assert_eq!(ctrl.view.drag_base.as_slice(), &[4, 7]);
    // a new filter arrives while the pointer is down: app row 4 is not shown any more, and the rows kept for the drag go with it
    let serial = ctrl.view.query_serial;
    let narrowed = ctrl.view.with_order(serial, (0..40).filter(|r| r % 3 == 1 && *r != 4).collect());
    assert_eq!(narrowed.drag_base.as_slice(), &[7], "only the rows that are still shown stay");
}

#[test]
fn a_table_whose_rows_drag_out_starts_a_pending_press_on_a_selected_row_and_no_drag_select_on_another() {
    let mut t = small().with_rows_draggable(true);
    t.view = click_select(&t, &t.view, 1, false, false);
    t.view = click_select(&t, &t.view, 3, true, false);
    assert_eq!(keys(&t.view), vec![1, 2, 3]);

    let on_selected = pressed(&t, 2, false, false);
    assert_eq!(on_selected.view.drag.kind, DataTableDragKind::Pending, "a press on a selected row waits: it may be a drag out");
    assert_eq!(on_selected.view.drag.column, 2, "the app row that was pressed");
    assert_eq!(keys(&on_selected.view), vec![1, 2, 3], "the selection stays for the drag out");
    let pending = after(&t, on_selected);
    assert!(drag_move(&pending, &geometry(&pending), Some(6), (0.0, 0.0)).is_none(), "a move of a pending press selects no range");
    let up = drag_end(&pending).expect("the release");
    assert_eq!(keys(&up.view), vec![2], "a release without a drag out: that row alone");

    let elsewhere = pressed(&t, 7, false, false);
    assert_eq!(elsewhere.view.drag.kind, DataTableDragKind::None, "a press on an unselected row starts no drag-select");
    assert_eq!(keys(&elsewhere.view), vec![7], "it selects the row, and the row drags out from there");
    let moved = after(&t, elsewhere);
    assert!(drag_move(&moved, &geometry(&moved), Some(9), (0.0, 0.0)).is_none(), "and no move selects a range");
}

#[test]
fn a_pending_press_on_a_sorted_table_is_released_onto_the_app_row_that_was_pressed() {
    let mut t = sorted_by(1, true).with_rows_draggable(true);
    t.view = click_select(&t, &t.view, 2, false, false);
    t.view = click_select(&t, &t.view, 5, true, false);
    let down = pressed(&t, 3, false, false);
    assert_eq!(down.view.drag.kind, DataTableDragKind::Pending);
    assert_eq!(u64::from(down.view.drag.column), shown(&t, 3), "an app row, not the position 3");
    let up = drag_end(&after(&t, down)).expect("the release");
    assert_eq!(keys(&up.view), vec![shown(&t, 3)]);
}

/// The table `small()` with the first row in view `top`, a Select drag from the row shown at `position`, and its geometry.
fn dragging_from(position: u32, top: u32, ctrl: bool) -> (DataTable, Geometry) {
    let mut t = small();
    t.view.top = top;
    let down = pressed(&t, position, false, ctrl);
    let t = after(&t, down);
    let geo = geometry(&t);
    (t, geo)
}

#[test]
fn the_pointer_below_the_last_whole_row_scrolls_down_and_the_selection_reaches_the_last_row_in_view() {
    let (t, geo) = dragging_from(2, 0, false);
    let row_h = row_px(&t);
    let end = geo.body_top + geo.page_rows as f32 * row_h;
    assert!(geo.page_rows >= 5, "a screenful of rows: {}", geo.page_rows);

    let over = autoscroll_step(&t, end - 1.0);
    assert!(over.is_none(), "the pointer over the last whole row scrolls nothing");

    let step = autoscroll_step(&t, end + 3.0).expect("just past the edge: one row");
    assert_eq!(step.kind, DataTableEventKind::Select);
    assert_eq!(step.view.top, 1, "one row");
    let last = geo.page_rows;
    assert_eq!(keys(&step.view), (2..=u64::from(last)).collect::<Vec<u64>>(), "the origin to the last whole row in view");
    assert_eq!(step.view.cursor_row().into_option(), Some(last), "the cursor is that row");
    assert_eq!(step.view.drag.kind, DataTableDragKind::Select, "the drag goes on");
    assert_eq!(step.view.selection.anchor.into_option(), Some(2));

    let farther = autoscroll_step(&t, end + 5.0 * row_h + 1.0).expect("five rows away: six rows a tick");
    assert_eq!(farther.view.top, 6, "faster with the distance");
    let farthest = autoscroll_step(&t, end + 10_000.0 * row_h).expect("very far");
    assert_eq!(farthest.view.top, DRAG_SCROLL_MAX_ROWS, "at most the cap of a tick");
}

#[test]
fn the_pointer_above_the_body_scrolls_up_and_the_selection_reaches_the_first_row_in_view() {
    let (t, geo) = dragging_from(12, 10, false);
    assert_eq!(geo.top, 10, "the table is scrolled to row 10");
    assert_eq!(t.view.drag.column, 12, "the app row of position 12");
    let row_h = row_px(&t);

    assert!(autoscroll_step(&t, geo.body_top + 1.0).is_none(), "over the first row: nothing");
    let step = autoscroll_step(&t, geo.body_top - 2.0).expect("above the body: one row up");
    assert_eq!(step.view.top, 9);
    assert_eq!(keys(&step.view), (9..=12).collect::<Vec<u64>>(), "the first row in view to the origin");
    assert_eq!(step.view.cursor_row().into_option(), Some(9));

    let farther = autoscroll_step(&t, geo.body_top - 3.0 * row_h - 1.0).expect("over the header, further");
    assert_eq!(farther.view.top, 6, "four rows a tick (from the top at 10)");
    let beyond = autoscroll_step(&t, -5_000.0).expect("far above the table");
    assert_eq!(beyond.view.top, 0, "the first row is the least");
    assert_eq!(keys(&beyond.view), (0..=12).collect::<Vec<u64>>());
}

#[test]
fn the_autoscroll_stops_at_the_ends_and_says_nothing_when_nothing_changes() {
    let (t, geo) = dragging_from(2, 0, false);
    // below, scrolled to the end: the selection reaches the last row, then nothing changes
    let mut at_end = t.clone();
    at_end.view.top = geo.max_top;
    let step = autoscroll_step(&at_end, 10_000.0).expect("the selection reaches the last row");
    assert_eq!(step.view.top, geo.max_top, "the view does not scroll past the last page");
    assert_eq!(step.view.cursor_row().into_option(), Some(999), "the last row of the table");
    assert_eq!(keys(&step.view).len(), 998, "the rows 2 to 999");
    let settled = after(&at_end, step);
    assert!(autoscroll_step(&settled, 10_000.0).is_none(), "a second tick has nothing to do");

    // above, at the first row, with the origin there: nothing to do
    let (t, _) = dragging_from(0, 0, false);
    assert!(autoscroll_step(&t, -50.0).is_none(), "the first row is both the origin and the end");

    // no drag, a drag that is not a selection, or a pointer that is not a number
    assert!(autoscroll_step(&small(), 10_000.0).is_none(), "no drag");
    let mut resizing = small();
    resizing.view.drag.kind = DataTableDragKind::ResizeColumn;
    assert!(autoscroll_step(&resizing, 10_000.0).is_none(), "a resize does not scroll rows");
    let (t, _) = dragging_from(2, 0, false);
    assert!(autoscroll_step(&t, f32::NAN).is_none());
}

#[test]
fn the_autoscroll_of_a_ctrl_drag_keeps_the_rows_selected_before() {
    let mut t = small();
    t.view = pressed(&t, 20, false, false).view;
    let down = pressed(&t, 2, false, true);
    let t = after(&t, down);
    let step = autoscroll_step(&t, 10_000.0).expect("a tick");
    let keys = keys(&step.view);
    assert!(keys.contains(&20), "row 20 stays: {keys:?}");
    assert!(keys.contains(&2) && keys.contains(&10), "and the range from the origin to the last row in view is added: {keys:?}");
}

#[test]
fn how_many_rows_a_tick_scrolls_grows_with_the_distance_to_the_cap() {
    assert_eq!(drag_scroll_rows(0.0, 26.0), 1);
    assert_eq!(drag_scroll_rows(25.9, 26.0), 1, "less than a row away");
    assert_eq!(drag_scroll_rows(26.0, 26.0), 2, "a whole row away");
    assert_eq!(drag_scroll_rows(260.0, 26.0), 11);
    assert_eq!(drag_scroll_rows(1.0e9, 26.0), DRAG_SCROLL_MAX_ROWS);
    assert_eq!(drag_scroll_rows(f32::INFINITY, 26.0), 1, "no number, the slowest step");
    assert_eq!(drag_scroll_rows(100.0, 0.0), 1, "no row height, the slowest step");
}

#[test]
fn a_drag_never_targets_the_part_of_a_row_that_is_cut_off() {
    let t = small();
    let geo = geometry(&t);
    assert!(geo.rows.len() > geo.page_rows as usize, "the cut-off row below the last whole one is in view");
    let last_whole = geo.page_rows - 1;
    assert_eq!(nearest_row(&geo, 10_000.0), Some(last_whole), "far below: the last whole row");
    let cut_off = &geo.rows[geo.page_rows as usize];
    assert_eq!(nearest_row(&geo, cut_off.start + 1.0), Some(last_whole), "over the cut-off row: the last whole one");
    assert_eq!(nearest_row(&geo, -10.0), Some(0), "above: the first");
}

#[test]
fn every_end_of_a_drag_forgets_the_rows_kept_for_it() {
    let mut t = small();
    t.view = pressed(&t, 1, false, false).view;
    let ctrl = pressed(&t, 4, false, true);
    assert!(!ctrl.view.drag_base.is_empty());
    let mut view = ctrl.view;
    view.end_drag();
    assert!(view.drag_base.is_empty());
    assert_eq!(view.drag.kind, DataTableDragKind::None);

    // Escape in the middle of a drag
    let ctrl = pressed(&t, 4, false, true);
    let held = after(&t, ctrl);
    let geo = geometry(&held);
    let escape = table_key(&held, &geo, K::Escape, false, false).expect("Escape ends the drag");
    assert!(escape.view.drag_base.is_empty() && escape.view.drag.kind == DataTableDragKind::None);

    // a click on a box, a double click and a right click while a drag was in flight
    let boxed = held.clone().with_row_checkboxes(true);
    let ticked = check_press(&boxed, 3, false, false).expect("a box");
    assert!(ticked.view.drag_base.is_empty());
    let menu = context_menu_at(&held, Hit::Cell(2, 0), (0.0, 0.0), (0.0, 0.0), false, false).expect("a menu");
    assert!(menu.view.drag_base.is_empty());
}

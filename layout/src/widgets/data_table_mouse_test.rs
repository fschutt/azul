//! What the data table's mouse does today, pinned: the drag-select range, the clicks of a sorted table in the order shown, the right
//! click's selection, Ctrl+A under a filter and Ctrl+drag. The pure halves of the handlers (`press`, `drag_move`, `drag_end`,
//! `context_menu_at`, `table_key`): the real mouse through the engine's dispatcher is `e2e/data_table_mouse_ops_tests.rs`.
//!
//! A test here says what the code does. The day a rule changes the commit that changes the rule changes its test, and says so. The drag's
//! autoscroll, Ctrl+drag and the origin of a drag are in `data_table_drag_test.rs`.

use azul_core::window::VirtualKeyCode as K;
use azul_css::{corety::U64Vec, AzString};

use super::{fixtures::small, *};

fn keys(view: &DataTableView) -> Vec<u64> {
    view.selection.keys.as_slice().to_vec()
}

/// `small()` shown in the order of its `column` (descending when asked): the order the table makes at once.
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

/// `small()` showing only the rows `text` passes in the City column.
fn in_city(text: &str) -> DataTable {
    let t = small();
    let mut view = DataTableView::create();
    view.set_filter(3, DataTableSortKind::Text, AzString::from(text));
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
fn pressed(t: &DataTable, geo: &Geometry, position: u32, shift: bool, ctrl: bool) -> DataTableEvent {
    press(t, geo, Hit::Cell(position, 0), shift, ctrl, (0.0, 0.0)).expect("a press on a cell")
}

#[test]
fn a_drag_selects_the_rows_from_the_pressed_one_to_the_one_under_the_pointer() {
    let mut t = small();
    let geo = geometry(&t);
    let down = pressed(&t, &geo, 2, false, false);
    assert_eq!(down.kind, DataTableEventKind::Select);
    assert_eq!(down.view.drag.kind, DataTableDragKind::Select, "a press on a row starts a drag-select");
    assert_eq!(down.view.drag.column, 2, "the drag knows the app row it started on (the same as the position in an unsorted table)");
    assert_eq!(keys(&down.view), vec![2]);
    t.view = down.view;

    let out = drag_move(&t, &geo, Some(6), (0.0, 0.0)).expect("the pointer moved to another row");
    assert_eq!(out.kind, DataTableEventKind::Select);
    assert_eq!(keys(&out.view), vec![2, 3, 4, 5, 6], "the origin to the row under the pointer");
    assert_eq!(out.view.selection.anchor.into_option(), Some(2), "the origin stays the anchor");
    assert_eq!(out.view.cursor_row().into_option(), Some(6), "the cursor is under the pointer");
    t.view = out.view;

    let back = drag_move(&t, &geo, Some(4), (0.0, 0.0)).expect("back toward the origin");
    assert_eq!(keys(&back.view), vec![2, 3, 4], "the range shrinks again");
    t.view = back.view;

    let above = drag_move(&t, &geo, Some(0), (0.0, 0.0)).expect("above the origin");
    assert_eq!(keys(&above.view), vec![0, 1, 2], "the range runs the other way round the origin");
    assert_eq!(above.view.selection.anchor.into_option(), Some(2));
    t.view = above.view;

    assert!(
        drag_move(&t, &geo, Some(0), (0.0, 0.0)).is_none(),
        "a move that stays on the row under the pointer says nothing"
    );
    assert!(drag_move(&t, &geo, None, (0.0, 0.0)).is_none(), "no row under the pointer, no event");

    let end = drag_end(&t).expect("the release ends the drag");
    assert_eq!(end.kind, DataTableEventKind::Drag);
    assert_eq!(end.view.drag.kind, DataTableDragKind::None);
    assert_eq!(keys(&end.view), vec![0, 1, 2], "the release keeps the selection");
}

#[test]
fn a_drag_on_a_sorted_table_takes_the_rows_between_as_they_are_shown() {
    let mut t = sorted_by(1, true);
    let geo = geometry(&t);
    let down = pressed(&t, &geo, 3, false, false);
    t.view = down.view;
    let out = drag_move(&t, &geo, Some(7), (0.0, 0.0)).expect("a move");
    assert_eq!(keys(&out.view), shown_between(&t, 3, 7), "the rows shown at 3 to 7");
    let app_order: Vec<u64> = (3..=7).collect();
    assert_ne!(keys(&out.view), app_order, "not the rows 3 to 7 of the app");
}

#[test]
fn clicks_on_a_sorted_table_follow_the_order_shown() {
    let mut t = sorted_by(1, true);
    let geo = geometry(&t);

    t.view = pressed(&t, &geo, 3, false, false).view;
    assert_eq!(keys(&t.view), vec![shown(&t, 3)], "a plain click: the row shown there, alone");
    assert_eq!(t.view.selection.anchor.into_option(), Some(shown(&t, 3)));

    t.view = pressed(&t, &geo, 7, true, false).view;
    assert_eq!(keys(&t.view), shown_between(&t, 3, 7), "Shift: the rows shown from the anchor to the click");
    assert_eq!(t.view.selection.anchor.into_option(), Some(shown(&t, 3)), "the anchor stays");

    t.view = pressed(&t, &geo, 10, false, true).view;
    let mut want = shown_between(&t, 3, 7);
    want.push(shown(&t, 10));
    want.sort_unstable();
    assert_eq!(keys(&t.view), want, "Ctrl: the row is added, the rest stays");
    assert_eq!(t.view.selection.anchor.into_option(), Some(shown(&t, 10)), "Ctrl moves the anchor");

    t.view = pressed(&t, &geo, 12, true, true).view;
    want.extend(shown_between(&t, 10, 12));
    want.sort_unstable();
    want.dedup();
    assert_eq!(keys(&t.view), want, "Ctrl+Shift: the rows shown from the anchor to the click are added");

    t.view = pressed(&t, &geo, 5, false, true).view;
    want.retain(|k| *k != shown(&t, 5));
    assert_eq!(keys(&t.view), want, "Ctrl on a selected row takes it out");
}

#[test]
fn a_right_click_on_a_sorted_table_hands_over_the_selection_as_app_rows_in_ascending_order() {
    // The Code column sorted downwards shows rows 999, 998, 997 ... top to bottom.
    let mut t = sorted_by(4, true);
    assert_eq!((shown(&t, 0), shown(&t, 1), shown(&t, 2)), (999, 998, 997));
    let geo = geometry(&t);
    t.view = pressed(&t, &geo, 0, false, false).view;
    t.view = pressed(&t, &geo, 2, true, false).view;

    let e = context_menu_at(&t, Hit::Cell(1, 0), (50.0, 120.0), (50.0, 120.0), false, false).expect("a menu");
    assert_eq!(e.kind, DataTableEventKind::ContextMenu);
    assert_eq!(e.cell.row, 998, "the cell is the APP's row shown at position 1");
    assert_eq!(keys(&e.view), vec![997, 998, 999], "the keys are the app's rows, ascending, not the order shown");
    let positions: Vec<Option<u32>> = keys(&e.view)
        .iter()
        .map(|k| e.view.position_of(u32::try_from(*k).expect("a small row"), t.row_count).into_option())
        .collect();
    assert_eq!(
        positions,
        vec![Some(2), Some(1), Some(0)],
        "position_of is what tells where each of them is shown"
    );
    assert_eq!((e.x, e.y), (50.0, 120.0));

    let alone = context_menu_at(&t, Hit::Cell(6, 0), (50.0, 120.0), (50.0, 120.0), false, false).expect("a menu");
    assert_eq!(keys(&alone.view), vec![shown(&t, 6)], "a row outside the selection is selected alone");
    assert_eq!(alone.cell.row, 993);

    let empty = context_menu_at(&t, Hit::Nothing, (5.0, 500.0), (5.0, 500.0), false, false).expect("a menu for the table");
    assert!(empty.view.selection.is_empty(), "empty space clears it");
    assert_eq!(empty.cell.row, u32::MAX);
}

#[test]
fn ctrl_a_selects_the_rows_a_filter_shows_and_the_selection_stays_when_the_filter_goes() {
    let t = small();
    let all = table_key(&t, &geometry(&t), K::A, false, true).expect("Ctrl+A");
    assert_eq!(all.kind, DataTableEventKind::Select);
    assert_eq!(all.view.selection.len(), 1000, "no filter: every row");

    let t = in_city("paris");
    assert_eq!(t.view.shown_count(t.row_count), 333, "a third of the rows are in Paris");
    let all = table_key(&t, &geometry(&t), K::A, false, true).expect("Ctrl+A");
    assert_eq!(all.view.selection.len(), 333, "with a filter: the rows shown, not the rows of the app");
    assert!(
        keys(&all.view).iter().all(|k| k % 3 == 1),
        "the rows of Paris are the ones whose number leaves 1 over three"
    );

    let mut cleared = all.view.clone();
    cleared.clear_filters();
    assert_eq!(cleared.shown_count(1000), 1000);
    assert_eq!(cleared.selection.len(), 333, "the filter goes, the selection stays");

    let again = table_key(&t.clone().with_view(all.view), &geometry(&t), K::A, false, true).expect("Ctrl+A again");
    assert_eq!(again.view.selection.len(), 333, "a second Ctrl+A selects the same rows: there is no way back to none by it");
}

#[test]
fn a_selection_made_before_a_filter_keeps_only_the_rows_the_filter_shows() {
    let t = small();
    let mut view = DataTableView::create();
    view.selection.select_keys(U64Vec::from_vec(vec![0, 1, 2, 3, 4, 5]));
    view.set_filter(3, DataTableSortKind::Text, AzString::from("paris"));
    let plan = plan_of(&view, t.columns.as_slice());
    let filtered = order_now(&t, view, &plan);
    assert_eq!(keys(&filtered), vec![1, 4], "the rows of Paris among them");
    let mut cleared = filtered;
    cleared.clear_filters();
    assert_eq!(keys(&cleared), vec![1, 4], "the rows the filter hid do not come back");
}

#[test]
fn a_drag_that_starts_with_ctrl_adds_the_range_and_keeps_the_rows_selected_before() {
    let mut t = small();
    t.view = click_select(&t, &t.view, 1, false, false);
    t.view = click_select(&t, &t.view, 8, false, true);
    assert_eq!(keys(&t.view), vec![1, 8]);
    let geo = geometry(&t);

    let down = pressed(&t, &geo, 5, false, true);
    assert_eq!(keys(&down.view), vec![1, 5, 8], "Ctrl+press adds the row");
    assert_eq!(down.view.drag.kind, DataTableDragKind::Select, "and starts a drag-select");
    t.view = down.view;

    let out = drag_move(&t, &geo, Some(7), (0.0, 0.0)).expect("a move");
    assert_eq!(
        keys(&out.view),
        vec![1, 5, 6, 7, 8],
        "the range from the origin is added to the rows picked before the press"
    );
}

#[test]
fn a_table_whose_rows_drag_out_starts_no_drag_select_from_an_unselected_row() {
    let t = small().with_rows_draggable(true);
    let geo = geometry(&t);
    let down = pressed(&t, &geo, 2, false, false);
    assert_eq!(keys(&down.view), vec![2], "the press still selects the row");
    assert_eq!(down.view.drag.kind, DataTableDragKind::None, "no drag-select starts");
    let moved = drag_move(&t.with_view(down.view), &geo, Some(5), (0.0, 0.0));
    assert!(moved.is_none(), "a move after it selects nothing");
}

//! What a right click on the data table hands the app, the pure halves: the selected rows in the order they show
//! (`DataTableView::selected_rows_shown`), the pointer in table and window pixels, and the keys the right click was made with
//! (`context_menu_at`). The real right click through the engine's dispatcher is `e2e/data_table_menu_ops_tests.rs`.

use azul_css::AzString;

use super::{fixtures::small, *};

fn keys(view: &DataTableView) -> Vec<u64> {
    view.selection.keys.as_slice().to_vec()
}

/// `small()` shown in the order of its `column`.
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

/// A right click on the cell at `position` with the keys held, at (5, 6) in the table and (35, 46) in the window.
fn menu(t: &DataTable, position: u32, shift: bool, ctrl: bool) -> DataTableEvent {
    context_menu_at(t, Hit::Cell(position, 0), (5.0, 6.0), (35.0, 46.0), shift, ctrl).expect("a menu")
}

#[test]
fn the_selected_rows_come_in_the_order_the_table_shows_them() {
    let mut t = small();
    t.view.selection.select_keys(azul_css::corety::U64Vec::from_vec(vec![9, 1, 5]));
    assert_eq!(t.view.selected_rows_shown(t.row_count).as_slice(), &[1, 5, 9], "no order: the app's, ascending");

    // by Name, ascending: the rows of one name stay in the app's order, so the order turns where one name ends and the next begins
    let mut sorted = sorted_by(0, false);
    let row_at = |t: &DataTable, p: u32| t.view.row_at(p, t.row_count).into_option().expect("shown");
    let turn = (0..sorted.row_count - 1)
        .find(|&p| row_at(&sorted, p) > row_at(&sorted, p + 1))
        .expect("a table sorted by a column with repeats has a place where its rows turn back");
    sorted.view = click_select(&sorted, &sorted.view, turn + 1, false, false);
    sorted.view = click_select(&sorted, &sorted.view, turn, true, false);
    let shown = sorted.view.selected_rows_shown(sorted.row_count);
    let want = vec![row_at(&sorted, turn), row_at(&sorted, turn + 1)];
    assert_eq!(shown.as_slice(), want.as_slice(), "the two rows, top to bottom, the larger index of the app first");
    assert!(want[0] > want[1], "a sorted table shows its rows in an order that is not the app's");
}

#[test]
fn a_row_the_filters_hide_or_the_app_no_longer_has_is_not_in_the_list() {
    let t = small();
    let mut view = DataTableView::create();
    view.set_filter(3, DataTableSortKind::Text, AzString::from("paris"));
    let plan = plan_of(&view, t.columns.as_slice());
    let mut t = t.clone().with_view(order_now(&t, view, &plan));
    t.view.selection.select_keys(azul_css::corety::U64Vec::from_vec(vec![1, 2, 4, 3000]));
    assert_eq!(t.view.selected_rows_shown(t.row_count).as_slice(), &[1, 4], "Paris is every row 1 of 3: 2 is Rome, 3000 is not a row");

    let mut plain = small();
    plain.view.selection.select_keys(azul_css::corety::U64Vec::from_vec(vec![5, 999, 1000, 5_000_000_000]));
    assert_eq!(plain.view.selected_rows_shown(plain.row_count).as_slice(), &[5, 999], "rows past the count, or past u32, are dropped");
    assert!(small().view.selected_rows_shown(1000).is_empty(), "nothing selected, nothing listed");
}

#[test]
fn a_right_click_on_a_selected_row_keeps_the_whole_selection_whatever_keys_are_held() {
    let mut t = small();
    t.view = click_select(&t, &t.view, 2, false, false);
    t.view = click_select(&t, &t.view, 4, true, false);
    assert_eq!(keys(&t.view), vec![2, 3, 4]);
    for (shift, ctrl) in [(false, false), (true, false), (false, true), (true, true)] {
        let e = menu(&t, 3, shift, ctrl);
        assert_eq!(keys(&e.view), vec![2, 3, 4], "shift {shift}, ctrl {ctrl}: the selection stays");
        assert_eq!((e.shift, e.ctrl), (shift, ctrl), "the event says which keys were held");
        assert_eq!(e.cell.row, 3);
    }
}

#[test]
fn a_right_click_on_a_row_that_is_not_selected_selects_it_as_a_left_click_with_the_same_keys_does() {
    let mut t = small();
    t.view = click_select(&t, &t.view, 2, false, false);
    t.view = click_select(&t, &t.view, 3, false, true);
    assert_eq!(keys(&t.view), vec![2, 3]);

    assert_eq!(keys(&menu(&t, 7, false, false).view), vec![7], "no key: the row alone");
    assert_eq!(keys(&menu(&t, 7, false, true).view), vec![2, 3, 7], "Ctrl / Cmd: the row is added to the selection");
    assert_eq!(keys(&menu(&t, 7, true, false).view), vec![3, 4, 5, 6, 7], "Shift: the rows from the anchor (row 3) to the row");
    assert_eq!(keys(&menu(&t, 7, true, true).view), vec![2, 3, 4, 5, 6, 7], "both: the rows from the anchor are added");
    for (shift, ctrl) in [(false, false), (true, false), (false, true), (true, true)] {
        let e = menu(&t, 7, shift, ctrl);
        assert_eq!(e.view.cursor_row().into_option(), Some(7), "the cursor is the row under the pointer");
        assert_eq!((e.shift, e.ctrl), (shift, ctrl));
    }
}

#[test]
fn the_event_holds_the_pointer_in_table_and_window_pixels() {
    let t = small();
    let e = menu(&t, 1, false, false);
    assert_eq!((e.x, e.y), (5.0, 6.0), "in the table");
    assert_eq!((e.window_x, e.window_y), (35.0, 46.0), "in the window");
    let empty = context_menu_at(&t, Hit::Nothing, (5.0, 500.0), (35.0, 540.0), true, true).expect("a menu for the table");
    assert_eq!(empty.cell.row, u32::MAX, "empty space: the table's own menu");
    assert!(empty.view.selection.is_empty(), "and no row is selected for it, whatever keys are held");
    assert_eq!((empty.window_x, empty.window_y), (35.0, 540.0));
}

#[test]
fn the_menu_key_gives_the_cell_in_table_pixels_and_the_handler_adds_the_corner_of_the_table() {
    let mut t = small();
    t.view = click_select(&t, &t.view, 2, false, false);
    let geo = geometry(&t);
    let e = table_key(&t, &geo, VirtualKeyCode::Apps, false, false).expect("the menu key");
    assert_eq!(e.kind, DataTableEventKind::ContextMenu);
    assert!(e.y > 0.0, "the cursor's cell is in view: its foot is under the header and the rows above it ({}, {})", e.x, e.y);
    assert_eq!((e.window_x, e.window_y), (0.0, 0.0), "the pure half knows no window: the handler places the event");
}

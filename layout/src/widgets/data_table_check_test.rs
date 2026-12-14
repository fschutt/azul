//! The data table's column of boxes: the geometry (a column before every column, never scrolled), the hit test, the click of a box, the
//! Space key, the right click on a box, and the nodes a screen reader reads (a `CheckButton` named by its row). The real mouse and the
//! screen reader's default action through the engine's dispatcher are `e2e/data_table_check_ops_tests.rs`.

use azul_core::a11y::{AccessibilityInfo, AccessibilityRole, AccessibilityState};
use azul_core::window::VirtualKeyCode as K;
use azul_css::corety::U64Vec;

use super::{fixtures::small, *};

fn boxed() -> DataTable {
    small().with_row_checkboxes(true)
}

fn keys(view: &DataTableView) -> Vec<u64> {
    view.selection.keys.as_slice().to_vec()
}

/// `t` after the click on the box of the row shown at `position`, through the table's own `press`.
fn ticked(t: &DataTable, position: u32, shift: bool, ctrl: bool) -> DataTable {
    let geo = geometry(t);
    let event = press(t, &geo, Hit::Check(position), shift, ctrl, (0.0, 0.0)).expect("a click on a box");
    assert_eq!(event.kind, DataTableEventKind::Select, "a box ends in the Select event of a row click");
    t.clone().with_view(event.view)
}

/// The rows' DOM of `t` in the flat look, under the app theme the tests share.
fn rows_of(t: DataTable) -> Dom {
    content_dom(resolve(t.with_theme(crate::widgets::themes::UiTheme::Flat)))
}

#[test]
fn a_checkbox_click_toggles_one_row_and_keeps_the_others() {
    let mut t = boxed();
    t.view.active_column = 3;
    let t = ticked(&t, 2, false, false);
    assert_eq!(keys(&t.view), vec![2], "the first click ticks the row");
    let t = ticked(&t, 5, false, false);
    assert_eq!(keys(&t.view), vec![2, 5], "a box adds to the selection: the other row stays");
    assert_eq!(t.view.selection.anchor.into_option(), Some(5), "the row of the click is the anchor");
    assert_eq!(t.view.cursor_row().into_option(), Some(5), "and the cursor");
    let t = ticked(&t, 2, false, false);
    assert_eq!(keys(&t.view), vec![5], "a second click on a ticked box takes the row out");
    assert_eq!(t.view.active_column, 3, "the column of boxes is no cell of the cursor: the cursor's column stays");
    assert_eq!(t.view.drag.kind, DataTableDragKind::None, "no drag starts from a box");
}

#[test]
fn a_checkbox_click_ends_a_drag_that_was_in_flight_and_starts_none() {
    let mut t = boxed();
    t.view.drag = DataTableDrag {
        kind: DataTableDragKind::Select,
        column: 3,
        ..DataTableDrag::default()
    };
    let t = ticked(&t, 1, false, false);
    assert_eq!(t.view.drag.kind, DataTableDragKind::None);
    let rows = boxed().with_rows_draggable(true);
    let t = ticked(&rows, 1, false, false);
    assert_eq!(t.view.drag.kind, DataTableDragKind::None, "a table whose rows drag out starts no pending drag from a box either");
}

#[test]
fn shift_click_on_a_checkbox_adds_the_range_from_the_anchor() {
    let t = ticked(&boxed(), 2, false, false);
    let t = ticked(&t, 8, false, false);
    assert_eq!(keys(&t.view), vec![2, 8]);
    let t = ticked(&t, 5, true, false);
    assert_eq!(
        keys(&t.view),
        vec![2, 5, 6, 7, 8],
        "the rows from the anchor (8) to the box are added; the row ticked before stays"
    );
    assert_eq!(t.view.selection.anchor.into_option(), Some(8), "the anchor stays");
    assert_eq!(t.view.cursor_row().into_option(), Some(5), "the cursor is the row of the click");
    assert_eq!(ticked(&t, 0, true, true).view.selection.keys, ticked(&t, 0, true, false).view.selection.keys, "Ctrl and Shift is Shift");
}

#[test]
fn shift_click_without_an_anchor_ticks_the_row_alone() {
    let t = ticked(&boxed(), 4, true, false);
    assert_eq!(keys(&t.view), vec![4]);
}

#[test]
fn ctrl_or_cmd_click_on_a_checkbox_is_a_plain_click() {
    let plain = ticked(&ticked(&boxed(), 2, false, false), 6, false, false);
    let with_ctrl = ticked(&ticked(&boxed(), 2, false, true), 6, false, true);
    assert_eq!(plain.view.selection, with_ctrl.view.selection);
    assert_eq!(keys(&with_ctrl.view), vec![2, 6]);
}

#[test]
fn a_checkbox_follows_the_order_shown_on_a_sorted_table() {
    let mut view = DataTableView::create();
    view.click_sort(4, false);
    view.click_sort(4, false);
    let t = boxed();
    let plan = plan_of(&view, t.columns.as_slice());
    let t = t.clone().with_view(order_now(&t, view, &plan));
    // Code descending: position 0 shows row 999
    assert_eq!(t.view.row_at(0, t.row_count).into_option(), Some(999));
    let t = ticked(&t, 1, false, false);
    assert_eq!(keys(&t.view), vec![998], "the box of a position ticks the row shown there");
    let t = ticked(&t, 4, true, false);
    assert_eq!(
        keys(&t.view),
        vec![995, 996, 997, 998],
        "Shift adds the rows from the anchor to the box in the order shown, not the app's numbers between"
    );
}

#[test]
fn a_box_past_the_last_row_of_a_stale_order_does_nothing() {
    let mut t = boxed();
    t.view.ordered = true;
    t.view.order = azul_css::corety::U32Vec::from_vec(vec![3, 9000]);
    let geo = geometry(&t);
    assert!(press(&t, &geo, Hit::Check(1), false, false, (0.0, 0.0)).is_none(), "row 9000 is not a row of the app");
    assert!(press(&t, &geo, Hit::Check(7), false, false, (0.0, 0.0)).is_none(), "no row is shown there");
}

#[test]
fn the_checkbox_column_is_frozen_and_the_data_columns_keep_their_indices() {
    let none = geometry(&small());
    assert_eq!(none.check_width, 0.0, "a table without boxes has no such column");
    let t = boxed();
    let geo = geometry(&t);
    assert_eq!(geo.check_width, CHECK_COLUMN_PX, "44 px at the text size 1");
    let first = geo.columns.first().expect("a column in view");
    assert_eq!((first.index, first.start), (0, CHECK_COLUMN_PX), "column 0 is still the app's column 0, after the boxes");
    let indices: Vec<u32> = geo.columns.iter().map(|c| c.index).collect();
    assert_eq!(indices[..3], [0, 1, 2], "the app's column indices do not move");
    assert!(geo.frozen_width >= CHECK_COLUMN_PX, "the boxes are part of the frozen width");
    assert_eq!(geo.rows.len(), none.rows.len(), "the boxes take no row from the table");

    // The hit test: the box of the row, the box of the header, the cells after them.
    let y_row = |p: u32| geo.rows[p as usize].start + 5.0;
    assert_eq!(hit_test(&geo, 10.0, y_row(3)), Hit::Check(3));
    assert_eq!(hit_test(&geo, CHECK_COLUMN_PX - 0.5, y_row(3)), Hit::Check(3), "up to the last px of the column");
    assert_eq!(hit_test(&geo, CHECK_COLUMN_PX + 1.0, y_row(3)), Hit::Cell(3, 0));
    assert_eq!(hit_test(&geo, 10.0, 5.0), Hit::HeaderCheck);
    assert_eq!(hit_test(&geo, 10.0, geo.header_height + 5.0), Hit::Nothing, "the filter row has nothing under the boxes");
    assert_eq!(hit_test(&geo, CHECK_COLUMN_PX + 10.0, 5.0), Hit::Header(0), "the header of column 0 starts after the boxes");
    assert_eq!(hit_test(&geo, CHECK_COLUMN_PX + 10.0, geo.header_height + 5.0), Hit::Filter(0));
    assert_eq!(hit_test(&geo, 10.0, geo.body_bottom + 1.0), Hit::Nothing);

    // Scrolled to the right the boxes stay where they are and the columns slide under them.
    let mut scrolled = t.clone();
    scrolled.view.left_column = 2;
    let moved = geometry(&scrolled);
    assert_eq!(moved.check_width, CHECK_COLUMN_PX);
    assert_eq!(moved.columns.first().map(|c| (c.index, c.start)), Some((2, CHECK_COLUMN_PX)));
    assert_eq!(hit_test(&moved, 10.0, y_row(3)), Hit::Check(3));

    // A frozen data column follows the boxes.
    let frozen = geometry(&t.clone().with_frozen_columns(1));
    assert_eq!(frozen.columns.first().map(|c| (c.index, c.start)), Some((0, CHECK_COLUMN_PX)));
    assert_eq!(frozen.frozen_width, CHECK_COLUMN_PX + 120.0 + FREEZE_LINE_PX, "the boxes, the frozen column, the freeze line");
}

#[test]
fn the_checkbox_column_is_at_least_44_px_and_follows_a_larger_text() {
    let wide = |scale: f32| geometry(&boxed().with_text_scale(scale)).check_width;
    assert_eq!(wide(1.0), 44.0);
    assert_eq!(wide(0.8), 44.0, "a smaller text does not make the hit smaller");
    assert_eq!(wide(2.0), 88.0, "a larger text makes it as much wider");
}

#[test]
fn on_a_phone_the_box_is_a_finger_sized_hit_in_a_48_px_row() {
    // The phone's table (412 dp wide, rows of 48 px, no filter row).
    let t = small().with_row_checkboxes(true).with_row_height(48.0).with_show_filter_row(false).with_viewport(412.0, 800.0);
    let geo = geometry(&t);
    assert!(geo.check_width >= 44.0, "{} px", geo.check_width);
    assert_eq!(geo.rows[0].size, 48.0);
    assert_eq!(geo.rows[1].start - geo.rows[0].start, 48.0);
    let (x, y) = (geo.check_width / 2.0, geo.rows[2].start + 24.0);
    assert_eq!(hit_test(&geo, x, y), Hit::Check(2), "the middle of the cell's lower half");
    assert_eq!(hit_test(&geo, geo.check_width - 1.0, geo.rows[2].start + 47.0), Hit::Check(2), "the whole cell is the hit, to its corners");
    assert_eq!(hit_test(&geo, 0.0, geo.rows[2].start), Hit::Check(2));
    // The box is as large as its cell, so a finger needs no aim.
    let dom = rows_of(t.with_view(DataTableView::create()));
    let cell = &dom.children.as_ref()[1].children.as_ref()[0];
    let node = &cell.children.as_ref()[0];
    let info = node.root.get_accessibility_info().expect("a role");
    assert_eq!(info.role, AccessibilityRole::CheckButton);
}

#[test]
fn space_toggles_the_cursor_row_when_the_table_has_checkboxes() {
    let t = ticked(&boxed(), 3, false, false);
    let geo = geometry(&t);
    // The cursor is on row 3, which is ticked: Space takes it out.
    let off = table_key(&t, &geo, K::Space, false, false).expect("Space toggles in a table with boxes");
    assert_eq!(off.kind, DataTableEventKind::Select);
    assert!(off.view.selection.keys.is_empty(), "the cursor's row is out");
    let on = table_key(&t.clone().with_view(off.view), &geo, K::Space, false, false).expect("and in again");
    assert_eq!(keys(&on.view), vec![3]);
    // The Space of the Control key is still the same key.
    let ctrl = table_key(&t, &geo, K::Space, false, true).expect("Ctrl+Space stays");
    assert!(ctrl.view.selection.keys.is_empty());
    // Shift+Space is nothing.
    assert!(table_key(&t, &geo, K::Space, true, false).is_none());
    // A table without boxes does not take Space (it is a typed character there).
    let plain = small();
    assert!(table_key(&plain, &geometry(&plain), K::Space, false, false).is_none());
    assert!(table_key(&plain, &geometry(&plain), K::Space, false, true).is_some(), "Ctrl+Space as ever");
}

#[test]
fn a_right_click_on_a_box_asks_for_the_menu_of_its_row() {
    let mut t = boxed();
    t.view.active_column = 2;
    let e = context_menu_at(&t, Hit::Check(4), (10.0, 100.0), (10.0, 100.0), false, false).expect("a menu for the row");
    assert_eq!(e.kind, DataTableEventKind::ContextMenu);
    assert_eq!((e.cell.row, e.cell.column), (4, 2), "the row of the box, the cursor's column");
    assert_eq!(keys(&e.view), vec![4], "a row outside the selection is selected alone");
    assert_eq!(e.view.active_column, 2);
    let ticked_rows = ticked(&ticked(&t, 4, false, false), 6, false, false);
    let e = context_menu_at(&ticked_rows, Hit::Check(6), (10.0, 100.0), (10.0, 100.0), false, false).expect("a menu for the row");
    assert_eq!(keys(&e.view), vec![4, 6], "a ticked row keeps the whole selection");
    assert!(context_menu_at(&t, Hit::HeaderCheck, (10.0, 5.0), (10.0, 5.0), false, false).is_none(), "the header's box asks for no menu");
}

#[test]
fn a_drag_that_began_in_the_column_of_boxes_takes_no_row_out() {
    let geo = geometry(&boxed());
    // pressed at 10 px, now 40 px right: it began on a box
    assert!(drag_began_in_boxes(&geo, 50.0, 40.0));
    // pressed at 100 px (a cell), now 130 px
    assert!(!drag_began_in_boxes(&geo, 130.0, 30.0));
    // pressed on the last px of the column and just on its edge
    assert!(drag_began_in_boxes(&geo, 60.0 + CHECK_COLUMN_PX - 0.5, 60.0));
    assert!(!drag_began_in_boxes(&geo, 60.0 + CHECK_COLUMN_PX, 60.0));
    // a table without boxes has no such place
    assert!(!drag_began_in_boxes(&geometry(&small()), 10.0, 5.0));
}

#[test]
fn a_double_click_on_a_box_opens_and_edits_nothing() {
    assert!(double_click(&boxed(), Hit::Check(2)).is_none());
}

// ---- the box of the header ----

/// `small()` with boxes, showing only the rows of `city` (Paris is every third row from 1: 333 of the 1000).
fn boxed_in_city(city: &str) -> DataTable {
    let t = boxed();
    let mut view = DataTableView::create();
    view.set_filter(3, DataTableSortKind::Text, azul_css::AzString::from(city));
    let plan = plan_of(&view, t.columns.as_slice());
    let view = order_now(&t, view, &plan);
    t.with_view(view)
}

/// `t` after a click on the box of the header.
fn header_ticked(t: &DataTable) -> DataTable {
    let geo = geometry(t);
    let event = press(t, &geo, Hit::HeaderCheck, false, false, (0.0, 0.0)).expect("a click on the header's box");
    assert_eq!(event.kind, DataTableEventKind::Select, "the header's box ends in the Select event too");
    t.clone().with_view(event.view)
}

#[test]
fn the_header_checkbox_is_none_some_or_all_over_the_rows_shown() {
    let t = boxed();
    assert_eq!(header_check_state(&t), CheckState::Unticked);
    let one = ticked(&t, 3, false, false);
    assert_eq!(header_check_state(&one), CheckState::Partly, "one row of 1000");
    let all = header_ticked(&one);
    assert_eq!(header_check_state(&all), CheckState::Ticked);
    assert_eq!(all.view.selection.len(), 1000);
    let most = ticked(&all, 10, false, false);
    assert_eq!(header_check_state(&most), CheckState::Partly, "every row but one");
    // a click on "none" and a click on "some" select every row shown, a click on "all" none
    assert_eq!(header_ticked(&t).view.selection.len(), 1000);
    assert_eq!(header_ticked(&one).view.selection.len(), 1000);
    assert_eq!(header_ticked(&most).view.selection.len(), 1000, "some is cleared by nothing: it ticks the rest");
    assert_eq!(header_ticked(&all).view.selection.len(), 0);
    // the table with no rows has nothing to tick
    let empty = small().with_row_checkboxes(true).with_row_count(0);
    assert_eq!(header_check_state(&empty), CheckState::Unticked);
    assert!(press(&empty, &geometry(&empty), Hit::HeaderCheck, false, false, (0.0, 0.0)).is_none());
}

#[test]
fn the_header_checkbox_selects_only_the_rows_a_filter_shows() {
    let t = boxed_in_city("Paris");
    assert_eq!(t.view.shown_count(t.row_count), 333);
    assert_eq!(header_check_state(&t), CheckState::Unticked);
    let all = header_ticked(&t);
    assert_eq!(all.view.selection.len(), 333, "the rows the filter shows, not the 1000");
    assert!(all.view.selection.keys.as_slice().iter().all(|k| k % 3 == 1), "all of them in Paris");
    assert_eq!(header_check_state(&all), CheckState::Ticked, "all of the rows shown is all");
    let one_less = ticked(&all, 0, false, false);
    assert_eq!(header_check_state(&one_less), CheckState::Partly);
    assert_eq!(header_ticked(&all).view.selection.len(), 0);
    // a selection made before the filter keeps only the rows still shown, and the box says so
    let mut view = DataTableView::create();
    view.selection.select_keys(U64Vec::from_vec(vec![0, 1, 4]));
    let before = boxed().with_view(view);
    assert_eq!(header_check_state(&before), CheckState::Partly);
    let mut view = before.view.clone();
    view.set_filter(3, DataTableSortKind::Text, azul_css::AzString::from("Paris"));
    let plan = plan_of(&view, before.columns.as_slice());
    let filtered = before.clone().with_view(order_now(&before, view, &plan));
    assert_eq!(keys(&filtered.view), vec![1, 4], "rows 1 and 4 are in Paris, row 0 is in Berlin");
    assert_eq!(header_check_state(&filtered), CheckState::Partly);
}

#[test]
fn the_header_checkbox_keeps_anchor_and_focus_when_it_clears() {
    let t = ticked(&ticked(&boxed(), 2, false, false), 7, false, false);
    let all = header_ticked(&t);
    assert_eq!(all.view.selection.anchor.into_option(), Some(7), "select-all keeps the anchor ...");
    assert_eq!(all.view.selection.focus.into_option(), Some(7), "... and the cursor");
    let none = header_ticked(&all);
    assert!(none.view.selection.keys.is_empty());
    assert_eq!(none.view.selection.anchor.into_option(), Some(7), "clearing keeps the anchor");
    assert_eq!(none.view.selection.focus.into_option(), Some(7), "and the cursor");
    // with no cursor, select-all puts it on the first row shown
    let from_nothing = header_ticked(&boxed());
    assert_eq!(from_nothing.view.selection.focus.into_option(), Some(0));
    assert_eq!(from_nothing.view.active_column, 0, "the cursor's column stays");
}

#[test]
fn the_header_checkbox_follows_a_sorted_order_and_costs_no_row() {
    let mut view = DataTableView::create();
    view.click_sort(4, false);
    view.click_sort(4, false);
    let t = boxed();
    let plan = plan_of(&view, t.columns.as_slice());
    let t = t.clone().with_view(order_now(&t, view, &plan));
    let all = header_ticked(&t);
    assert_eq!(all.view.selection.len(), 1000);
    assert_eq!(header_check_state(&all), CheckState::Ticked);
    // half a million rows: the state is a count, not a walk, and a click is the select-all of a list
    let big = small().with_row_checkboxes(true).with_row_count(500_000);
    assert_eq!(header_check_state(&big), CheckState::Unticked);
    let started = std::time::Instant::now();
    let everything = header_ticked(&big);
    assert_eq!(everything.view.selection.len(), 500_000);
    assert_eq!(header_check_state(&everything), CheckState::Ticked);
    assert_eq!(header_check_state(&header_ticked(&everything)), CheckState::Unticked);
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
}

// ---- what the build says ----

/// The box node of the row at `position` in `dom` (the rows' DOM: the header row, the filter row, then the rows).
fn box_of_row(dom: &Dom, position: usize, filter_row: bool) -> Option<&Dom> {
    let row = dom.children.as_ref().get(1 + usize::from(filter_row) + position)?;
    row.children.as_ref().first()?.children.as_ref().first()
}

/// The accessible name of `node` as a window in `language` says it: the names are keys of the table's words and the places they fill.
fn name_in(node: &Dom, language: &str) -> Option<String> {
    let info = node.root.get_accessibility_info()?;
    let name = info.accessibility_name.as_ref()?;
    Some(words::spoken(name, node.root.fluent_args.as_deref(), language))
}

#[test]
fn a_checkbox_is_a_check_button_named_by_its_row_and_ticked_with_it() {
    let mut view = DataTableView::create();
    view.selection.select_keys(U64Vec::from_vec(vec![1]));
    let dom = rows_of(boxed().with_view(view));
    let off = box_of_row(&dom, 0, true).expect("a box in the first row");
    let off_info = off.root.get_accessibility_info().expect("a role");
    assert_eq!(off_info.role, AccessibilityRole::CheckButton);
    assert_eq!(name_in(off, "en-US").as_deref(), Some("Select row 1"));
    assert_eq!(name_in(off, "de-DE").as_deref(), Some("Zeile 1 ausw\u{e4}hlen"), "a German window says it in German");
    assert_eq!(off_info.states.as_ref(), &[AccessibilityState::CheckedFalse]);
    let on = box_of_row(&dom, 1, true).expect("a box in the second row");
    let on_info = on.root.get_accessibility_info().expect("a role");
    assert_eq!(name_in(on, "en-US").as_deref(), Some("Select row 2"));
    assert_eq!(on_info.states.as_ref(), &[AccessibilityState::CheckedTrue]);
    // The row says it is selected as before, the box is in its first cell, a `GridCell` of column 1.
    let row = &dom.children.as_ref()[3];
    assert_eq!(row.root.get_accessibility_info().expect("a row").states.as_ref(), &[AccessibilityState::Selected]);
    let cell = &row.children.as_ref()[0];
    let cell_info = cell.root.get_accessibility_info().expect("a cell");
    assert_eq!(cell_info.role, AccessibilityRole::GridCell);
    assert_eq!(name_in(cell, "en-US").as_deref(), Some("Select"), "a cell is named by its column");
    assert_eq!(name_in(cell, "de-DE").as_deref(), Some("Auswahl"));
    assert_eq!(cell_info.column_index.into_option(), Some(1));
    assert_eq!(cell_info.row_index.into_option(), Some(2));
}

#[test]
fn the_cells_of_the_boxes_are_named_so_the_accessibility_lint_finds_nothing_in_the_table() {
    use azul_core::styled_dom::StyledDom;

    let _g = azul_core::diagnostics::test_lock().lock();
    azul_core::diagnostics::clear();
    let page = |dom: Dom| StyledDom::create_from_dom(Dom::create_body().with_child(dom));

    // the check: a cell that declares a role and has no name is what the lint reports
    let anonymous = AccessibilityInfo {
        role: AccessibilityRole::GridCell,
        ..Default::default()
    };
    crate::dom_lint::warn_a11y_shape_in(&page(Dom::create_div().with_accessibility_info(anonymous)), 7101);
    assert!(
        azul_core::diagnostics::any_contains("neither an `accessibility_name`"),
        "the lint says what it is looking for: {:?}",
        azul_core::diagnostics::recorded()
    );
    azul_core::diagnostics::clear();

    let mut view = DataTableView::create();
    view.selection.select_keys(U64Vec::from_vec(vec![1]));
    crate::dom_lint::warn_a11y_shape_in(&page(rows_of(boxed().with_view(view))), 7102);
    assert!(
        !azul_core::diagnostics::any_contains("neither an `accessibility_name`"),
        "the table with boxes declares no anonymous node: {:?}",
        azul_core::diagnostics::recorded()
    );
    azul_core::diagnostics::clear();
}

#[test]
fn the_data_cells_move_up_one_place_when_the_boxes_are_there() {
    let plain = rows_of(small());
    let boxed_dom = rows_of(boxed());
    let place = |dom: &Dom, row: usize, cell: usize| {
        dom.children.as_ref()[row].children.as_ref()[cell]
            .root
            .get_accessibility_info()
            .and_then(|i| i.column_index.into_option())
    };
    // header row (0), filter row (1), a row (2); the first data cell is child 0 without the boxes, child 1 with them
    for row in [0, 1, 2] {
        assert_eq!(place(&plain, row, 0), Some(1), "row {row} without boxes");
        assert_eq!(place(&boxed_dom, row, 1), Some(2), "row {row} with boxes: the app's column 0 is the second place");
        assert_eq!(place(&boxed_dom, row, 2), Some(3));
    }
    assert_eq!(place(&boxed_dom, 0, 0), Some(1), "the header's first place is the header cell of the boxes");
    assert_eq!(place(&boxed_dom, 2, 0), Some(1), "and a row's the cell of its box");
    assert_eq!(
        boxed_dom.children.as_ref()[2].children.as_ref().len(),
        plain.children.as_ref()[2].children.as_ref().len() + 1,
        "one cell more in a row"
    );
}

#[test]
fn a_row_with_no_record_has_no_box() {
    let mut stale = DataTableView::create();
    stale.ordered = true;
    stale.order = azul_css::corety::U32Vec::from_vec(vec![0, 5000]);
    let dom = rows_of(boxed().with_view(stale));
    assert!(box_of_row(&dom, 0, true).is_some());
    assert!(box_of_row(&dom, 1, true).is_none(), "nothing to tick where there is no row");
}

/// The names of the icons of `dom` (and its descendants).
fn icons(dom: &Dom, out: &mut Vec<String>) {
    if let azul_core::dom::NodeType::Icon(name) = dom.root.get_node_type() {
        out.push(name.as_ref().as_str().to_string());
    }
    for child in dom.children.as_ref() {
        icons(child, out);
    }
}

#[test]
fn the_boxes_are_drawn_with_icons_in_both_themes() {
    use crate::widgets::themes::UiTheme;

    let mut view = DataTableView::create();
    view.selection.select_keys(U64Vec::from_vec(vec![1]));
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        let dom = content_dom(resolve(boxed().with_view(view.clone()).with_theme(theme)));
        let mut found = Vec::new();
        icons(&dom, &mut found);
        // a ticked row, an unticked row and a header that is mixed
        for wanted in [CHECK_ON_ICON, CHECK_OFF_ICON, CHECK_PART_ICON] {
            assert!(found.iter().any(|n| n == wanted), "{theme:?}: no `{wanted}` among {found:?}");
        }
    }
}

/// The icon font azul bundles has the glyphs of the boxes: a name it lacks would be drawn as nothing.
#[cfg(feature = "icons")]
#[test]
fn the_glyphs_of_the_boxes_are_in_the_bundled_icon_font() {
    for wanted in [CHECK_ON_ICON, CHECK_OFF_ICON, CHECK_PART_ICON] {
        assert!(
            material_icons::ALL_ICONS.iter().any(|i| material_icons::icon_to_html_name(i) == wanted),
            "`{wanted}` is no icon of the bundled font"
        );
    }
}

/// How many nodes of `dom` carry `class`.
fn nodes_with(dom: Dom, class: &str) -> usize {
    azul_core::styled_dom::StyledDom::create_from_dom(dom)
        .node_data
        .as_ref()
        .iter()
        .filter(|nd| {
            nd.get_ids_and_classes()
                .as_ref()
                .iter()
                .any(|c| matches!(c, azul_core::dom::IdOrClass::Class(s) if s.as_str() == class))
        })
        .count()
}

#[test]
fn a_table_without_boxes_builds_none_and_one_with_them_builds_a_box_in_every_row_in_view() {
    assert_eq!(nodes_with(rows_of(small()), CHECK_CLASS_NAME), 0);
    assert_eq!(nodes_with(rows_of(small()), CHECK_BOX_CLASS_NAME), 0);
    let rows = geometry(&boxed()).rows.len();
    assert_eq!(nodes_with(rows_of(boxed()), CHECK_BOX_CLASS_NAME), rows + 1, "a box in every row in view and the header's");
    assert_eq!(nodes_with(rows_of(boxed()), CHECK_CLASS_NAME), rows + 2, "and a cell in the header row and the filter row");
}

#[test]
fn the_header_checkbox_is_a_check_button_that_can_be_mixed() {
    let header_box = |t: DataTable| -> (AccessibilityRole, Option<String>, Vec<AccessibilityState>, String) {
        let dom = rows_of(t);
        let cell = &dom.children.as_ref()[0].children.as_ref()[0];
        let cell_info = cell.root.get_accessibility_info().expect("the header cell");
        assert_eq!(cell_info.role, AccessibilityRole::ColumnHeader, "the box is in a column header cell");
        assert_eq!(name_in(cell, "en-US").as_deref(), Some("Select"), "named by its column, as the others");
        assert_eq!(cell_info.column_index.into_option(), Some(1));
        let node = &cell.children.as_ref()[0];
        let info = node.root.get_accessibility_info().expect("the box");
        let mut found = Vec::new();
        icons(node, &mut found);
        (
            info.role,
            name_in(node, "en-US"),
            info.states.as_ref().to_vec(),
            found.join(","),
        )
    };
    let none = header_box(boxed());
    assert_eq!(none.0, AccessibilityRole::CheckButton);
    assert_eq!(none.1.as_deref(), Some("Select all rows"));
    assert_eq!(none.2, vec![AccessibilityState::CheckedFalse]);
    assert_eq!(none.3, CHECK_OFF_ICON);
    let some = header_box(ticked(&boxed(), 4, false, false));
    assert_eq!(some.2, vec![AccessibilityState::CheckedMixed], "some of the rows: mixed");
    assert_eq!(some.3, CHECK_PART_ICON);
    let all = header_box(header_ticked(&boxed()));
    assert_eq!(all.2, vec![AccessibilityState::CheckedTrue]);
    assert_eq!(all.3, CHECK_ON_ICON);
    assert_eq!(all.1.as_deref(), Some("Select all rows"), "the name does not change with the state");
}

#[test]
fn the_boxes_say_their_words_from_one_place() {
    assert_eq!(words::select_row(0).said("en-US"), "Select row 1");
    assert_eq!(words::select_row(41).said("en-US"), "Select row 42");
    assert_eq!(words::select_all_rows().said("en-US"), "Select all rows");
    assert_eq!(words::select_column().said("en-US"), "Select");
    assert_eq!(words::select_row(41).said("de-DE"), "Zeile 42 ausw\u{e4}hlen");
    assert_eq!(words::select_all_rows().said("de-DE"), "Alle Zeilen ausw\u{e4}hlen");
}

// ---- the looks ----

#[test]
fn a_table_with_boxes_follows_the_app_theme_and_declares_its_structure_once() {
    use crate::widgets::themes::{theme_blocks::checks, theme_checks, UiTheme};

    checks::assert_follows_the_app_theme(
        "data_table with boxes (rows)",
        || content_dom(resolve(boxed())),
        |t: UiTheme| content_dom(resolve(boxed().with_theme(t))),
    );
    for theme in checks::BOTH {
        let rows = checks::under(theme, || content_dom(resolve(boxed())));
        theme_checks::assert_structure_is_shared(&format!("data_table rows with boxes built for {}", theme.name()), &rows, &[]);
    }
}

#[test]
fn a_ticked_box_wears_the_accent_and_an_unticked_one_the_quiet_ink_in_both_themes() {
    use azul_css::{
        dynamic_selector::{CssPropertyWithConditions, DynamicSelector, ModeCondition},
        props::{
            basic::color::ColorU,
            property::{CssProperty, CssPropertyType},
        },
    };

    use crate::widgets::themes::{flat, flora};

    /// The last ink a look declares at rest by day or at night.
    fn ink(props: &[CssPropertyWithConditions], dark: bool) -> Option<ColorU> {
        props
            .iter()
            .filter(|p| {
                p.property.get_type() == CssPropertyType::TextColor
                    && p.apply_if.as_ref().iter().all(|c| match c {
                        DynamicSelector::Mode(ModeCondition::Dark) => dark,
                        DynamicSelector::Mode(ModeCondition::Light) => !dark,
                        _ => false,
                    })
            })
            .map(|p| p.property.clone())
            .next_back()
            .and_then(|p| match p {
                CssProperty::TextColor(v) => v.get_property().map(|c| c.inner),
                _ => None,
            })
    }

    let flat_look = flat::data_table_look();
    assert_eq!(ink(&flat_look.check, false), Some(flat::LIGHT_SOFT1));
    assert_eq!(ink(&flat_look.check, true), Some(flat::DARK_SOFT1));
    assert_eq!(ink(&flat_look.check_on, false), Some(flat::LIGHT_ACC));
    assert_eq!(ink(&flat_look.check_on, true), Some(flat::DARK_ACC));

    let flora_look = flora::data_table_look();
    assert_eq!(ink(&flora_look.check, false), Some(flora::LIGHT_SOFT1));
    assert_eq!(ink(&flora_look.check, true), Some(flora::DARK_SOFT1));
    assert_eq!(ink(&flora_look.check_on, false), Some(flora::LIGHT_ACC), "the accent on the soft wash of a selected row");
    assert_eq!(
        ink(&flora_look.check_on, true),
        Some(flora::DARK_ON_ACC),
        "at night a selected row is filled with the accent: its ink is the one made for it, not the accent again"
    );
    assert_eq!(ink(&flora_look.header_sorted, true), Some(flora::DARK_GLOW), "the header's ticked box wears the sorted header's accent");
}

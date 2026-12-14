//! PROBE: throwaway, never landed. What the data table does today against the five asks of the forum post.
//! Every line that starts with `PROBE` is a result the report quotes.

use std::time::Instant;

use azul_core::{styled_dom::StyledDom, window::VirtualKeyCode as K};

use super::{fixtures::small, *};

fn keys(v: &DataTableView) -> Vec<u64> {
    v.selection.keys.as_slice().to_vec()
}

fn desc_by_amount(t: &DataTable) -> DataTable {
    let mut v = DataTableView::create();
    v.click_sort(1, false);
    v.click_sort(1, false);
    let plan = plan_of(&v, t.columns.as_slice());
    let view = order_now(t, v, &plan);
    t.clone().with_view(view)
}

fn time<T>(label: &str, n: u32, reps: u32, mut f: impl FnMut() -> T) -> f64 {
    let _warm = std::hint::black_box(f());
    let start = Instant::now();
    for _ in 0..reps {
        let _r = std::hint::black_box(f());
    }
    let per = start.elapsed().as_secs_f64() * 1000.0 / f64::from(reps);
    println!("PROBE perf n={n} op=\"{label}\" ms={per:.3}");
    per
}

// ---- ask 1: mouse selection ----

#[test]
fn probe_1_mouse_click_shift_ctrl_on_rows() {
    let mut t = small();
    let geo = geometry(&t);
    let at = |pos: u32, shift: bool, ctrl: bool, t: &DataTable, geo: &Geometry| {
        press(t, geo, Hit::Cell(pos, 0), shift, ctrl, (0.0, 0.0)).expect("a press on a cell")
    };
    let e = at(2, false, false, &t, &geo);
    println!("PROBE 1a plain click row 2: kind={:?} keys={:?} anchor={:?} focus={:?} drag={:?}", e.kind, keys(&e.view), e.view.selection.anchor, e.view.selection.focus, e.view.drag.kind);
    assert_eq!(keys(&e.view), vec![2]);
    t.view = e.view;
    let e = at(5, true, false, &t, &geo);
    println!("PROBE 1b shift click row 5: keys={:?} anchor={:?} focus={:?}", keys(&e.view), e.view.selection.anchor, e.view.selection.focus);
    assert_eq!(keys(&e.view), vec![2, 3, 4, 5]);
    t.view = e.view;
    let e = at(8, false, true, &t, &geo);
    println!("PROBE 1c ctrl click row 8: keys={:?} anchor={:?}", keys(&e.view), e.view.selection.anchor);
    assert_eq!(keys(&e.view), vec![2, 3, 4, 5, 8]);
    t.view = e.view;
    let e = at(4, false, true, &t, &geo);
    println!("PROBE 1d ctrl click row 4 again (take out): keys={:?}", keys(&e.view));
    assert_eq!(keys(&e.view), vec![2, 3, 5, 8]);
    t.view = e.view;
    let e = at(0, true, true, &t, &geo);
    println!("PROBE 1e ctrl+shift click row 0 (anchor 4): keys={:?}", keys(&e.view));

    // On a sorted table the range follows the rows as SHOWN.
    let s = desc_by_amount(&small());
    let geo = geometry(&s);
    let r0 = s.view.row_at(0, 1000).into_option().unwrap();
    let r1 = s.view.row_at(1, 1000).into_option().unwrap();
    let r2 = s.view.row_at(2, 1000).into_option().unwrap();
    let e = press(&s, &geo, Hit::Cell(0, 0), false, false, (0.0, 0.0)).unwrap();
    let s2 = s.clone().with_view(e.view);
    let e = press(&s2, &geo, Hit::Cell(2, 0), true, false, (0.0, 0.0)).unwrap();
    let mut want = vec![u64::from(r0), u64::from(r1), u64::from(r2)];
    want.sort_unstable();
    println!("PROBE 1f sorted desc, click pos 0 then shift pos 2: shown rows {r0},{r1},{r2} keys={:?}", keys(&e.view));
    assert_eq!(keys(&e.view), want);

    // The selection survives a sort (keys are the app's rows) and a filter drops the hidden rows for good.
    let mut v = DataTableView::create();
    v.selection.select_keys(U64Vec::from_vec(vec![0, 1, 2, 3, 4, 5]));
    let before = t.clone().with_view(v.clone());
    v.click_sort(1, false);
    let plan = plan_of(&v, before.columns.as_slice());
    let sorted = order_now(&before, v.clone(), &plan);
    println!("PROBE 1g selection {{0..5}} then sort by Amount: keys={:?}", keys(&sorted));
    assert_eq!(keys(&sorted), vec![0, 1, 2, 3, 4, 5]);
    let mut f = sorted.clone();
    f.set_filter(3, DataTableSortKind::Text, AzString::from("paris"));
    let plan = plan_of(&f, before.columns.as_slice());
    let filtered = order_now(&before, f, &plan);
    println!("PROBE 1h then filter City=paris: keys={:?}", keys(&filtered));
    let mut cleared = filtered.clone();
    cleared.clear_filters();
    println!("PROBE 1i then the filter is cleared again: keys={:?} (the rows the filter hid are not selected any more)", keys(&cleared));
}

#[test]
fn probe_1_drag_select_and_edge() {
    let mut t = small();
    let geo = geometry(&t);
    let down = press(&t, &geo, Hit::Cell(2, 0), false, false, (0.0, 0.0)).unwrap();
    println!("PROBE 2a press row 2: drag kind={:?} drag.column(shown position)={}", down.view.drag.kind, down.view.drag.column);
    assert_eq!(down.view.drag.kind, DataTableDragKind::Select);
    t.view = down.view;
    let mv = drag_move(&t, &geo, Some(6), (0.0, 0.0)).expect("a move");
    println!("PROBE 2b drag to row 6: keys={:?} top={}", keys(&mv.view), mv.view.top);
    assert_eq!(keys(&mv.view), vec![2, 3, 4, 5, 6]);
    t.view = mv.view;
    let back = drag_move(&t, &geo, Some(4), (0.0, 0.0)).expect("a move");
    println!("PROBE 2c drag back to row 4: keys={:?}", keys(&back.view));
    assert_eq!(keys(&back.view), vec![2, 3, 4]);
    t.view = back.view;
    let up = drag_move(&t, &geo, Some(0), (0.0, 0.0)).expect("a move");
    println!("PROBE 2d drag above the origin to row 0: keys={:?}", keys(&up.view));
    assert_eq!(keys(&up.view), vec![0, 1, 2]);
    let same = drag_move(&t.clone().with_view(up.view.clone()), &geo, Some(0), (0.0, 0.0));
    println!("PROBE 2e a move that stays on the same row: {:?}", same.as_ref().map(|e| e.kind));
    assert!(same.is_none());
    let end = drag_end(&t.clone().with_view(up.view)).expect("a release");
    println!("PROBE 2f release: kind={:?} drag={:?}", end.kind, end.view.drag.kind);

    // Past the bottom edge: no timer, one row per move event, only while a cut row is in view.
    for (label, height) in [("rows cut at the edge (300 px)", 300.0_f32), ("rows fit exactly (264 px + header)", 56.0 + 8.0 * 26.0)] {
        let mut t = small().with_viewport(1200.0, height);
        let geo = geometry(&t);
        println!("PROBE 2g {label}: rows in view={} page_rows={} max_top={}", geo.rows.len(), geo.page_rows, geo.max_top);
        let down = press(&t, &geo, Hit::Cell(1, 0), false, false, (0.0, 0.0)).unwrap();
        t.view = down.view;
        let below = geo.body_bottom + 400.0;
        let mut trace = Vec::new();
        for step in 0..6 {
            let g = geometry(&t);
            let row = nearest_row(&g, below);
            match drag_move(&t, &g, row, (0.0, 0.0)) {
                Some(e) => {
                    t.view = e.view;
                    trace.push(format!("move {step}: target pos {:?} -> top={} sel={}", row, t.view.top, t.view.selection.len()));
                }
                None => trace.push(format!("move {step}: target pos {row:?} -> nothing")),
            }
        }
        println!("PROBE 2g {label}: {}", trace.join(" | "));
    }
}

#[test]
fn probe_1_a_sort_while_the_button_is_down_moves_the_origin() {
    // The drag keeps the SHOWN POSITION it started on, not the row.
    let mut t = small();
    let geo = geometry(&t);
    let down = press(&t, &geo, Hit::Cell(2, 0), false, false, (0.0, 0.0)).unwrap();
    t.view = down.view;
    let s = desc_by_amount(&small());
    let mut v = s.view.clone();
    v.drag = t.view.drag;
    v.selection = t.view.selection.clone();
    let t2 = small().with_view(v);
    let origin_before = t.view.row_at(2, 1000).into_option().unwrap();
    let origin_after = t2.view.row_at(2, 1000).into_option().unwrap();
    let mv = drag_move(&t2, &geo, Some(4), (0.0, 0.0)).expect("a move");
    println!("PROBE 2h the order changes under a held button: the origin was row {origin_before}, position 2 now shows row {origin_after}; the drag to position 4 selects {:?}", keys(&mv.view));
}

#[test]
fn probe_1_ctrl_drag_and_draggable_rows() {
    let mut t = small();
    let geo = geometry(&t);
    t.view = click_select(&t, &t.view, 1, false, false);
    t.view = click_select(&t, &t.view, 8, false, true);
    let down = press(&t, &geo, Hit::Cell(5, 0), false, true, (0.0, 0.0)).unwrap();
    println!("PROBE 7a rows 1 and 8 selected, Ctrl+press on row 5: keys={:?} drag={:?}", keys(&down.view), down.view.drag.kind);
    t.view = down.view;
    let mv = drag_move(&t, &geo, Some(7), (0.0, 0.0)).unwrap();
    println!("PROBE 7b then the drag to row 7: keys={:?}", keys(&mv.view));
    let d = small().with_rows_draggable(true);
    let geo = geometry(&d);
    let down = press(&d, &geo, Hit::Cell(2, 0), false, false, (0.0, 0.0)).unwrap();
    println!("PROBE 7c rows_draggable=true, press on an unselected row: drag.kind={:?}", down.view.drag.kind);
    let mv = drag_move(&d.clone().with_view(down.view), &geo, Some(5), (0.0, 0.0));
    println!("PROBE 7d then a move to row 5: {:?}", mv.map(|e| e.kind));
}

#[test]
fn probe_1_drag_up_past_the_top_edge() {
    let mut t = small();
    t.view.top = 100;
    let geo = geometry(&t);
    let down = press(&t, &geo, Hit::Cell(4, 0), false, false, (0.0, 0.0)).unwrap();
    t.view = down.view;
    let above = geo.body_top - 300.0;
    let mut trace = Vec::new();
    for step in 0..4 {
        let g = geometry(&t);
        let row = nearest_row(&g, above);
        match drag_move(&t, &g, row, (0.0, 0.0)) {
            Some(e) => {
                t.view = e.view;
                trace.push(format!("move {step}: target pos {row:?} -> top={} sel={}", t.view.top, t.view.selection.len()));
            }
            None => trace.push(format!("move {step}: target pos {row:?} -> nothing")),
        }
    }
    println!("PROBE 2i drag up past the top edge (top=100, pressed at pos 4): {}", trace.join(" | "));
}

#[test]
fn probe_3_keys_are_app_rows_ascending_not_shown_order() {
    // Sort the Code column (text "C0000".."C0999") descending: the shown order is row 999, 998, 997 ...
    let t = small();
    let mut v = DataTableView::create();
    v.click_sort(4, false);
    v.click_sort(4, false);
    let plan = plan_of(&v, t.columns.as_slice());
    let t = t.clone().with_view(order_now(&t, v, &plan));
    let shown: Vec<u32> = (0..3).map(|p| t.view.row_at(p, 1000).into_option().unwrap()).collect();
    let v = click_select(&t, &t.view, 0, false, false);
    let t = t.clone().with_view(v);
    let v = click_select(&t, &t.view, 2, true, false);
    let t = t.clone().with_view(v);
    let e = context_menu_at(&t, Hit::Cell(1, 0), 0.0, 0.0).unwrap();
    println!("PROBE 3h Code sorted descending: shown rows top to bottom {shown:?}; ContextMenu cell.row={} selection keys={:?}", e.cell.row, keys(&e.view));
}

// ---- ask 1: right click ----

#[test]
fn probe_1_right_click() {
    let mut t = small();
    let geo = geometry(&t);
    let _ = geo;
    t.view = click_select(&t, &t.view, 1, false, false);
    t.view = click_select(&t, &t.view, 4, true, false);
    t.view = click_select(&t, &t.view, 8, false, true);
    println!("PROBE 3a selection before: {:?}", keys(&t.view));
    let e = context_menu_at(&t, Hit::Cell(3, 2), 50.0, 120.0).unwrap();
    println!("PROBE 3b right click on a SELECTED row (pos 3): kind={:?} cell={:?} keys={:?} x,y=({},{})", e.kind, e.cell, keys(&e.view), e.x, e.y);
    assert_eq!(keys(&e.view), vec![1, 2, 3, 4, 8]);
    let e = context_menu_at(&t, Hit::Cell(6, 0), 50.0, 120.0).unwrap();
    println!("PROBE 3c right click on an UNSELECTED row (pos 6): cell={:?} keys={:?}", e.cell, keys(&e.view));
    assert_eq!(keys(&e.view), vec![6]);
    let e = context_menu_at(&t, Hit::Nothing, 5.0, 500.0).unwrap();
    println!("PROBE 3d right click on empty space: cell.row={} keys={:?}", e.cell.row, keys(&e.view));

    // Sorted: the keys are ascending APP rows, not the shown order.
    let s = desc_by_amount(&small());
    let r0 = s.view.row_at(0, 1000).into_option().unwrap();
    let r1 = s.view.row_at(1, 1000).into_option().unwrap();
    let r2 = s.view.row_at(2, 1000).into_option().unwrap();
    let v = click_select(&s, &s.view, 0, false, false);
    let s = s.clone().with_view(v);
    let v = click_select(&s, &s.view, 2, true, false);
    let s = s.clone().with_view(v);
    let e = context_menu_at(&s, Hit::Cell(1, 0), 0.0, 0.0).unwrap();
    println!("PROBE 3e sorted: shown rows top to bottom {r0},{r1},{r2}; event cell.row={} (an APP row index); selection keys={:?} (ascending app rows, not the shown order)", e.cell.row, keys(&e.view));
    let shown: Vec<Option<u32>> = keys(&e.view).iter().map(|k| e.view.position_of(*k as u32, 1000).into_option()).collect();
    println!("PROBE 3f shown positions of those keys through position_of: {shown:?}");
    // The Menu key.
    let geo = geometry(&s);
    let k = table_key(&s, &geo, K::Apps, false, false).unwrap();
    println!("PROBE 3g Menu key: kind={:?} cell={:?} keys={:?} x,y=({},{})", k.kind, k.cell, keys(&k.view), k.x, k.y);
}

// ---- ask 2: checkbox column, select-all ----

#[test]
fn probe_2_no_checkbox_no_header_select_all() {
    let mut t = small();
    // A header press on a column that does not sort does nothing at all.
    let mut columns = t.columns.as_slice().to_vec();
    columns[0].sortable = false;
    t.columns = DataTableColumnVec::from_vec(columns);
    let geo = geometry(&t);
    let h = press(&t, &geo, Hit::Header(0), false, false, (0.0, 0.0));
    println!("PROBE 4a header click on a column with sortable=false: {:?}", h.as_ref().map(|e| e.kind));
    assert!(h.is_none());

    // An icon cell shows a box, but a click on it is the row's click: it REPLACES the selection.
    let t = small();
    let geo = geometry(&t);
    let mut v = t.view.clone();
    v.selection.select_keys(U64Vec::from_vec(vec![1, 3]));
    let t = t.with_view(v);
    let e = press(&t, &geo, Hit::Cell(5, 0), false, false, (0.0, 0.0)).unwrap();
    println!("PROBE 4b rows 1 and 3 selected, a plain click on the first-column cell of row 5: kind={:?} keys={:?} (no way to say 'toggle')", e.kind, keys(&e.view));
    assert_eq!(keys(&e.view), vec![5]);
    println!("PROBE 4c the event does not say which COLUMN was pressed: event.cell={:?}, view.active_column={}", e.cell, e.view.active_column);

    // Space alone does nothing; Ctrl/Cmd+Space toggles.
    let geo = geometry(&t);
    println!("PROBE 4d Space: {:?}", table_key(&t, &geo, K::Space, false, false).map(|e| e.kind));
    let toggled = table_key(&t, &geo, K::Space, false, true).map(|e| keys(&e.view));
    println!("PROBE 4e Ctrl/Cmd+Space with no cursor: {toggled:?}");
}

#[test]
fn probe_2_select_all_with_a_filter() {
    let t = small();
    let geo = geometry(&t);
    let all = table_key(&t, &geo, K::A, false, true).unwrap();
    println!("PROBE 5a Ctrl+A, no filter: {} of {} rows selected, focus={:?}", all.view.selection.len(), t.row_count, all.view.selection.focus);
    assert_eq!(all.view.selection.len(), 1000);

    let mut v = DataTableView::create();
    v.set_filter(3, DataTableSortKind::Text, AzString::from("paris"));
    let plan = plan_of(&v, t.columns.as_slice());
    let v = order_now(&t, v, &plan);
    let tf = small().with_view(v);
    let geo = geometry(&tf);
    let all = table_key(&tf, &geo, K::A, false, true).unwrap();
    println!("PROBE 5b Ctrl+A with the filter City=paris on: {} of {} rows selected (shown {})", all.view.selection.len(), tf.row_count, tf.view.shown_count(1000));
    let mut cleared = all.view.clone();
    cleared.clear_filters();
    println!("PROBE 5c filter cleared again: {} rows still selected, shown {}", cleared.selection.len(), cleared.shown_count(1000));

    // No filter, but some selected: Ctrl+A again selects all; there is no toggle back and no 'some' state.
    let again = table_key(&small().with_view(all.view.clone()), &geo, K::A, false, true).unwrap();
    println!("PROBE 5d Ctrl+A twice: {} selected (no toggle back to none)", again.view.selection.len());
}

// ---- ask 5: accessibility of what exists ----

#[test]
fn probe_5_a11y_of_rows_and_header() {
    use azul_core::a11y::{AccessibilityRole, AccessibilityState};
    let mut v = DataTableView::create();
    v.selection.select_keys(U64Vec::from_vec(vec![1]));
    let t = small().with_view(v).with_theme(crate::widgets::themes::UiTheme::Flat);
    let grid = t.clone().dom();
    let g = grid.root.get_accessibility_info().unwrap();
    println!("PROBE 6a table node: role={:?} states={:?} value={:?}", g.role, g.states.as_ref(), g.accessibility_value.as_ref().map(|s| s.as_str().to_string()));
    let dom = content_dom(resolve(t));
    let header_row = &dom.children.as_ref()[0];
    let hr = header_row.root.get_accessibility_info().unwrap();
    println!("PROBE 6b header row: role={:?} states={:?}", hr.role, hr.states.as_ref());
    let h0 = header_row.children.as_ref()[0].root.get_accessibility_info().unwrap();
    println!("PROBE 6c first header cell: role={:?} name={:?}", h0.role, h0.accessibility_name.as_ref().map(|s| s.as_str().to_string()));
    let row1 = &dom.children.as_ref()[2 + 1];
    let r1 = row1.root.get_accessibility_info().unwrap();
    println!("PROBE 6d row at position 1 (app row 1, selected): role={:?} row_index={:?} states={:?}", r1.role, r1.row_index.into_option(), r1.states.as_ref());
    assert_eq!(r1.role, AccessibilityRole::Row);
    assert!(r1.states.as_ref().contains(&AccessibilityState::Selected));
    let c = row1.children.as_ref()[0].root.get_accessibility_info().unwrap();
    println!("PROBE 6e a cell: role={:?} row_index={:?} column_index={:?} states={:?}", c.role, c.row_index.into_option(), c.column_index.into_option(), c.states.as_ref());
}

// ---- ask 3: sizes ----

#[test]
fn probe_3_numbers_at_10k_100k_500k() {
    let release = !cfg!(debug_assertions);
    println!("PROBE perf build={}", if release { "release" } else { "debug" });
    for n in [10_000_u32, 100_000, 500_000] {
        let reps = if n >= 500_000 { 3 } else { 10 };
        let plain = small().with_row_count(n);
        let geo = geometry(&plain);

        // One frame: the cells in view asked for, the DOM of the rows built, the DOM styled.
        time("frame: resolve + content_dom (rows in view, unsorted, top=0)", n, reps, || content_dom(resolve(plain.clone())));
        let mut mid = plain.clone();
        mid.view.top = n / 2;
        time("frame: resolve + content_dom (top=n/2)", n, reps, || content_dom(resolve(mid.clone())));
        time("frame: StyledDom::create_from_dom of the rows' DOM", n, reps, || StyledDom::create_from_dom(content_dom(resolve(plain.clone()))));
        time("scroll_by(+3 rows) (a view clone)", n, reps, || scroll_by(&plain, &geo, 3, 0));

        // Sort: read the keys through the data callback and order (the whole job, here and now).
        let mut v = DataTableView::create();
        v.click_sort(1, false);
        let plan = plan_of(&v, plain.columns.as_slice());
        time("sort by a Number column (read_keys through the callback + compute_order)", n, 1, || order_now(&plain, v.clone(), &plan));
        let mut v2 = DataTableView::create();
        v2.click_sort(0, false);
        let plan2 = plan_of(&v2, plain.columns.as_slice());
        time("sort by a Text column", n, 1, || order_now(&plain, v2.clone(), &plan2));
        let mut v3 = DataTableView::create();
        v3.set_filter(3, DataTableSortKind::Text, AzString::from("rom"));
        let plan3 = plan_of(&v3, plain.columns.as_slice());
        time("filter City contains 'rom' (a third of the rows)", n, 1, || order_now(&plain, v3.clone(), &plan3));

        // Select all and what it costs afterwards.
        time("Ctrl+A, unsorted (select_all: Vec of n keys, sort, dedup)", n, reps, || table_key(&plain, &geo, K::A, false, true));
        let sorted = desc_by_amount(&plain);
        let sgeo = geometry(&sorted);
        time("Ctrl+A, sorted (order_keys + select_all_in)", n, reps, || table_key(&sorted, &sgeo, K::A, false, true));
        let all_sorted = {
            let e = table_key(&sorted, &sgeo, K::A, false, true).unwrap();
            sorted.clone().with_view(e.view)
        };
        println!("PROBE perf n={n} select-all selection bytes={} order bytes={}", all_sorted.view.selection.keys.len() * 8, all_sorted.view.order.len() * 4);
        time("view.clone() with select-all + order (one handler copies it ~4 times)", n, reps, || all_sorted.view.clone());
        time("DataTable.clone() with select-all + order (shared_of, every handler call)", n, reps, || all_sorted.clone());
        time("click_select plain on the sorted table (order_keys + select_in)", n, reps, || click_select(&all_sorted, &all_sorted.view, 4, false, false));
        time("click_select ctrl on the sorted table with select-all", n, reps, || click_select(&all_sorted, &all_sorted.view, 4, false, true));
        time("click_select shift on the sorted table with select-all", n, reps, || click_select(&all_sorted, &all_sorted.view, 6, true, false));
        let all_plain = {
            let e = table_key(&plain, &geo, K::A, false, true).unwrap();
            plain.clone().with_view(e.view)
        };
        time("click_select ctrl on the UNSORTED table with select-all (toggle copies the keys)", n, reps, || click_select(&all_plain, &all_plain.view, 4, false, true));

        // One mouse-move of a drag-select on the sorted table.
        let mut dragging = all_sorted.clone();
        dragging.view.selection.anchor = Some(5).into();
        dragging.view.drag = DataTableDrag { column: 2, kind: DataTableDragKind::Select, ..DataTableDrag::default() };
        let mut flip = 0_u32;
        time("drag_move (Select) one step on the sorted table with select-all", n, reps, || {
            flip += 1;
            drag_move(&dragging, &sgeo, Some(3 + (flip % 2) * 3), (0.0, 0.0))
        });

        // Copy of the selection: at most 50,000 rows through the data callback.
        time("copied_rows with select-all on the sorted table (50k rows cap)", n, 1, || copied_rows(&all_sorted));

        // The selection kept to the rows a new order shows.
        time("with_order (retain_in) with select-all kept", n, reps, || {
            let order: Vec<u32> = all_sorted.view.order.as_slice().to_vec();
            let mut view = all_sorted.view.clone();
            view.bump_query_for_probe();
            let serial = view.query_serial;
            view.with_order(serial, order)
        });
    }
}

impl DataTableView {
    fn bump_query_for_probe(&mut self) {
        self.query_serial = self.query_serial.wrapping_add(1);
    }
}

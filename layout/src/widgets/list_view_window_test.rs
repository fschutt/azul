//! A list that shows a window of a long list: the rows it was handed and two spacers, whatever the length of
//! the list, with the place of each row in the whole list told to a screen reader, and the keys that aim at
//! a row outside the window.

use azul_core::{
    dom::{DomId, DomNodeId, NodeId},
    styled_dom::{NodeHierarchyItemId, StyledDom},
    window::VirtualKeyCode,
};

use super::*;
use crate::{callbacks::CallbackChange, widgets::roving::test_support as rv};

/// Every row index an `on_row_click` hears.
struct RowLog {
    seen: Vec<usize>,
}

extern "C" fn record_row(mut data: RefAny, _: CallbackInfo, _: ListViewState, row: usize) -> Update {
    if let Some(mut log) = data.downcast_mut::<RowLog>() {
        log.seen.push(row);
    }
    Update::RefreshDom
}

fn rows_heard(log: &mut RefAny) -> Vec<usize> {
    log.downcast_ref::<RowLog>().expect("a RowLog").seen.clone()
}

/// The text cells of a row.
const CELLS: usize = 3;

/// The nodes of a row: the row, then each cell as a box with its text.
const ROW_NODES: usize = 1 + 2 * CELLS;

/// Rows `first..first + count` of a list, `CELLS` text cells each.
fn rows(first: usize, count: usize) -> ListViewRowVec {
    ListViewRowVec::from_vec(
        (first..first + count)
            .map(|i| ListViewRow {
                cells: DomVec::from_vec(
                    (0..CELLS)
                        .map(|c| {
                            Dom::create_text_do_not_use_without_block_level_wrapper(format!("r{i}c{c}"))
                        })
                        .collect::<Vec<_>>(),
                ),
                height: None.into(),
            })
            .collect::<Vec<_>>(),
    )
}

/// The window `first..first + count` of a list of `total` rows.
fn window(first: usize, count: usize, total: usize) -> ListView {
    ListView::create(StringVec::from_vec(vec![AzString::from("name")]))
        .with_rows(rows(first, count))
        .with_window(first, total, 24)
}

/// The nodes of a styled list.
fn nodes(lv: ListView) -> usize {
    StyledDom::create_from_dom(lv.dom()).node_count()
}

/// The node of row `local` of the window in a [`page`].
fn row_node(local: usize) -> DomNodeId {
    node(9 + ROW_NODES * local)
}

fn node(idx: usize) -> DomNodeId {
    DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(idx))),
    }
}

#[test]
fn a_window_of_a_long_list_is_as_many_nodes_as_the_rows_it_was_handed_whatever_the_length() {
    let mut counts = Vec::new();
    for total in [1_000_usize, 10_000, 100_000] {
        let started = std::time::Instant::now();
        let n = nodes(window(total / 2, 40, total));
        let elapsed = started.elapsed();
        println!("PROBE list_view windowed total={total} nodes={n} ms={:.2}", elapsed.as_secs_f64() * 1000.0);
        assert!(elapsed.as_millis() < 250, "{total} rows: {elapsed:?} for a window of 40");
        counts.push(n);
    }
    assert_eq!(counts[0], counts[1], "the node count does not grow with the list");
    assert_eq!(counts[1], counts[2], "the node count does not grow with the list");
    // 40 rows of three cells (a row, three cell boxes, three texts) and the header and the spacers
    assert!(counts[0] < 40 * 8 + 40, "{} nodes for 40 rows", counts[0]);
}

#[test]
fn the_spacers_stand_for_the_rows_above_and_below_the_window() {
    // rows 600..640 of 1000, each 24 px: 14,400 px above, 8,640 px below
    assert_eq!(spacer_heights(600, 40, 1_000, 24, 0.0, 960.0, None), (14_400.0, 8_640.0));
    // the app's scroll offset is added on top
    assert_eq!(spacer_heights(600, 40, 1_000, 24, 100.0, 960.0, None), (14_500.0, 8_640.0));
    // the app names the height of the whole content: what the window leaves of it goes below
    assert_eq!(
        spacer_heights(600, 40, 1_000, 24, 0.0, 960.0, Some(30_000.0)),
        (14_400.0, 14_640.0)
    );
    // a content shorter than the window leaves no negative spacer
    assert_eq!(spacer_heights(0, 40, 40, 24, 0.0, 960.0, Some(100.0)).1, 0.0);
    // and the DOM has them: a spacer, the 40 rows, a spacer
    let dom = window(600, 40, 1_000).dom();
    assert_eq!(dom.children.as_ref()[1].children.as_ref().len(), 42);
}

#[test]
fn a_list_that_is_handed_all_of_its_rows_is_not_windowed() {
    let dom = ListView::create(StringVec::from_vec(vec![AzString::from("name")]))
        .with_rows(rows(0, 30))
        .dom();
    let rows_box = &dom.children.as_ref()[1];
    assert_eq!(rows_box.children.as_ref().len(), 30, "the rows and nothing else: no spacer");
    assert!(rows_box.root.get_accessibility_info().is_none(), "the rows box is as it always was");
}

#[test]
fn a_screen_reader_hears_the_place_of_a_row_in_the_whole_list_and_the_size_of_the_list() {
    let dom = window(600, 40, 1_000).dom();
    let rows_box = &dom.children.as_ref()[1];
    let list = rows_box.root.get_accessibility_info().expect("the rows box declares the list");
    assert_eq!(list.role, azul_core::a11y::AccessibilityRole::List);
    assert_eq!(list.size_of_set.into_option(), Some(1_000));
    let kids = rows_box.children.as_ref();
    for (i, kid) in kids[1..41].iter().enumerate() {
        let item = kid.root.get_accessibility_info().expect("a row declares itself");
        assert_eq!(item.position_in_set.into_option(), Some(600 + i + 1), "row {}", 600 + i);
    }
}

/// A page of a windowed list: the list is node 2, its header 3, the column 4 (> label 5 > text 6),
/// the rows box 7, the spacer above 8, row `i` of the window at `9 + ROW_NODES * i` (a row, then its cells with their texts).
fn page(lv: ListView) -> StyledDom {
    let page = Dom::create_div().with_children(vec![Dom::create_div(), lv.dom(), Dom::create_div()].into());
    StyledDom::create_from_dom(page)
}

fn key_in_window(
    styled: &StyledDom,
    local_row: usize,
    key: VirtualKeyCode,
) -> (Update, Vec<CallbackChange>) {
    rv::press(styled, row_node(local_row), key, &[]).expect("a row carries a key handler")
}

fn log_and_list(first: usize, count: usize, total: usize) -> (RefAny, StyledDom) {
    let log = RefAny::new(RowLog { seen: Vec::new() });
    let rcb: ListViewOnRowClickCallbackType = record_row;
    let lv = window(first, count, total).with_on_row_click(log.clone(), rcb);
    (log, page(lv))
}

#[test]
fn a_key_that_stays_in_the_window_moves_the_focus_and_the_selection_as_in_a_whole_list() {
    let (mut log, styled) = log_and_list(100, 20, 1_000);
    let (_, changes) = key_in_window(&styled, 5, VirtualKeyCode::Down);
    assert_eq!(rows_heard(&mut log), vec![106], "the row's place in the whole list");
    assert_eq!(rv::focus_request(&changes), Some(row_node(6)));
    assert!(rv::prevented(&changes));
}

#[test]
fn a_key_that_aims_outside_the_window_asks_the_app_for_the_row_and_scrolls_the_box_to_it() {
    let scrolled_to = |changes: &[CallbackChange]| {
        changes.iter().find_map(|c| match c {
            CallbackChange::ScrollTo { position, .. } => Some(position.y),
            _ => None,
        })
    };
    // (the row the key is pressed on, the key, the row the app hears)
    for (local, key, target) in [
        (19, VirtualKeyCode::Down, 120_usize),
        (0, VirtualKeyCode::Up, 99),
        (3, VirtualKeyCode::Home, 0),
        (3, VirtualKeyCode::End, 999),
    ] {
        let (mut log, styled) = log_and_list(100, 20, 1_000);
        let (update, changes) = key_in_window(&styled, local, key);
        assert_eq!(rows_heard(&mut log), vec![target], "{key:?} on row {}", 100 + local);
        assert_eq!(update, Update::RefreshDom, "the app's verdict is forwarded");
        assert!(rv::prevented(&changes), "{key:?}: the key is the list's");
        assert_eq!(rv::focus_request(&changes), None, "the row is not built, the focus stays");
        let y = scrolled_to(&changes).expect("the box is scrolled to the row");
        #[allow(clippy::cast_precision_loss)]
        let expected = target as f32 * 24.0;
        assert!((y - expected).abs() < 0.01, "{key:?}: scrolled to {y}, the row stands at {expected}");
    }
}

#[test]
fn the_ends_of_the_whole_list_hold() {
    // the first row of the whole list, in a window that starts there; the last row, in one that ends there
    for (first, local, key) in [(0, 0, VirtualKeyCode::Up), (980, 19, VirtualKeyCode::Down)] {
        let (mut log, styled) = log_and_list(first, 20, 1_000);
        let (_, changes) = key_in_window(&styled, local, key);
        assert!(rows_heard(&mut log).is_empty(), "{key:?} at the end of the list moved");
        assert!(rv::prevented(&changes));
    }
}

#[test]
fn the_tab_stop_is_the_nearest_row_when_the_window_does_not_hold_the_selection() {
    let lv = window(100, 20, 1_000).with_selected_row(Some(5_usize).into());
    let dom = lv.dom();
    let kids = dom.children.as_ref()[1].children.as_ref();
    let stops = kids[1..21]
        .iter()
        .filter(|k| k.root.get_tab_index() == Some(azul_core::dom::TabIndex::Auto))
        .count();
    assert_eq!(stops, 1, "exactly one row of the window is a tab stop");
    assert_eq!(
        kids[1].root.get_tab_index(),
        Some(azul_core::dom::TabIndex::Auto),
        "the first row of the window, the nearest one to row 5"
    );
}

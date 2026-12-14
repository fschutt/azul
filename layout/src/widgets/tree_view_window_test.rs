//! A tree that shows a window of its rows: the rows it builds and two spacers, whatever the number of rows,
//! with the place of each row among all of them told to a screen reader, and the keys that aim at a row outside
//! the window.

use azul_core::{
    dom::{DomId, DomNodeId, NodeId},
    events::{EventFilter, HoverEventFilter},
    styled_dom::{NodeHierarchyItemId, StyledDom},
    window::VirtualKeyCode as K,
};

use super::*;
use crate::{callbacks::CallbackChange, widgets::roving::test_support as rv};

/// Every row the app hears of through `on_scroll`.
struct Heard {
    rows: Vec<usize>,
}

extern "C" fn record(mut data: RefAny, _: CallbackInfo, row: usize) -> Update {
    if let Some(mut heard) = data.downcast_mut::<Heard>() {
        heard.rows.push(row);
    }
    Update::RefreshDom
}

fn heard(log: &mut RefAny) -> Vec<usize> {
    log.downcast_ref::<Heard>().expect("a Heard").rows.clone()
}

/// A root that is open, over `count` leaves: `count + 1` rows.
fn flat_tree(count: usize) -> TreeViewNode {
    let leaves = (0..count).map(|i| TreeViewNode::new(format!("leaf {i}"))).collect::<Vec<_>>();
    let mut root = TreeViewNode::new("root").with_expanded(true);
    root.children = TreeViewNodeVec::from_vec(leaves);
    root
}

fn windowed(count: usize, first: usize, rows: usize) -> (RefAny, TreeView) {
    let log = RefAny::new(Heard { rows: Vec::new() });
    let cb: TreeViewOnNodeClickCallbackType = record;
    let tree = TreeView::new(flat_tree(count)).with_window(first, rows, 24).with_on_scroll(log.clone(), cb);
    (log, tree)
}

fn node(idx: usize) -> DomNodeId {
    DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(idx))),
    }
}

/// The row nodes of a styled tree, in document order.
fn row_nodes(styled: &StyledDom) -> Vec<usize> {
    styled
        .node_data
        .as_ref()
        .iter()
        .enumerate()
        .filter(|(_, d)| d.has_class(TREE_ROW_CLASS_NAME))
        .map(|(i, _)| i)
        .collect()
}

#[test]
fn a_window_of_a_big_tree_is_as_many_nodes_as_the_rows_it_draws_whatever_the_number_of_rows() {
    let mut counts = Vec::new();
    for total in [1_000_usize, 10_000, 100_000] {
        let started = std::time::Instant::now();
        let n = StyledDom::create_from_dom(windowed(total, total / 2, 40).1.dom()).node_count();
        let elapsed = started.elapsed();
        println!("PROBE tree_view windowed total={total} nodes={n} ms={:.2}", elapsed.as_secs_f64() * 1000.0);
        assert!(elapsed.as_millis() < 250, "{total} rows: {elapsed:?} for a window of 40");
        counts.push(n);
    }
    assert_eq!(counts[0], counts[1], "the node count does not grow with the tree");
    assert_eq!(counts[1], counts[2], "the node count does not grow with the tree");
}

#[test]
fn a_window_draws_the_rows_it_names_and_nothing_else() {
    // rows 0 (root) and 1..=100000 (the leaves); the window starts at row 500
    let styled = StyledDom::create_from_dom(windowed(100_000, 500, 40).1.dom());
    assert_eq!(row_nodes(&styled).len(), 40);
    let texts = |at: usize| {
        let dom = windowed(100_000, 500, 40).1.dom();
        // spacer, children container (40 rows), spacer
        assert_eq!(dom.children.as_ref().len(), 3);
        dom.children.as_ref()[1].children.as_ref()[at].clone()
    };
    assert_eq!(texts(0).root.get_accessibility_info().expect("a row").position_in_set.into_option(), Some(501));
    assert_eq!(texts(39).root.get_accessibility_info().expect("a row").position_in_set.into_option(), Some(540));
}

#[test]
fn a_tree_without_a_window_is_as_it_always_was() {
    let dom = TreeView::new(flat_tree(30)).dom();
    // the root row and its children container: no spacer
    assert_eq!(dom.children.as_ref().len(), 2);
    assert!(dom.root.get_accessibility_info().expect("the tree").size_of_set.is_none());
    assert!(dom.children.as_ref()[0].root.get_accessibility_info().expect("a row").position_in_set.is_none());
}

#[test]
fn a_screen_reader_hears_the_number_of_all_rows_and_the_place_of_each() {
    let dom = windowed(100_000, 500, 40).1.dom();
    let tree = dom.root.get_accessibility_info().expect("the tree is declared");
    assert_eq!(tree.size_of_set.into_option(), Some(100_001));
    let key = |i: usize| dom.children.as_ref()[1].children.as_ref()[i].root.get_key();
    assert!(key(0).is_some(), "a row of a window has a key");
    assert_ne!(key(0), key(1));
    // the same row in another window has the same key
    let other = windowed(100_000, 510, 40).1.dom();
    assert_eq!(other.children.as_ref()[1].children.as_ref()[0].root.get_key(), key(10));
}

fn key_on(styled: &StyledDom, local: usize, key: K) -> (Update, Vec<CallbackChange>) {
    let rows = row_nodes(styled);
    rv::press(styled, node(rows[local]), key, &[]).expect("a row carries a key handler")
}

fn scrolled_to(changes: &[CallbackChange]) -> Option<f32> {
    changes.iter().find_map(|c| match c {
        CallbackChange::ScrollTo { position, .. } => Some(position.y),
        _ => None,
    })
}

#[test]
fn a_key_that_stays_in_the_window_moves_the_focus() {
    let (mut log, tree) = windowed(1_000, 100, 40);
    let styled = StyledDom::create_from_dom(tree.dom());
    let rows = row_nodes(&styled);
    let (_, changes) = key_on(&styled, 5, K::Down);
    assert!(heard(&mut log).is_empty(), "the app is not asked");
    assert_eq!(rv::focus_request(&changes), Some(node(rows[6])));
    assert!(rv::prevented(&changes));
}

#[test]
fn a_key_that_aims_outside_the_window_scrolls_to_the_row_and_asks_the_app_for_it() {
    // (the row of the window the key is pressed on, the key, the row of the whole tree it aims at)
    for (local, key, target) in [
        (39, K::Down, 140_usize),
        (0, K::Up, 99),
        (3, K::Home, 0),
        (3, K::End, 1_000),
    ] {
        let (mut log, tree) = windowed(1_000, 100, 40);
        let styled = StyledDom::create_from_dom(tree.dom());
        let (update, changes) = key_on(&styled, local, key);
        assert_eq!(heard(&mut log), vec![target], "{key:?} on row {}", 100 + local);
        assert_eq!(update, Update::RefreshDom, "the app's verdict is forwarded");
        assert!(rv::prevented(&changes), "{key:?}: the key is the tree's");
        assert_eq!(rv::focus_request(&changes), None, "the row is not built, the focus stays");
        let y = scrolled_to(&changes).expect("the box is scrolled to the row");
        #[allow(clippy::cast_precision_loss)]
        let expected = target as f32 * 24.0;
        assert!((y - expected).abs() < 0.01, "{key:?}: scrolled to {y}, the row stands at {expected}");
    }
}

#[test]
fn the_ends_of_the_whole_tree_hold() {
    // the first row of the tree, in a window that starts there; the last row, in one that ends there
    for (first, local, key) in [(0, 0, K::Up), (961, 39, K::Down)] {
        let (mut log, tree) = windowed(1_000, first, 40);
        let styled = StyledDom::create_from_dom(tree.dom());
        let (_, changes) = key_on(&styled, local, key);
        assert!(heard(&mut log).is_empty(), "{key:?} at the end of the tree moved");
        assert!(rv::prevented(&changes));
    }
}

#[test]
fn left_on_a_child_reaches_its_parent_when_the_window_does_not_hold_it() {
    // an open root over open folders of three leaves each: row 0 root, 1 folder, 2..=4 leaves, 5 folder ...
    let folder = |i: usize| {
        let mut f = TreeViewNode::new(format!("folder {i}")).with_expanded(true);
        f.children = TreeViewNodeVec::from_vec((0..3).map(|j| TreeViewNode::new(format!("leaf {i}.{j}"))).collect::<Vec<_>>());
        f
    };
    let mut root = TreeViewNode::new("root").with_expanded(true);
    root.children = TreeViewNodeVec::from_vec((0..100).map(folder).collect::<Vec<_>>());
    let log = RefAny::new(Heard { rows: Vec::new() });
    let mut log_ref = log.clone();
    let cb: TreeViewOnNodeClickCallbackType = record;
    // the window starts at row 6, the leaf 5.0 of folder 1 (rows: 5 = folder 1, 6.. its leaves)
    let tree = TreeView::new(root).with_window(6, 12, 24).with_on_scroll(log, cb);
    let styled = StyledDom::create_from_dom(tree.dom());
    let (_, changes) = key_on(&styled, 0, K::Left);
    assert_eq!(heard(&mut log_ref), vec![5], "the folder that owns row 6");
    let y = scrolled_to(&changes).expect("scrolled to the parent");
    assert!((y - 5.0 * 24.0).abs() < 0.01);
}

#[test]
fn a_settled_scroll_tells_the_app_the_row_at_the_top() {
    let (mut log, tree) = windowed(1_000, 100, 40);
    let styled = StyledDom::create_from_dom(tree.dom());
    rv::fire(&styled, node(0), EventFilter::Hover(HoverEventFilter::ScrollEnd)).expect("the tree hears a settled scroll");
    assert_eq!(heard(&mut log).len(), 1);
}

#[test]
fn a_tree_that_is_not_a_window_does_not_listen_for_scrolls() {
    let styled = StyledDom::create_from_dom(TreeView::new(flat_tree(30)).dom());
    assert!(rv::fire(&styled, node(0), EventFilter::Hover(HoverEventFilter::ScrollEnd)).is_none());
}

//! The bounds of every node of a big accessibility tree come from ONE reading of the tree.
//!
//! The e2e `get_accessibility_tree` dump asks for the window-space bounds of every node. Asking
//! `window_bounds_of` for each one read the whole tree each time, so a document of 6,000
//! paragraphs (15,000 nodes) needed minutes in a debug build. `WindowBounds` reads the tree once.
//! These tests build a tree by hand, with a transform on the way, and check that both ask the same
//! question and give the same answer, and that the dump of every node of a big tree is quick.
#![cfg(feature = "a11y")]

use accesskit::{Affine, Node, NodeId as A11yNodeId, Rect, Role, TreeInfo, TreeUpdate};
use azul_layout::managers::a11y::{window_bounds_of, WindowBounds};

const ROOT: u64 = 1;
const COLUMN: u64 = 2;
const FIRST_PARAGRAPH: u64 = 10;

fn id(n: u64) -> A11yNodeId {
    A11yNodeId(n)
}

/// A window with a column moved 30 px right and 40 px down, and `paragraphs` paragraphs of two
/// lines each in the column; a paragraph is 20 px high and moved down by its own transform, a line 10 px.
fn document(paragraphs: u64) -> TreeUpdate {
    let mut nodes = Vec::new();
    let mut root = Node::new(Role::Window);
    root.set_bounds(Rect::new(0.0, 0.0, 800.0, 600.0));
    root.set_children(vec![id(COLUMN)]);
    nodes.push((id(ROOT), root));

    let mut column = Node::new(Role::GenericContainer);
    column.set_bounds(Rect::new(0.0, 0.0, 700.0, 500.0));
    column.set_transform(Affine::new([1.0, 0.0, 0.0, 1.0, 30.0, 40.0]));
    column.set_children((0..paragraphs).map(|p| id(FIRST_PARAGRAPH + p * 3)).collect::<Vec<_>>());
    nodes.push((id(COLUMN), column));

    for p in 0..paragraphs {
        let first = FIRST_PARAGRAPH + p * 3;
        let mut paragraph = Node::new(Role::Paragraph);
        // the paragraph is 20 px high in its own space, and its transform moves it down by the paragraphs before it
        paragraph.set_bounds(Rect::new(0.0, 0.0, 700.0, 20.0));
        paragraph.set_transform(Affine::new([1.0, 0.0, 0.0, 1.0, 0.0, p as f64 * 20.0]));
        paragraph.set_children(vec![id(first + 1), id(first + 2)]);
        nodes.push((id(first), paragraph));
        for line in 0..2u64 {
            let mut text = Node::new(Role::TextRun);
            // a line's bounds are in its paragraph's space: only transforms move a node, so the line goes through two
            text.set_bounds(Rect::new(0.0, line as f64 * 10.0, 700.0, line as f64 * 10.0 + 10.0));
            nodes.push((id(first + 1 + line), text));
        }
    }
    TreeUpdate { nodes, tree: Some(TreeInfo::new(id(ROOT))), tree_id: accesskit::TreeId::ROOT, focus: id(ROOT) }
}

#[test]
fn the_bounds_of_a_node_run_through_the_transforms_of_its_parents() {
    let tree = document(3);
    let window = WindowBounds::new(&tree);
    // the column: its own transform moves it
    assert_eq!(window.of(id(COLUMN)), Some(Rect::new(30.0, 40.0, 730.0, 540.0)));
    // the second paragraph (20 px down in the column), then the column moves it
    assert_eq!(window.of(id(FIRST_PARAGRAPH + 3)), Some(Rect::new(30.0, 60.0, 730.0, 80.0)));
    // its second line, 10 px down in the paragraph
    assert_eq!(window.of(id(FIRST_PARAGRAPH + 3 + 2)), Some(Rect::new(30.0, 70.0, 730.0, 80.0)));
    // the window itself, and a node that is not in the tree
    assert_eq!(window.of(id(ROOT)), Some(Rect::new(0.0, 0.0, 800.0, 600.0)));
    assert_eq!(window.of(id(999_999)), None);
}

#[test]
fn reading_the_tree_once_gives_the_answer_of_asking_node_by_node() {
    let tree = document(40);
    let window = WindowBounds::new(&tree);
    for (node, _) in &tree.nodes {
        assert_eq!(window.of(*node), window_bounds_of(&tree, *node), "node {}", node.0);
    }
}

#[test]
fn a_debug_print_of_the_reader_names_its_sizes_and_not_every_node() {
    // 1 window + 1 column + 3 paragraphs of 3 nodes each; every node but the window is a child of one other
    let tree = document(3);
    let printed = format!("{:?}", WindowBounds::new(&tree));
    assert_eq!(printed, "WindowBounds { nodes: 11, children: 10 }");
}

#[test]
fn the_bounds_of_every_node_of_a_big_tree_are_quick() {
    // 7,000 paragraphs are 21,000 nodes. Asked one by one, that is 21,000 readings of 21,000 nodes
    // each, hundreds of millions of hash insertions, which took minutes in a debug build. Once, it
    // is some tens of thousands of insertions and the walks up: a fraction of a second.
    let tree = document(7_000);
    assert_eq!(tree.nodes.len(), 2 + 7_000 * 3);
    let started = std::time::Instant::now();
    let window = WindowBounds::new(&tree);
    let mut with_bounds = 0usize;
    for (node, _) in &tree.nodes {
        if window.of(*node).is_some() {
            with_bounds += 1;
        }
    }
    let took = started.elapsed();
    assert_eq!(with_bounds, tree.nodes.len());
    assert!(took.as_secs_f64() < 10.0, "the bounds of {} nodes took {took:?}", tree.nodes.len());
    // the last line of the last paragraph: 6,999 paragraphs of 20 px, 10 px into the last one, and the column's 40 px
    let last = id(FIRST_PARAGRAPH + 6_999 * 3 + 2);
    assert_eq!(window.of(last), Some(Rect::new(30.0, 6_999.0 * 20.0 + 10.0 + 40.0, 730.0, 6_999.0 * 20.0 + 20.0 + 40.0)));
}

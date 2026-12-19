//! The handles of an editable table: which nodes there are, what a press, a move and a release on them do to the document
//! (one undo step), and that a read-only table has none.

use std::sync::{Arc, Mutex};

use azul_core::{
    dom::{DomId, DomNodeId, NodeId, NodeType},
    styled_dom::{NodeHierarchyItemId, StyledDom},
};
use azul_css::{corety::U32Vec, props::property::CssPropertyType};

use super::*;
use crate::{
    callbacks::CallbackChange,
    widgets::{
        rich_text::doc::{RichBlock, RichBlockKind, RichTextDoc},
        rich_text_editor::{
            RichTextEditor, RichTextEditorOnChangeCallbackType, RichTextEditorState, DEFAULT_HOST_ID,
        },
        roving::test_support as rv,
    },
};

type Log = Arc<Mutex<Vec<RichTextEditorState>>>;

extern "C" fn record(mut data: RefAny, _: CallbackInfo, state: RichTextEditorState) -> Update {
    if let Some(log) = data.downcast_ref::<Log>() {
        log.lock().expect("log").push(state);
    }
    Update::DoNothing
}

/// A paragraph, then a table of 3 rows and 3 columns (block 1).
fn doc() -> RichTextDoc {
    RichTextDoc::from_blocks(vec![
        RichBlock::paragraph("Plan"),
        RichBlock::new(RichBlockKind::Table(RichTable::create_empty(3, 3)), vec![]),
    ])
}

fn editor_of(doc: RichTextDoc) -> (RichTextEditor, Log) {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let editor = RichTextEditor::create(RichTextEditorState::create(doc))
        .with_on_change(RefAny::new(log.clone()), record as RichTextEditorOnChangeCallbackType);
    (editor, log)
}

/// The page host of the editor, as a document shows it.
fn page(editor: RichTextEditor) -> Dom {
    editor.page_doms(U32Vec::from_vec(vec![0]), 0, 1).as_slice()[0].clone()
}

fn with_class<'a>(dom: &'a Dom, class: &str, out: &mut Vec<&'a Dom>) {
    if dom.root.has_class(class) {
        out.push(dom);
    }
    for child in dom.children.as_ref() {
        with_class(child, class, out);
    }
}

fn count(dom: &Dom, class: &str) -> usize {
    let mut found = Vec::new();
    with_class(dom, class, &mut found);
    found.len()
}

fn has_id(dom: &Dom, id: &str) -> bool {
    dom.root.has_id(id) || dom.children.as_ref().iter().any(|child| has_id(child, id))
}

fn node(index: usize) -> DomNodeId {
    DomNodeId { dom: DomId::ROOT_ID, node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(index))) }
}

fn index_of(styled: &StyledDom, id: &str) -> usize {
    let nodes = styled.node_data.as_container();
    (0..nodes.len()).find(|i| nodes[NodeId::new(*i)].has_id(id)).unwrap_or_else(|| panic!("no node with id {id}"))
}

/// Every node laid out 100 x 30 at the window's origin: each column shows 100 px, each row 30 px.
fn laid_out(styled: &StyledDom) -> Vec<(usize, (f32, f32))> {
    (0..styled.node_data.as_ref().len()).map(|i| (i, (100.0, 30.0))).collect()
}

fn window(event: WindowEventFilter) -> EventFilter {
    EventFilter::Window(event)
}

/// The writes of `changes` to the width (or height) of nodes: `(node, px)`.
fn size_writes(changes: &[CallbackChange], ty: CssPropertyType) -> Vec<(usize, f32)> {
    changes
        .iter()
        .filter_map(|change| match change {
            CallbackChange::ChangeNodeCssProperties { node_id, properties, .. } => {
                properties.as_ref().iter().find(|p| p.get_type() == ty).map(|p| {
                    let px = match p {
                        CssProperty::Width(v) => match v.get_property() {
                            Some(LayoutWidth::Px(px)) => px.number.get(),
                            _ => f32::NAN,
                        },
                        CssProperty::Height(v) => match v.get_property() {
                            Some(LayoutHeight::Px(px)) => px.number.get(),
                            _ => f32::NAN,
                        },
                        _ => f32::NAN,
                    };
                    (node_id.index(), px)
                })
            }
            _ => None,
        })
        .collect()
}

#[test]
fn an_editable_table_has_a_border_for_each_column_and_row_and_two_adds_and_a_grip_per_row() {
    let dom = page(editor_of(doc()).0);
    // a strip on every cell not in the last column: 3 rows x 2 borders; the strips of a column stand one above the other
    assert_eq!(count(&dom, TABLE_COLUMN_BORDER_CLASS), 6);
    for column in 0..2 {
        for row in 0..3 {
            assert!(has_id(&dom, &format!("{DEFAULT_HOST_ID}-1-colb-{column}-{row}")), "column {column}, row {row}");
        }
    }
    assert!(!has_id(&dom, &format!("{DEFAULT_HOST_ID}-1-colb-2-0")), "no border after the last column");
    // a strip on the bottom of every cell: 3 rows x 3 cells
    assert_eq!(count(&dom, TABLE_ROW_BORDER_CLASS), 9);
    for row in 0..3 {
        assert!(has_id(&dom, &format!("{DEFAULT_HOST_ID}-1-rowb-{row}-0")), "row {row}");
        assert!(has_id(&dom, &format!("{DEFAULT_HOST_ID}-1-rowh-{row}")), "the grip of row {row}");
    }
    assert_eq!(count(&dom, TABLE_ROW_HANDLE_CLASS), 3, "one grip for each row");
    assert_eq!(count(&dom, TABLE_ADD_ROW_CLASS), 1);
    assert_eq!(count(&dom, TABLE_ADD_COLUMN_CLASS), 1);
    // all of them are handles and islands, and none is text
    assert_eq!(count(&dom, TABLE_HANDLE_CLASS), 6 + 9 + 3 + 2);
    assert_eq!(count(&dom, rich_html::ISLAND_CLASS), 6 + 9 + 3 + 2);
}

#[test]
fn a_read_only_table_has_no_handles() {
    let (editor, _) = editor_of(doc());
    let dom = page(editor.with_read_only(true));
    assert_eq!(count(&dom, TABLE_HANDLE_CLASS), 0);
}

#[test]
fn a_cell_keeps_its_text_block_as_its_first_child_and_the_handles_follow_it() {
    let mut doc = doc();
    assert!(doc.set_table_cell(1, 0, 0, "Day"));
    let dom = page(editor_of(doc).0);
    let mut cells = Vec::new();
    with_class(&dom, "__azul-rte-block", &mut cells);
    let table = cells.iter().find(|n| matches!(n.root.get_node_type(), NodeType::Table)).expect("the table");
    let first = &table.children.as_ref()[0].children.as_ref()[0];
    let children = first.children.as_ref();
    // child 0 is the text in a block of its own (a cell with handles: the table is as wide as its words, beside the absolute
    // handles), so the engine's cell paths, which read the cell's place and not the depth under it, hold
    let text = &children[0];
    assert!(matches!(text.root.get_node_type(), NodeType::P), "the text's paragraph is child 0");
    assert!(matches!(text.children.as_ref()[0].root.get_node_type(), NodeType::Text(_)), "the text is in it");
    assert!(children[1..].iter().all(|child| child.root.has_class(rich_html::ISLAND_CLASS)));
    assert_eq!(table.children.as_ref().len(), 3, "the rows are the table's only children");
}

#[test]
fn the_table_reads_back_without_its_handles_and_with_its_sizes() {
    let mut doc = doc();
    assert!(doc.set_table_cell(1, 1, 2, "Canoes"));
    assert!(doc.resize_table_column(1, 0, 30, &[100, 100, 100]));
    assert!(doc.resize_table_row(1, 1, 20, 30));
    let want = doc.blocks()[1].table().expect("a table").clone();
    let dom = page(editor_of(doc).0);
    let blocks = rich_html::blocks_from_doms(dom.children.as_ref());
    let read = blocks
        .into_iter()
        .find_map(|b| match b.kind {
            Some(RichBlockKind::Table(table)) => Some(table),
            _ => None,
        })
        .expect("the table is read back");
    assert_eq!(read, want);
    assert_eq!(read.column_widths_px(), Some(&[130, 70, 100][..]));
    assert_eq!(read.row_height_px(1), Some(50));
}

#[test]
fn a_cell_takes_the_width_of_its_column_and_the_height_of_its_row() {
    let mut doc = doc();
    assert!(doc.resize_table_column(1, 1, -20, &[100, 100, 100]));
    assert!(doc.resize_table_row(1, 2, 10, 30));
    let dom = page(editor_of(doc).0);
    let mut cells = Vec::new();
    with_class(&dom, "__azul-rte-block", &mut cells);
    let table = cells.iter().find(|n| matches!(n.root.get_node_type(), NodeType::Table)).expect("the table");
    assert!(table.root.has_class("__azul-rte-table-columns-100-80-120"), "{:?}", table.root.get_ids_and_classes());
    assert!(table.root.has_class("__azul-rte-table-rows-0-0-40"));
}

#[test]
fn dragging_a_column_border_resizes_the_two_columns_beside_it_and_the_release_is_one_undo_step() {
    let (editor, log) = editor_of(doc());
    let styled = StyledDom::create_from_dom(page(editor));
    let sizes = laid_out(&styled);
    let strip = node(index_of(&styled, &format!("{DEFAULT_HOST_ID}-1-colb-0-1")));
    let host = rv::nodes_with_handler(&styled, window(WindowEventFilter::MouseMove))[0];
    let (down, to) = ((100.0, 45.0), (140.0, 45.0));

    rv::fire_in_sized(&styled, strip, EventFilter::Hover(HoverEventFilter::MouseDown), rv::mouse_at(down, true), down, &sizes)
        .expect("the strip takes the press");
    // inside the slop: still a press
    let (_, near) = rv::fire_in_sized(&styled, host, window(WindowEventFilter::MouseMove), rv::mouse_at((102.0, 45.0), true), (102.0, 45.0), &sizes)
        .expect("the host follows the pointer");
    assert!(size_writes(&near, CssPropertyType::Width).is_empty());
    // past it: the two columns take their new widths in every row
    let (_, moved) = rv::fire_in_sized(&styled, host, window(WindowEventFilter::MouseMove), rv::mouse_at(to, true), to, &sizes)
        .expect("the host follows the pointer");
    let writes = size_writes(&moved, CssPropertyType::Width);
    assert_eq!(writes.len(), 6, "two columns in three rows: {writes:?}");
    assert_eq!(writes.iter().filter(|(_, px)| (*px - 140.0).abs() < 0.01).count(), 3);
    assert_eq!(writes.iter().filter(|(_, px)| (*px - 60.0).abs() < 0.01).count(), 3);
    assert!(log.lock().expect("log").is_empty(), "nothing is final before the release");

    let (update, _) = rv::fire_in_sized(&styled, host, window(WindowEventFilter::MouseUp), rv::mouse_at(to, false), to, &sizes)
        .expect("the host takes the release");
    assert_eq!(update, Update::RefreshDom);
    let states = log.lock().expect("log");
    assert_eq!(states.len(), 1, "one change, told once");
    let table = states[0].doc.blocks()[1].table().expect("a table");
    assert_eq!(table.column_widths_px(), Some(&[140, 60, 100][..]));
    assert_eq!(states[0].history.undo_stack.as_ref().len(), 1, "one undo step");
}

#[test]
fn a_finger_drags_a_row_by_its_grip() {
    let (editor, log) = editor_of(doc());
    let styled = StyledDom::create_from_dom(page(editor));
    let sizes = laid_out(&styled);
    let grip = node(index_of(&styled, &format!("{DEFAULT_HOST_ID}-1-rowh-1")));
    let host = rv::nodes_with_handler(&styled, window(WindowEventFilter::TouchMove))[0];
    let (down, to) = ((-8.0, 45.0), (-8.0, 65.0));

    rv::fire_in_sized(&styled, grip, EventFilter::Hover(HoverEventFilter::TouchStart), rv::finger_at(down), down, &sizes)
        .expect("the grip takes the touch");
    let (_, moved) = rv::fire_in_sized(&styled, host, window(WindowEventFilter::TouchMove), rv::finger_at(to), to, &sizes)
        .expect("the host follows the finger");
    let writes = size_writes(&moved, CssPropertyType::Height);
    assert_eq!(writes.len(), 3, "the three cells of the row: {writes:?}");
    assert!(writes.iter().all(|(_, px)| (*px - 50.0).abs() < 0.01), "{writes:?}");

    rv::fire_in_sized(&styled, host, window(WindowEventFilter::TouchEnd), rv::finger_at(to), to, &sizes)
        .expect("the host takes the end of the touch");
    let states = log.lock().expect("log");
    assert_eq!(states.len(), 1);
    let table = states[0].doc.blocks()[1].table().expect("a table");
    assert_eq!(table.row_height_px(0), None);
    assert_eq!(table.row_height_px(1), Some(50));
    assert_eq!(table.row_height_px(2), None);
}

#[test]
fn a_press_and_release_without_a_move_changes_nothing() {
    let (editor, log) = editor_of(doc());
    let styled = StyledDom::create_from_dom(page(editor));
    let sizes = laid_out(&styled);
    let strip = node(index_of(&styled, &format!("{DEFAULT_HOST_ID}-1-colb-1-0")));
    let host = rv::nodes_with_handler(&styled, window(WindowEventFilter::MouseUp))[0];
    let at = (200.0, 15.0);
    rv::fire_in_sized(&styled, strip, EventFilter::Hover(HoverEventFilter::MouseDown), rv::mouse_at(at, true), at, &sizes)
        .expect("the strip takes the press");
    let (update, _) = rv::fire_in_sized(&styled, host, window(WindowEventFilter::MouseUp), rv::mouse_at(at, false), at, &sizes)
        .expect("the host takes the release");
    assert_eq!(update, Update::DoNothing);
    assert!(log.lock().expect("log").is_empty());
}

#[test]
fn the_moves_of_a_pointer_that_pressed_nothing_do_nothing() {
    let (editor, log) = editor_of(doc());
    let styled = StyledDom::create_from_dom(page(editor));
    let sizes = laid_out(&styled);
    let host = rv::nodes_with_handler(&styled, window(WindowEventFilter::MouseMove))[0];
    let (update, changes) =
        rv::fire_in_sized(&styled, host, window(WindowEventFilter::MouseMove), rv::mouse_at((90.0, 9.0), true), (90.0, 9.0), &sizes)
            .expect("the host follows the pointer");
    assert_eq!(update, Update::DoNothing);
    assert!(size_writes(&changes, CssPropertyType::Width).is_empty());
    assert!(log.lock().expect("log").is_empty());
}

#[test]
fn the_adds_put_a_row_or_a_column_after_the_last_in_one_undo_step() {
    let (editor, log) = editor_of(doc());
    let styled = StyledDom::create_from_dom(page(editor));
    let add_row = node(index_of(&styled, &format!("{DEFAULT_HOST_ID}-1-addrow")));
    let (update, _) = rv::fire(&styled, add_row, EventFilter::Hover(HoverEventFilter::Click)).expect("the + takes the click");
    assert_eq!(update, Update::RefreshDom);
    let add_column = node(index_of(&styled, &format!("{DEFAULT_HOST_ID}-1-addcol")));
    rv::fire(&styled, add_column, EventFilter::Hover(HoverEventFilter::Click)).expect("the + takes the click");
    let states = log.lock().expect("log");
    assert_eq!(states.len(), 2);
    let table = states[0].doc.blocks()[1].table().expect("a table");
    assert_eq!((table.rows.as_ref().len(), table.columns()), (4, 3));
    assert_eq!(states[0].history.undo_stack.as_ref().len(), 1);
}

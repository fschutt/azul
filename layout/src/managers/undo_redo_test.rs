//! The steps of the engine's undo: whose they are, how many are kept, and where they are in the next page.

use azul_core::{
    dom::{DomId, DomNodeId, NodeId},
    selection::{
        CursorAffinity, GraphemeClusterId, MultiCursorState, Selection, SelectionOwner, TextBlock, TextBlockKey, TextCursor,
    },
    styled_dom::NodeHierarchyItemId,
};

use super::*;
use crate::managers::{
    changeset::{DocOpRemoveChildren, DocOpSplitNode, DocumentOperation, EditResumePoint, NodePosition},
    NodeIdMap, NodeIdRemap,
};

fn node(index: usize) -> DomNodeId {
    DomNodeId { dom: DomId::ROOT_ID, node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(index))) }
}

/// A step of the keyboard `seat_id` in the host `host`, in the block of the element `element`.
fn step(seat_id: u64, host: usize, element: usize) -> UndoStep {
    let caret = TextCursor {
        cluster_id: GraphemeClusterId { source_run: 0, start_byte_in_run: 1 },
        affinity: CursorAffinity::Leading,
    };
    let block = TextBlock::from_resolved(DomId::ROOT_ID, TextBlockKey::Element(NodeId::new(element)));
    let carets = MultiCursorState::new(SelectionOwner::seat(seat_id), block, Selection::Cursor(caret), 7);
    UndoStep {
        host: node(host),
        seat_id,
        texts: vec![EditedText { element: NodeId::new(element), before: Vec::new(), after: Vec::new() }],
        carets_before: Some(carets.clone()),
        carets_after: Some(carets),
    }
}

fn elements(steps: &[UndoStep]) -> Vec<usize> {
    steps.iter().map(|step| step.texts[0].element.index()).collect()
}

#[test]
fn a_host_keeps_its_last_steps_and_takes_none_of_another_one() {
    let mut m = UndoRedoManager::new();
    m.record(step(0, 1, 100));
    for element in 0..MAX_UNDO_HISTORY + 2 {
        m.record(step(0, 2, element));
    }
    let mut kept = vec![100];
    kept.extend(2..MAX_UNDO_HISTORY + 2);
    assert_eq!(elements(&m.undo), kept);
    assert_eq!(m.take_undo(node(2), 0).map(|s| s.texts[0].element.index()), Some(MAX_UNDO_HISTORY + 1));
    assert_eq!(m.take_undo(node(1), 0).map(|s| s.texts[0].element.index()), Some(100));
    assert!(m.take_undo(node(1), 0).is_none());
    assert!(m.next_undo(NodeId::new(1)).is_none() && m.next_undo(NodeId::new(2)).is_some());
}

#[test]
fn a_step_is_taken_back_by_the_keyboard_that_made_it() {
    let mut m = UndoRedoManager::new();
    m.record(step(0, 1, 2));
    m.record(step(5, 1, 3));
    assert!(m.take_undo(node(1), 0).is_none(), "somebody else wrote there since");
    let theirs = m.take_undo(node(1), 5).expect("their own");
    m.redo.push(theirs);
    assert!(m.take_redo(node(1), 0).is_none());
    assert!(m.take_undo(node(1), 0).is_some(), "now it is the last one");
}

#[test]
fn a_new_step_ends_the_redo_of_its_host() {
    let mut m = UndoRedoManager::new();
    m.redo = vec![step(0, 1, 1), step(0, 2, 2)];
    m.record(step(0, 1, 3));
    assert_eq!(elements(&m.redo), [2]);
}

#[test]
fn steps_follow_their_elements_and_end_with_them() {
    let mut m = UndoRedoManager::new();
    m.undo = vec![step(0, 1, 2), step(0, 1, 3), step(0, 4, 5)];
    // The element 2 and the host 4 are gone, the others moved up.
    let ids = [(1, 0), (3, 1), (5, 2)].map(|(old, new)| (NodeId::new(old), NodeId::new(new)));
    m.remap_node_ids(DomId::ROOT_ID, &NodeIdMap::from_pairs(ids));
    assert_eq!(elements(&m.undo), [1]);
    assert_eq!(m.undo[0].host, node(0));
    let caret = m.undo[0].carets_before.as_ref().and_then(MultiCursorState::block);
    assert_eq!(caret.and_then(|block| block.element()), Some(NodeId::new(1)));
}

fn entry(tag: u32) -> StructuralUndoEntry {
    let node = DomNodeId {
        dom: DomId { inner: 0 },
        node: NodeHierarchyItemId::from_crate_internal(None),
    };
    StructuralUndoEntry {
        op: DocumentOperation::SplitNode(DocOpSplitNode {
            node,
            at: NodePosition::in_text_child(0, tag),
        }),
        inverse: DocumentOperation::RemoveChildren(DocOpRemoveChildren {
            parent: node,
            start: 0,
            end: 1,
        }),
        resume_after: EditResumePoint {
            anchor_key: u64::from(tag),
            node_path: vec![1].into(),
            position: NodePosition::before_child(0),
        },
    }
}

#[test]
fn fresh_edit_clears_redo_but_redo_repush_does_not() {
    let mut m = UndoRedoManager::new();
    m.push_structural(entry(1));
    let undone = m.pop_structural_undo().expect("undo");
    m.push_structural_redo(undone);
    assert_eq!(m.structural_redo.len(), 1);

    // Redo: pop redo, re-push onto undo WITHOUT clearing redo.
    let redone = m.pop_structural_redo().expect("redo");
    m.push_structural_undo_after_redo(redone);
    assert_eq!(m.structural_undo.len(), 1);

    // A FRESH edit invalidates redo (the text rule):
    if let Some(e) = m.pop_structural_undo() {
        m.push_structural_redo(e)
    }
    assert_eq!(m.structural_redo.len(), 1);
    m.push_structural(entry(2));
    assert!(m.structural_redo.is_empty(), "fresh edit clears redo");
}

#[test]
fn structural_history_is_capped() {
    let mut m = UndoRedoManager::new();
    for i in 0..(MAX_STRUCTURAL_HISTORY as u32 + 10) {
        m.push_structural(entry(i));
    }
    assert_eq!(m.structural_undo.len(), MAX_STRUCTURAL_HISTORY);
    // The OLDEST entries were dropped (FIFO at the front).
    let front = m.structural_undo.front().expect("front");
    assert_eq!(front.resume_after.anchor_key, 10);
}

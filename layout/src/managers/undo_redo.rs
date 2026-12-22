//! The engine's own undo: what each keyboard did in each editing host, step by step
//! ([`LayoutWindow::undo_text_edit`](crate::window::LayoutWindow::undo_text_edit)). A text whose app keeps the
//! document has the app's history instead.

use alloc::{collections::VecDeque, string::String, vec::Vec};

use azul_core::{
    dom::{DomId, DomNodeId, NodeId},
    selection::MultiCursorState,
};

use crate::text3::cache::InlineContent;

/// How many steps are kept for one editing host.
pub const MAX_UNDO_HISTORY: usize = 10;

/// The text of a block, styled as it was, before a step and after it.
#[derive(Debug, Clone)]
pub struct EditedText {
    /// The element whose text it is.
    pub element: NodeId,
    pub before: Vec<InlineContent>,
    pub after: Vec<InlineContent>,
}

/// One step: what one key, or one paste, did at every caret of a keyboard.
#[derive(Debug, Clone)]
pub struct UndoStep {
    /// The editing host the step belongs to.
    pub host: DomNodeId,
    /// The keyboard that made it; no other one takes it back.
    pub seat_id: u64,
    pub texts: Vec<EditedText>,
    /// The carets of that keyboard before the step, and after it.
    pub carets_before: Option<MultiCursorState>,
    pub carets_after: Option<MultiCursorState>,
}

impl UndoStep {
    /// The words of its blocks, a line for each: `which` of the two texts of every block.
    pub(crate) fn text(&self, which: impl Fn(&EditedText) -> &Vec<InlineContent>) -> String {
        let lines: Vec<String> = self.texts.iter().map(|text| crate::overlay::flatten_inline_content(which(text))).collect();
        lines.join("\n")
    }

    /// The same step in the next build of `dom`; `None` when the host or one of the blocks is gone.
    fn remapped(mut self, dom: DomId, map: &crate::managers::NodeIdMap) -> Option<Self> {
        if self.host.dom != dom {
            return Some(self);
        }
        self.host = map.resolve_dom_node_id(dom, self.host)?;
        for text in &mut self.texts {
            text.element = map.resolve(text.element)?;
        }
        for carets in [&mut self.carets_before, &mut self.carets_after] {
            let is_left = carets.as_mut().is_some_and(|carets| carets.remap_node_ids(dom, |old| map.resolve(old)));
            if !is_left {
                *carets = None;
            }
        }
        Some(self)
    }
}

/// A recorded STRUCTURAL edit (Enter split / merge / …) — the tree-shaped
/// undo entry.
///
/// Undoing never mutates: it re-RECORDS `inverse` as a fresh
/// `DocumentChangeset` through the same record→app-apply loop the original
/// edit took (`LayoutWindow::undo_structural_edit`).
#[derive(Debug, Clone)]
pub struct StructuralUndoEntry {
    /// The operation the app applied.
    pub op: super::changeset::DocumentOperation,
    /// The operation that undoes it (as returned by
    /// `document_edit::apply_document_operation` or supplied by the app).
    pub inverse: super::changeset::DocumentOperation,
    /// The resume point of the APPLIED edit (caret after redo).
    pub resume_after: super::changeset::EditResumePoint,
}

/// Maximum retained structural undo/redo entries (whole-document scope, so a
/// flat cap — not per-node like text).
pub const MAX_STRUCTURAL_HISTORY: usize = 64;

/// The steps that can be taken back, and those that were.
#[derive(Debug, Clone, Default)]
pub struct UndoRedoManager {
    /// Of every editing host, the newest last.
    pub undo: Vec<UndoStep>,
    /// Those that were taken back, the newest last.
    pub redo: Vec<UndoStep>,
    /// Structural undo stack (most recent at back). Document-scoped: block
    /// splits/merges cross node boundaries.
    pub structural_undo: VecDeque<StructuralUndoEntry>,
    /// Structural redo stack (most recent at back).
    pub structural_redo: VecDeque<StructuralUndoEntry>,
}

impl UndoRedoManager {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            structural_undo: VecDeque::new(),
            structural_redo: VecDeque::new(),
        }
    }

    /// A step was made: what was taken back in its host before cannot be done again.
    pub fn record(&mut self, step: UndoStep) {
        self.redo.retain(|other| other.host != step.host);
        let of_the_host: Vec<usize> = (0..self.undo.len()).filter(|i| self.undo[*i].host == step.host).collect();
        if of_the_host.len() >= MAX_UNDO_HISTORY {
            self.undo.remove(of_the_host[0]);
        }
        self.undo.push(step);
    }

    /// The last step in `host` that can be taken back, when the keyboard of seat `seat_id` made it.
    pub fn take_undo(&mut self, host: DomNodeId, seat_id: u64) -> Option<UndoStep> {
        Self::take(&mut self.undo, host, seat_id)
    }

    /// The last step in `host` that was taken back, when the keyboard of seat `seat_id` made it.
    pub fn take_redo(&mut self, host: DomNodeId, seat_id: u64) -> Option<UndoStep> {
        Self::take(&mut self.redo, host, seat_id)
    }

    fn take(steps: &mut Vec<UndoStep>, host: DomNodeId, seat_id: u64) -> Option<UndoStep> {
        let at = steps.iter().rposition(|step| step.host == host)?;
        (steps[at].seat_id == seat_id).then(|| steps.remove(at))
    }

    /// The step the next undo in `host` takes back.
    #[must_use]
    pub fn next_undo(&self, host: NodeId) -> Option<&UndoStep> {
        self.undo.iter().rfind(|step| step.host.node.into_crate_internal() == Some(host))
    }

    /// The step the next redo in `host` does again.
    #[must_use]
    pub fn next_redo(&self, host: NodeId) -> Option<&UndoStep> {
        self.redo.iter().rfind(|step| step.host.node.into_crate_internal() == Some(host))
    }

    /// Drops the steps of the hosts `is_in` names.
    pub fn forget(&mut self, is_in: impl Fn(DomNodeId) -> bool) {
        for steps in [&mut self.undo, &mut self.redo] {
            steps.retain(|step| !is_in(step.host));
        }
    }

    /// Push an APPLIED structural edit. Clears the redo stack (a fresh user
    /// edit invalidates redo, same rule as text).
    pub fn push_structural(&mut self, entry: StructuralUndoEntry) {
        self.structural_redo.clear();
        self.structural_undo.push_back(entry);
        if self.structural_undo.len() > MAX_STRUCTURAL_HISTORY {
            self.structural_undo.pop_front();
        }
    }

    /// Pop the newest structural edit for undoing; the caller re-records its
    /// `inverse` and must push the SWAPPED entry onto [`Self::structural_redo`]
    /// (see `redo_structural`).
    pub fn pop_structural_undo(&mut self) -> Option<StructuralUndoEntry> {
        self.structural_undo.pop_back()
    }

    /// Move an undone entry onto the redo stack (op/inverse roles swap at
    /// USE time, not storage time — the entry stays as recorded).
    pub fn push_structural_redo(&mut self, entry: StructuralUndoEntry) {
        self.structural_redo.push_back(entry);
        if self.structural_redo.len() > MAX_STRUCTURAL_HISTORY {
            self.structural_redo.pop_front();
        }
    }

    /// Pop the newest redoable structural edit; the caller re-records its
    /// `op` and pushes the entry back onto the undo stack WITHOUT clearing
    /// redo (`push_structural` would — a redo is not a fresh edit).
    pub fn pop_structural_redo(&mut self) -> Option<StructuralUndoEntry> {
        self.structural_redo.pop_back()
    }

    /// Re-push after a redo (bypasses the redo-clearing of `push_structural`).
    pub fn push_structural_undo_after_redo(&mut self, entry: StructuralUndoEntry) {
        self.structural_undo.push_back(entry);
        if self.structural_undo.len() > MAX_STRUCTURAL_HISTORY {
            self.structural_undo.pop_front();
        }
    }
}

impl crate::managers::NodeIdRemap for UndoRedoManager {
    fn remap_node_ids(&mut self, dom: DomId, map: &crate::managers::NodeIdMap) {
        for steps in [&mut self.undo, &mut self.redo] {
            *steps = core::mem::take(steps).into_iter().filter_map(|step| step.remapped(dom, map)).collect();
        }
    }
}

#[cfg(test)]
#[path = "undo_redo_test.rs"]
mod undo_redo_test;

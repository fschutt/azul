//! The rich-text editor's ONE undo / redo history.
//!
//! `AzWriter` kept two (its own stack of inverse edits AND the engine's,
//! handed the same inverse; Ctrl+Z and the Undo button undid different
//! histories - `scripts/DEDUP_EDITORS` A3.6). The shared editor keeps one:
//! a snapshot of the document before every step - typing (consecutive
//! typing in one block is one step), Enter, Backspace across blocks, a
//! paste, a format, a block kind, an indent, a link, a tick. Undo puts the
//! snapshot back and the editor resets the engine's editing state for the
//! host (`CallbackInfo::reset_editor_content`), which drops the engine's
//! own per-host histories, so nothing else is left to undo.

use super::doc::{RichTextDoc, RichTextDocVec};

/// Which kind of step the last recorded one was: consecutive steps of the
/// same group are one undo step.
#[repr(C, u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RichEditGroup {
    /// A step of its own (never merged with the next).
    #[default]
    None,
    /// Typing into block `index`.
    Typing(usize),
    /// Taking letters away from block `index`.
    Deleting(usize),
}

/// How many bytes of typing one undo takes back at least: the next word after them begins a step of its own.
pub(crate) const TYPING_STEP: usize = 40;

/// Snapshots of the document before each undoable step.
#[repr(C)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RichTextHistory {
    /// The documents before each step, oldest first.
    pub undo_stack: RichTextDocVec,
    /// The documents an undo replaced, the most recently undone last.
    pub redo_stack: RichTextDocVec,
    /// At most this many undo steps are kept (the oldest go first).
    pub limit: usize,
    /// The group of the newest step (typing into one block merges).
    pub group: RichEditGroup,
    /// How many bytes were typed since the newest step began.
    pub typed: usize,
}

impl Default for RichTextHistory {
    fn default() -> Self {
        Self::create()
    }
}

impl RichTextHistory {
    /// An empty history keeping up to 200 steps.
    ///
    /// # Returns
    ///
    /// A newly constructed `RichTextHistory` instance ready for configuration or use.
    #[must_use]
    pub const fn create() -> Self {
        Self {
            undo_stack: RichTextDocVec::from_vec(Vec::new()),
            redo_stack: RichTextDocVec::from_vec(Vec::new()),
            limit: 200,
            group: RichEditGroup::None,
            typed: 0,
        }
    }

    /// Records an undo snapshot `before` for an edit, coalescing consecutive edits with the same `group` and clearing the redo stack.
    pub fn record(&mut self, before: &RichTextDoc, group: RichEditGroup) {
        let merges = group != RichEditGroup::None && group == self.group;
        self.group = group;
        if merges {
            return;
        }
        self.typed = 0;
        let mut undo = core::mem::take(&mut self.undo_stack).into_library_owned_vec();
        undo.push(before.clone());
        let limit = self.limit.max(1);
        if undo.len() > limit {
            let excess = undo.len() - limit;
            undo = undo.split_off(excess);
        }
        self.undo_stack = RichTextDocVec::from_vec(undo);
        self.redo_stack = RichTextDocVec::from_vec(Vec::new());
    }

    /// Records typing into block `block`: `inserted` came and `removed` bytes went. A person undoes what was
    /// typed piece by piece, and what was deleted by itself: a paragraph written and then deleted is there
    /// again after one undo.
    pub(crate) fn record_typing(&mut self, before: &RichTextDoc, block: usize, inserted: &str, removed: usize) {
        if inserted.is_empty() && removed > 0 {
            self.record(before, RichEditGroup::Deleting(block));
            return;
        }
        if self.typed >= TYPING_STEP && inserted.starts_with(char::is_whitespace) {
            self.break_group();
        }
        self.record(before, RichEditGroup::Typing(block));
        self.typed += inserted.len();
    }

    /// Ends the current group: the next step is a step of its own (the
    /// caret moved, a command ran).
    pub const fn break_group(&mut self) {
        self.group = RichEditGroup::None;
    }

    /// Whether there is a step to undo.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.as_ref().is_empty()
    }

    /// Whether there is an undone step to redo.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.as_ref().is_empty()
    }

    /// Undoes the most recent edit, pushing `current` onto the redo stack and returning the restored document (or `None` when the undo stack is empty).
    pub fn undo(&mut self, current: &RichTextDoc) -> Option<RichTextDoc> {
        let mut undo = core::mem::take(&mut self.undo_stack).into_library_owned_vec();
        let previous = undo.pop();
        self.undo_stack = RichTextDocVec::from_vec(undo);
        let previous = previous?;
        let mut redo = core::mem::take(&mut self.redo_stack).into_library_owned_vec();
        redo.push(current.clone());
        self.redo_stack = RichTextDocVec::from_vec(redo);
        self.group = RichEditGroup::None;
        Some(previous)
    }

    /// Redoes the newest undone step: returns the document to show
    /// (`current` goes back onto the undo list), or `None`.
    pub fn redo(&mut self, current: &RichTextDoc) -> Option<RichTextDoc> {
        let mut redo = core::mem::take(&mut self.redo_stack).into_library_owned_vec();
        let next = redo.pop();
        self.redo_stack = RichTextDocVec::from_vec(redo);
        let next = next?;
        let mut undo = core::mem::take(&mut self.undo_stack).into_library_owned_vec();
        undo.push(current.clone());
        self.undo_stack = RichTextDocVec::from_vec(undo);
        self.group = RichEditGroup::None;
        Some(next)
    }

    /// Forgets every step (a new document was loaded).
    pub fn clear(&mut self) {
        self.undo_stack = RichTextDocVec::from_vec(Vec::new());
        self.redo_stack = RichTextDocVec::from_vec(Vec::new());
        self.group = RichEditGroup::None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::rich_text::doc::RichBlock;

    fn doc(text: &str) -> RichTextDoc {
        RichTextDoc::from_blocks(vec![RichBlock::paragraph(text)])
    }

    #[test]
    fn typing_in_one_block_is_one_step_and_undo_then_redo_walk_it() {
        let mut history = RichTextHistory::create();
        history.record(&doc(""), RichEditGroup::Typing(0));
        history.record(&doc("a"), RichEditGroup::Typing(0));
        history.record(&doc("ab"), RichEditGroup::Typing(0));
        assert_eq!(history.undo_stack.as_ref().len(), 1, "one step for the typing");
        let back = history.undo(&doc("abc")).expect("a step to undo");
        assert_eq!(back, doc(""));
        assert!(!history.can_undo());
        assert!(history.can_redo());
        let again = history.redo(&back).expect("a step to redo");
        assert_eq!(again, doc("abc"));
        assert!(history.can_undo());
        assert!(!history.can_redo());
    }

    /// A paragraph that is typed and then taken away again letter by letter is there after one undo.
    #[test]
    fn what_was_deleted_comes_back_by_itself() {
        let mut history = RichTextHistory::create();
        history.record_typing(&doc(""), 0, "ab", 0);
        history.record_typing(&doc("ab"), 0, "", 1);
        history.record_typing(&doc("a"), 0, "", 1);
        assert_eq!(history.undo(&doc("")), Some(doc("ab")));
        assert_eq!(history.undo(&doc("ab")), Some(doc("")));
        assert!(!history.can_undo());
    }

    /// A long stretch of typing is undone in pieces, and a piece ends where a word does.
    #[test]
    fn a_long_stretch_of_typing_is_several_steps() {
        let mut history = RichTextHistory::create();
        let text = "a word and another one, and so on without a pause until the line is full";
        for (at, letter) in text.char_indices() {
            history.record_typing(&doc(&text[..at]), 0, letter.encode_utf8(&mut [0; 4]), 0);
        }
        let first = history.undo(&doc(text)).expect("the last piece goes");
        let left = first.plain_text();
        let left = left.as_str().trim_end();
        assert!(left.len() >= TYPING_STEP && text[left.len()..].starts_with(' '), "{left:?}");
        assert_eq!(history.undo(&first), Some(doc("")));
        assert!(!history.can_undo(), "two pieces");
    }

    #[test]
    fn another_block_or_a_command_starts_a_new_step_and_forgets_the_redo() {
        let mut history = RichTextHistory::create();
        history.record(&doc(""), RichEditGroup::Typing(0));
        history.record(&doc("a"), RichEditGroup::Typing(1));
        history.record(&doc("ab"), RichEditGroup::None);
        history.record(&doc("abc"), RichEditGroup::None);
        assert_eq!(history.undo_stack.as_ref().len(), 4);
        let _ = history.undo(&doc("abcd"));
        assert!(history.can_redo());
        history.record(&doc("abc"), RichEditGroup::None);
        assert!(!history.can_redo(), "a new step forgets the undone ones");
        history.record(&doc("x"), RichEditGroup::Typing(0));
        history.break_group();
        history.record(&doc("xy"), RichEditGroup::Typing(0));
        assert_eq!(
            history.undo_stack.as_ref().len(),
            6,
            "a broken group starts a new step"
        );
    }

    #[test]
    fn the_history_keeps_at_most_its_limit() {
        let mut history = RichTextHistory::create();
        history.limit = 3;
        for i in 0..5 {
            history.record(&doc(&alloc::format!("{i}")), RichEditGroup::None);
        }
        assert_eq!(history.undo_stack.as_ref().len(), 3);
        assert_eq!(history.undo_stack.as_ref()[0], doc("2"), "the oldest went first");
        assert_eq!(history.undo(&doc("5")), Some(doc("4")));
        assert_eq!(RichTextHistory::create().undo(&doc("a")), None);
    }
}

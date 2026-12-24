//! The one way the text of a block changes. A key, an input method, a paste, assistive technology and an app
//! all come to [`LayoutWindow::edit`]: it edits at every caret of a keyboard, in however many blocks, moves
//! everybody's carets, and keeps what it did as one step of the undo.

use alloc::vec::Vec;

use azul_core::{
    dom::{DomId, DomNodeId, NodeId},
    selection::{CursorAffinity, GraphemeClusterId, RunTextDiff, Selection, TextBlock, TextCursor},
    styled_dom::NodeHierarchyItemId,
    task::Instant,
    window::PRIMARY_POINTER_SEAT,
};

use crate::{
    block_content::BlockContent,
    managers::undo_redo::{EditedText, UndoStep},
    text3::{
        cache::InlineContent,
        edit::{edit_text_at, run_text_diff, FormatSpan, TextEdit},
    },
    window::LayoutWindow,
};

impl LayoutWindow {
    /// Edits the text at every caret the keyboard of seat `seat_id` has in `blocks` (`None`: `target` is the
    /// block, and has no caret). `edits` is one for all carets, or one for each in the order of the document.
    /// `target` is the editing host, which the undo belongs to. The elements whose text changed.
    pub(crate) fn edit(
        &mut self,
        seat_id: u64,
        target: DomNodeId,
        blocks: &[Option<TextBlock>],
        edits: &[TextEdit],
    ) -> Vec<NodeId> {
        let Some(first) = edits.first() else {
            return Vec::new();
        };
        let is_delete = matches!(first, TextEdit::DeleteBackward | TextEdit::DeleteForward);
        let mut next = edits.iter().cycle();
        let dom = target.dom;
        let carets_before = self.text_edit_manager.carets_of(seat_id).cloned();
        let mut texts = Vec::new();
        if seat_id == PRIMARY_POINTER_SEAT && !is_delete {
            // The caret is solid while somebody types; before the text is painted, which shows it.
            self.text_edit_manager.blink.reset_blink_on_input(Instant::now());
        }
        for block in blocks {
            // A caret in an anonymous block: there is no element the edit could belong to.
            let carets = self.text_edit_manager.carets_of(seat_id).zip(*block);
            let mut at = carets.map_or_default(|(carets, block)| carets.selections_in(block));
            let Some(element) = self.edit_element(target, *block) else {
                // What was meant for its carets goes nowhere, and not to the next ones.
                at.iter().for_each(|_| drop(next.next()));
                continue;
            };
            // The carets count behind what the page puts in front of a text (the marker of a list item).
            let (mut content, generated) = self.element_content(dom, element).into_parts();
            if !is_delete {
                self.seed_empty_run(dom, element, &mut content, generated);
                if at.is_empty() {
                    at.push(Selection::Cursor(Self::first_place(seat_id, &content)));
                }
            }
            let at = BlockContent::selections_past_generated(at, generated);
            let typed = if edits.len() == 1 {
                self.typed_with_formats(seat_id, *block, &content, generated, &at, first)
            } else {
                None
            };
            let at: Vec<(Selection, TextEdit)> = at
                .into_iter()
                .map(|place| (place, typed.as_ref().or_else(|| next.next()).unwrap_or(first).clone()))
                .collect();
            // Backspace in front of the first letter would take the marker as the item before the caret.
            let edited = edit_text_at(&content, &at)
                .filter(|(after, _)| after.get(..generated) == content.get(..generated));
            let Some((mut after, carets)) = edited else {
                continue;
            };
            let changes = run_text_diff(&content, &after);
            let element_node = DomNodeId { dom, node: NodeHierarchyItemId::from_crate_internal(Some(element)) };
            if let Some(block) = block.or_else(|| self.text_block_of(element_node)) {
                self.follow_an_edit(seat_id, block, &carets, &changes);
            }
            let (before, after) = (content.split_off(generated), after.split_off(generated));
            self.land_text(dom, element, after.clone());
            texts.push(EditedText { element, before, after });
        }
        let elements: Vec<NodeId> = texts.iter().map(|text| text.element).collect();
        if texts.is_empty() {
            return elements;
        }
        if seat_id == PRIMARY_POINTER_SEAT && !is_delete {
            // The formats chosen at the caret are those of the text there now.
            self.text_edit_manager.typing_style = None;
        }
        // A password field keeps no history: it holds the mask, and a history of a secret is a leak.
        if !self.is_password_field(target) {
            let carets_after = self.text_edit_manager.carets_of(seat_id).cloned();
            let step = UndoStep { host: target, seat_id, texts, carets_before, carets_after };
            self.undo_redo_manager.record(step);
        }
        elements
    }

    /// Takes back the last step of the editing host `host`, which hears of it, and puts the carets where they were. `false` when
    /// there is none, or when it is not the keyboard of seat `seat_id` that made it.
    pub fn undo_text_edit(&mut self, seat_id: u64, host: DomNodeId) -> bool {
        let Some(step) = self.undo_redo_manager.take_undo(host, seat_id) else {
            return false;
        };
        self.show_step(&step, true);
        self.text_edit_manager.pending_edit_notifications.push(host);
        self.undo_redo_manager.redo.push(step);
        true
    }

    /// Does again what [`Self::undo_text_edit`] took back.
    pub fn redo_text_edit(&mut self, seat_id: u64, host: DomNodeId) -> bool {
        let Some(step) = self.undo_redo_manager.take_redo(host, seat_id) else {
            return false;
        };
        self.show_step(&step, false);
        self.text_edit_manager.pending_edit_notifications.push(host);
        self.undo_redo_manager.undo.push(step);
        true
    }

    /// The texts and the carets of `step`, as they were before it or after it.
    fn show_step(&mut self, step: &UndoStep, is_before: bool) {
        let carets = if is_before { &step.carets_before } else { &step.carets_after };
        // A keyboard that had no caret then keeps the one it has, which moves along as everybody else's.
        let stays = carets.as_ref().map(|_| step.seat_id);
        if let Some(carets) = carets {
            self.text_edit_manager.put_carets(step.seat_id, carets.clone());
        }
        for text in &step.texts {
            let (from, to) = if is_before { (&text.after, &text.before) } else { (&text.before, &text.after) };
            let node = NodeHierarchyItemId::from_crate_internal(Some(text.element));
            if let Some(block) = self.text_block_of(DomNodeId { dom: step.host.dom, node }) {
                let (shown, generated) = self.element_content(step.host.dom, text.element).into_parts();
                let numbered = |text: &[InlineContent]| [&shown[..generated], text].concat();
                let changes = run_text_diff(&numbered(from), &numbered(to));
                self.text_edit_manager.shift_across_diff(block, &changes, stays);
            }
            self.land_text(step.host.dom, text.element, to.clone());
        }
    }

    /// `text` is the text of `element` now. What an input method was composing in it is no longer shown: the
    /// text is shaped without it.
    fn land_text(&mut self, dom: DomId, element: NodeId, text: Vec<InlineContent>) {
        self.preedit_shaped_node = self.preedit_shaped_node.filter(|shaped| *shaped != (dom, element));
        self.seat_preedit_shaped.retain(|_, shaped| *shaped != (dom, element));
        self.update_text_cache_after_edit(dom, element, text);
    }

    /// Where a keyboard without a caret in a text writes: the first one in front of it, another one behind it.
    #[allow(clippy::cast_possible_truncation)] // a text has far fewer than 4 G runs and bytes
    fn first_place(seat_id: u64, content: &[InlineContent]) -> TextCursor {
        let last = content.iter().enumerate().rev().find_map(|(run, item)| match item {
            InlineContent::Text(text) if seat_id != PRIMARY_POINTER_SEAT => Some((run as u32, text.text.len() as u32)),
            _ => None,
        });
        let (source_run, start_byte_in_run) = last.unwrap_or((0, 0));
        TextCursor {
            cluster_id: GraphemeClusterId { source_run, start_byte_in_run },
            affinity: CursorAffinity::Leading,
        }
    }

    /// Text that is typed where a format was chosen before (Ctrl+B with nothing selected) has that format.
    fn typed_with_formats(
        &self,
        seat_id: u64,
        block: Option<TextBlock>,
        content: &[InlineContent],
        generated: usize,
        at: &[Selection],
        edit: &TextEdit,
    ) -> Option<TextEdit> {
        let TextEdit::Insert(text) = edit else {
            return None;
        };
        if seat_id != PRIMARY_POINTER_SEAT {
            return None;
        }
        let formats = self.typing_formats_at(block, content, generated, at)?;
        Some(TextEdit::InsertFormatted(text.clone(), vec![FormatSpan { start: 0, end: text.len(), formats }]))
    }

    /// The blocks an edit for `node` goes to: those in it with a caret of the keyboard of seat `seat_id`. The
    /// first keyboard edits at its caret also when `node` is another one.
    pub(crate) fn blocks_to_edit(&self, seat_id: u64, node: DomNodeId) -> Vec<Option<TextBlock>> {
        let Some(carets) = self.text_edit_manager.carets_of(seat_id) else {
            return Vec::new();
        };
        let mut blocks = carets.blocks();
        blocks.retain(|block| self.is_in_node(*block, node));
        if blocks.is_empty() && seat_id == PRIMARY_POINTER_SEAT {
            blocks.extend(carets.block());
        }
        blocks.into_iter().map(Some).collect()
    }

    /// The keyboard of seat `seat_id` changed the text of `block`: its carets there are where the edit left
    /// them, everybody else's move along.
    fn follow_an_edit(&mut self, seat_id: u64, block: TextBlock, after: &[Selection], changes: &RunTextDiff) {
        let is_first = seat_id == PRIMARY_POINTER_SEAT;
        match self.text_edit_manager.carets_of_mut(seat_id) {
            Some(carets) if is_first || carets.blocks().contains(&block) => carets.update_from_edit_result(block, after),
            _ if is_first => {}
            _ => {
                let key = self.contenteditable_session_key(block.dom(), block.container());
                if let Some(caret) = after.first() {
                    self.text_edit_manager.open_seat(seat_id, block, *caret, key);
                }
            }
        }
        self.text_edit_manager.shift_across_diff(block, changes, Some(seat_id));
    }
}

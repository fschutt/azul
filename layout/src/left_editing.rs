//! The editing the focus went away from.
//!
//! A press on a button takes the focus from the text, and the caret and the selection end with it. A
//! command of that button (a ribbon's Bold, its bullets) is meant for the text it was pressed for, though:
//! without a trace of it an editor took the last block it had heard of, and the button changed another
//! paragraph than the one the caret had stood in; what was selected was not even looked at.
//!
//! So the window keeps where the editing was left, as a browser keeps the selection of an editable element
//! that is not focused. A widget asks for it while no text is edited, and when the focus comes back it is
//! there again. What is selected is kept only while the focus is somewhere else in the window: after Escape
//! or a press beside the text nothing is shown as selected, and nothing is.
//!
//! It is kept for hosts of blocks (paragraphs, list items; the ones Enter splits). A plain field starts at
//! the end of its text when it gets the focus.

use alloc::{string::String, vec::Vec};

use azul_core::{
    dom::{DomId, DomNodeId, NodeData, NodeId},
    events::{
        ArrowDirection, EventFilter, EventType, FocusEventFilter, PreCallbackFilterResult, SelectionDirection,
        SelectionMode, SelectionOp, SelectionStep, SyntheticEvent, SystemChange,
    },
    selection::{
        CursorAffinity, DocumentPosition, DocumentSelectionSpan, Selection, SelectionOwner, SelectionRange, TextBlock,
        TextCursor,
    },
    styled_dom::{NodeHierarchyItemId, StyledDom},
    window::{KeyboardState, VirtualKeyCode},
};

use azul_css::AzString;

use crate::{
    block_content::{BlockContent, FlatByte},
    managers::{hover::seat_of_event, NodeIdMap},
    text_block::EditHost,
    window::LayoutWindow,
};

/// Where the editing stood when the focus went: places in the text, not in its layout, so that they hold
/// when the page is built again with other runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftEditing {
    caret: DocumentPosition,
    /// What is selected; of several carets every one, as a span of nothing.
    spans: Vec<DocumentSelectionSpan>,
    /// The spans are one selection over several blocks, and whether it was made from the last one up to the
    /// first; `None`: each is a selection of its own.
    across: Option<bool>,
    /// What the whole host read then. When it reads otherwise (another document is shown in the same place),
    /// the places mean nothing any more. The caret's block alone does not tell: two empty lines are equal.
    reads: u64,
}

/// A place in a page that is about to be built: a byte of the text of the block with this DOM id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockPlace {
    /// The DOM id of the block's element.
    pub block: AzString,
    /// The way from there down to the element with the text, by the index of each child: the row and the cell of
    /// a table. Empty for a block with a text of its own.
    pub path: Vec<u32>,
    /// The byte of its text, counted as [`LayoutWindow::document_caret`] counts them (a line break and a tab
    /// are a byte each, a list's marker is none).
    pub byte: u32,
}

/// What becomes of the carets that are placed in the next page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlacedCarets {
    /// The page scrolls to them: this person did something there.
    Shown,
    /// It does not: somebody else changed the text.
    Kept,
    /// The keyboard is elsewhere. They are where the editing goes on when it comes back.
    Left,
}

/// What becomes of the caret when the app applied a structural edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaretAfterEdit {
    /// It goes to where the edit ends: it was made there.
    GoesToTheEdit,
    /// An assistive technology made the edit, in a text nobody has the caret in.
    #[cfg_attr(not(feature = "a11y"), allow(dead_code))]
    StaysWhereItIs,
}

impl LeftEditing {
    /// The same places in the next build of `dom`; `None` when the caret's block is gone.
    pub(crate) fn remapped(mut self, dom: DomId, map: &NodeIdMap) -> Option<Self> {
        let move_to = |node: &mut DomNodeId| -> bool {
            if node.dom != dom {
                return true;
            }
            let next = node.node.into_crate_internal().and_then(|id| map.resolve(id));
            node.node = NodeHierarchyItemId::from_crate_internal(next);
            next.is_some()
        };
        if !move_to(&mut self.caret.node) {
            return None;
        }
        self.spans.retain_mut(|span| move_to(&mut span.node));
        Some(self)
    }
}

/// The caret at `byte` of `content`. At the seam of two runs it is the end of the one on the left, whose
/// style typing goes on in.
pub(crate) fn caret_at_byte(content: &BlockContent, byte: usize) -> Option<TextCursor> {
    let caret = content.caret_at(FlatByte(byte))?;
    if caret.cluster_id.start_byte_in_run != 0 || caret.affinity != CursorAffinity::Leading || byte == 0 {
        return Some(caret);
    }
    let left = content.caret_at(FlatByte(byte - 1)).filter(|left| {
        left.affinity == CursorAffinity::Leading && left.cluster_id.source_run + 1 == caret.cluster_id.source_run
    });
    Some(left.map_or(caret, |left| TextCursor { affinity: CursorAffinity::Trailing, ..left }))
}

/// From the byte `anchor` of `content` to the caret at `caret`. The runs may be others than when the bytes
/// were counted (a word made bold is a run of its own), so each end lies at the text that is selected.
pub(crate) fn range_of_bytes(content: &BlockContent, anchor: usize, caret: usize) -> Option<SelectionRange> {
    let end_of_text = |byte| caret_at_byte(content, byte);
    let start_of_text = |byte| content.caret_at(FlatByte(byte));
    let (start, end) = match anchor.cmp(&caret) {
        core::cmp::Ordering::Equal => (end_of_text(caret)?, end_of_text(caret)?),
        core::cmp::Ordering::Less => (start_of_text(anchor)?, end_of_text(caret)?),
        core::cmp::Ordering::Greater => (end_of_text(anchor)?, start_of_text(caret)?),
    };
    Some(SelectionRange { start, end })
}

/// What a key of the caret (an arrow, Home, End, Backspace, Delete) finds in the text it is pressed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaretKey {
    /// A place to go to, or a letter to take.
    Works,
    /// Nothing: Up and Down in a text of one line, every one of them in a field without a letter.
    IsIdle,
}

/// Whether `key` is one the caret of a text takes for itself.
fn is_caret_key(key: VirtualKeyCode) -> bool {
    ArrowDirection::from_key(key, false).is_some() || matches!(key, VirtualKeyCode::Back | VirtualKeyCode::Delete)
}

impl LayoutWindow {
    pub(crate) fn text_of_element(&self, node: DomNodeId) -> Option<String> {
        let id = node.node.into_crate_internal()?;
        Some(self.text_of(node.dom, id))
    }

    /// Whether `host` is one of blocks: its app applies the edits that split and join them. A field has text
    /// alone.
    pub(crate) fn is_host_of_blocks(&self, host: EditHost) -> bool {
        self.layout_results.get(&host.dom()).is_some_and(|lr| {
            lr.styled_dom.node_data.as_container().get(host.node()).is_some_and(|node| {
                let edits = EventFilter::Focus(FocusEventFilter::DocumentEdit);
                node.get_callbacks().as_ref().iter().any(|callback| callback.event == edits)
            })
        })
    }

    /// Whether `host` is a field whose text stays on one line: no page of blocks, and no text area.
    fn is_field_of_one_line(&self, host: EditHost) -> bool {
        !self.is_host_of_blocks(host) && !crate::form::is_multiline(host.dom_node(), &self.layout_results)
    }

    /// What `op`, a key of seat `seat_id`, finds in the text its caret stands in.
    fn caret_key_in_a_field(&self, seat_id: u64, op: &SelectionOp) -> CaretKey {
        let Some(caret) = self.text_edit_manager.caret_of(seat_id) else {
            return CaretKey::Works;
        };
        let content = self.block_content(caret.block);
        let is_idle = match op.step {
            // `white-space: pre` can hold more than one line all the same.
            SelectionStep::VisualLine => !content.flat_text().contains('\n'),
            SelectionStep::Character | SelectionStep::Word | SelectionStep::Line | SelectionStep::Document => {
                content.flat_len() == 0
            }
        };
        if is_idle { CaretKey::IsIdle } else { CaretKey::Works }
    }

    /// Whether the key held down on `keyboard` is one of the caret in the field of one line `focus` is in:
    /// whatever it finds there, it scrolls no box, moves no focus and joins no blocks.
    pub(crate) fn is_caret_key_of_a_field(&self, keyboard: &KeyboardState, focus: Option<DomNodeId>) -> bool {
        keyboard.current_virtual_keycode.into_option().is_some_and(is_caret_key)
            && focus
                .and_then(|focus| self.find_contenteditable_host(focus))
                .is_some_and(|host| self.is_field_of_one_line(host))
    }

    /// Backspace at the start of a line and Delete at its end take no letter: they join two lines, take an item
    /// out of its list, make a paragraph of a heading. The window takes both keys for itself before any
    /// callback runs; there they are given back, to the editor and to the default action, which heard of
    /// neither.
    ///
    /// So are the keys that find nothing in a field of one line ([`CaretKey::IsIdle`]). Its app has a use for
    /// them: Down goes to the suggestions under the field, Backspace takes the last chip in front of it.
    pub fn give_back_the_keys_at_the_edge_of_a_line(
        &self,
        filtered: &mut PreCallbackFilterResult,
        events: &[SyntheticEvent],
    ) {
        let PreCallbackFilterResult { system_changes, user_events } = filtered;
        system_changes.retain(|change| {
            let SystemChange::ApplySelectionOp { target, op, seat_id } = change else {
                return true;
            };
            // The first keyboard's one caret: with several every one takes its letter, and what an editor does
            // with these keys it does at the first keyboard's caret.
            let is_one = *seat_id == azul_core::window::PRIMARY_POINTER_SEAT
                && self.text_edit_manager.multi_cursor.as_ref().is_some_and(|mc| mc.selections.len() == 1);
            let Some(host) = is_one.then(|| self.find_contenteditable_host(*target)).flatten() else {
                return true;
            };
            let pressed = |event: &&SyntheticEvent| {
                event.event_type == EventType::KeyDown && seat_of_event(event) == *seat_id
            };
            if self.is_field_of_one_line(host) {
                match self.caret_key_in_a_field(*seat_id, op) {
                    CaretKey::Works => {}
                    CaretKey::IsIdle => user_events.extend(events.iter().filter(pressed).cloned()),
                }
                // The caret has its key as well: one that finds nothing still ends a selection.
                return true;
            }
            if !matches!(op.mode, SelectionMode::Delete) || !self.is_host_of_blocks(host) {
                return true;
            }
            let is_at_the_edge = self.build_editing_query_state_for_seat(*seat_id, Some(*target)).is_some_and(|caret| {
                match op.direction {
                    SelectionDirection::Backward => caret.cursor_at_block_start,
                    SelectionDirection::Forward => caret.cursor_at_block_end,
                }
            });
            if is_at_the_edge {
                user_events.extend(events.iter().filter(pressed).cloned());
            }
            !is_at_the_edge
        });
    }

    /// The text of the host of blocks `node` is in, as one number; `None` in a plain field and outside of
    /// every host.
    fn reading_of_the_host_of_blocks(&self, node: DomNodeId) -> Option<u64> {
        use core::hash::{Hash, Hasher};

        let host = self.find_contenteditable_host(node).filter(|host| self.is_host_of_blocks(*host))?;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for block in self.text_blocks_within(host.dom_node()) {
            block.element_dom_node().and_then(|element| self.text_of_element(element)).hash(&mut hasher);
        }
        Some(hasher.finish())
    }

    /// The caret of a text somebody edits. The one a press puts into a text that can only be selected (the
    /// words on a button) is none.
    fn editing_caret(&self) -> Option<DocumentPosition> {
        self.document_caret().filter(|caret| {
            let node = caret.node.node.into_crate_internal();
            node.is_some_and(|node| self.is_node_contenteditable_inherited_internal(caret.node.dom, node))
        })
    }

    /// The editing ends: where it was is kept ([`crate::left_editing`]). From one button to the next nothing
    /// changes.
    pub(crate) fn leave_editing(&mut self) {
        let Some(caret) = self.editing_caret() else {
            return;
        };
        self.left_editing = self
            .reading_of_the_host_of_blocks(caret.node)
            .map(|reads| LeftEditing {
                caret,
                spans: self.places_of_the_selection(),
                across: self
                    .text_edit_manager
                    .get_cross_block_selection()
                    .map(|selection| selection.focus.block < selection.anchor.block),
                reads,
            });
    }

    /// The element of a place, and the byte of its text. A block that a page cuts goes on in the element
    /// `BLOCK-cont`. `None` when the page has no such block, or it has no such text.
    pub(crate) fn place_on_the_page(&self, dom: DomId, place: &BlockPlace) -> Option<(DomNodeId, u32)> {
        let styled = &self.layout_results.get(&dom)?.styled_dom;
        let nodes = styled.node_data.as_ref();
        let hierarchy = styled.node_hierarchy.as_container();
        let named = |id: &str| {
            let block = NodeId::new(nodes.iter().position(|node| node.has_id(id))?);
            let text = place.path.iter().try_fold(block, |node, child| node.az_children(&hierarchy).nth(*child as usize))?;
            Some(DomNodeId { dom, node: NodeHierarchyItemId::from_crate_internal(Some(text)) })
        };
        let node = named(place.block.as_str())?;
        let len = u32::try_from(self.text_of_element(node)?.len()).ok()?;
        let rest = || named(&alloc::format!("{}-cont", place.block.as_str()));
        match place.byte.checked_sub(len).filter(|behind| *behind > 0) {
            Some(behind) => Some(rest().map_or((node, len), |rest| (rest, behind))),
            None => Some((node, place.byte)),
        }
    }

    /// The editing is left at `places`, as if the focus had gone away from there; what is edited now stays.
    pub(crate) fn leave_at_blocks(&mut self, dom: DomId, places: &[(BlockPlace, BlockPlace)]) {
        let now = self.text_edit_manager.clone();
        self.left_editing = None;
        if self.open_places(dom, places) {
            self.leave_editing();
        }
        self.text_edit_manager = now;
    }

    /// What a command acts on: every place the person is at, or was when the focus went away. A block that a
    /// selection over several only reaches, with none of its letters in it, is left out: nothing there shows
    /// as selected.
    pub(crate) fn places_for_a_command(&self) -> Vec<DocumentSelectionSpan> {
        let mut places = self.places_for_a_copy();
        let is_only_reached = |span: &DocumentSelectionSpan| {
            span.end_byte == 0 && self.text_of_element(span.node).is_some_and(|text| !text.is_empty())
        };
        if self.selects_across_blocks() && places.len() > 1 && places.last().is_some_and(is_only_reached) {
            places.pop();
        }
        places
    }

    /// The same with the block the selection only reaches: what stands in front of it is selected too.
    pub(crate) fn places_for_a_copy(&self) -> Vec<DocumentSelectionSpan> {
        let mut places = self.places_of_the_selection();
        places.extend(self.left_document_selection());
        places
    }

    /// Every place the person is at: the parts of a selection over several blocks, or each selection and each
    /// caret, a caret as a span of nothing.
    fn places_of_the_selection(&self) -> Vec<DocumentSelectionSpan> {
        if self.text_edit_manager.get_cross_block_selection().is_some() {
            return self.document_selection_spans();
        }
        let carets = self.text_edit_manager.multi_cursor.iter().flat_map(|mc| &mc.selections);
        carets
            .filter_map(|s| {
                let (node, id) = (s.block.element_dom_node()?, s.block.element()?);
                let (from, to) = match s.selection {
                    Selection::Cursor(caret) => (caret, caret),
                    Selection::Range(range) => (range.start, range.end),
                };
                let a = self.resolve_cursor_to_text_byte(node.dom, id, &from);
                let b = self.resolve_cursor_to_text_byte(node.dom, id, &to);
                Some(DocumentSelectionSpan { node, start_byte: a.min(b), end_byte: a.max(b) })
            })
            .collect()
    }

    /// Escape in a host of blocks: what is selected is dropped, the caret and the keyboard stay in the text,
    /// as in any program one writes in. A field with words in it keeps the keyboard too: what is typed or
    /// pasted next belongs there. `false` in an empty field and beside every text: there Escape lets go of
    /// the focus.
    pub fn escape_in_a_text(&mut self) -> bool {
        let focus = self.focus_manager.get_focused_node().copied();
        let Some(host) = focus.and_then(|focus| self.find_contenteditable_host(focus)) else {
            return false;
        };
        if !self.is_host_of_blocks(host) {
            return self.text_of_element(host.dom_node()).is_some_and(|text| !text.is_empty());
        }
        let Some(caret) = self.document_caret() else {
            return false;
        };
        let carets = self.text_edit_manager.multi_cursor.as_ref().map_or(0, |mc| mc.selections.len());
        if carets < 2 && self.document_selection_spans().is_empty() {
            return true;
        }
        // Of a selection over several blocks the end that moved, as an arrow key leaves it.
        let focus = self.text_edit_manager.get_cross_block_selection().map(|selection| selection.focus);
        match focus {
            Some(focus) => self.open_session(focus.block, SelectionRange { start: focus.cursor, end: focus.cursor }),
            None => {
                if let Some(mc) = self.text_edit_manager.multi_cursor.as_mut() {
                    if let Some(cursor) = mc.get_primary_cursor() {
                        mc.set_single_cursor(cursor);
                    }
                }
                self.text_edit_manager.mark_dirty();
            }
        }
        self.regenerate_display_list_for_dom(caret.node.dom);
        true
    }

    /// The focus went nowhere (a press beside the text): the place of the caret stays, what was
    /// selected does not. Nobody sees it any more, and a command must not change it.
    pub(crate) fn forget_left_selection(&mut self) {
        if let Some(left) = self.left_editing.as_mut() {
            left.spans.clear();
            left.across = None;
        }
    }

    /// What was left, while no text is edited and its host still reads as it did.
    fn left_editing_now(&self) -> Option<&LeftEditing> {
        let left = self.left_editing.as_ref()?;
        (self.editing_caret().is_none() && self.reading_of_the_host_of_blocks(left.caret.node) == Some(left.reads))
            .then_some(left)
    }

    /// The focus moved. What is selected where it is now stays (an editor that got it back); a selection
    /// anywhere else ends as a caret.
    pub fn collapse_the_selection_beside_the_focus(&mut self) {
        let Some(block) = self.text_edit_manager.get_editing_block() else {
            return;
        };
        let focus = self.focus_manager.get_focused_node().and_then(|focus| {
            focus.node.into_crate_internal().map(|node| (focus.dom, node))
        });
        let is_edited_there = focus.is_some_and(|(dom, node)| {
            dom == block.dom()
                && self.is_node_contenteditable_inherited_internal(dom, node)
                && self.node_is_self_or_descendant(dom, block.container(), node)
        });
        if is_edited_there {
            return;
        }
        if let Some(mc) = self.text_edit_manager.multi_cursor.as_mut() {
            if let Some(cursor) = mc.get_primary_cursor() {
                mc.set_single_cursor(cursor);
            }
        }
    }

    /// Whether what is selected, or was when the focus went away, is one selection over several blocks.
    pub(crate) fn selects_across_blocks(&self) -> bool {
        self.text_edit_manager.get_cross_block_selection().is_some()
            || self.left_editing_now().is_some_and(|left| left.across.is_some())
    }

    /// The caret as it was when the focus went away from the text, `None` while a text is edited.
    #[must_use]
    pub fn left_document_caret(&self) -> Option<DocumentPosition> {
        self.left_editing_now().map(|left| left.caret)
    }

    /// The selection as it was when the focus went away from the text, empty while a text is edited.
    #[must_use]
    pub fn left_document_selection(&self) -> Vec<DocumentSelectionSpan> {
        self.left_editing_now().map_or_else(Vec::new, |left| left.spans.clone())
    }

    /// What was selected when the focus went away from the text, for the clipboard: a button that copies is
    /// meant for it. `None` when `host` is not where the editing was left.
    #[must_use]
    pub(crate) fn left_selection_for_clipboard(
        &self,
        host: DomNodeId,
    ) -> Option<crate::managers::selection::ClipboardContent> {
        let left = self.left_editing_now()?;
        let caret = left.caret.node;
        let is_in_host = caret.dom == host.dom
            && self.node_is_self_or_descendant(
                host.dom,
                caret.node.into_crate_internal()?,
                host.node.into_crate_internal()?,
            );
        if !is_in_host {
            return None;
        }
        let ranges: Vec<_> = left
            .spans
            .iter()
            .filter(|span| span.end_byte > span.start_byte)
            .filter_map(|span| self.range_in_block(span.node, span.start_byte, span.end_byte))
            .collect();
        self.clipboard_of_ranges(&ranges)
    }

    /// The caret at `byte` of the text of the element `node`; its end when the text is shorter.
    pub(crate) fn caret_in_element(&self, node: DomNodeId, byte: u32) -> Option<TextCursor> {
        self.range_in_block(node, byte, byte).map(|(_, range)| range.end)
    }

    /// The text block of the element `node`, and the range from the byte `anchor` of its text to the caret at
    /// `caret`.
    pub(crate) fn range_in_block(&self, node: DomNodeId, anchor: u32, caret: u32) -> Option<(TextBlock, SelectionRange)> {
        let block = self.text_block_of(node)?;
        let content = self.element_content(node.dom, node.node.into_crate_internal()?);
        let range = range_of_bytes(&content, anchor as usize, caret as usize)?;
        Some((
            block,
            SelectionRange {
                start: self.caret_past_markers(block, range.start),
                end: self.caret_past_markers(block, range.end),
            },
        ))
    }

    /// Opens the editing between two places: a caret when they are one, else what lies between them is
    /// selected, in one block or over several. With `beside` the carets that are there stay. `false`, having
    /// changed nothing, when a place is in no block.
    pub(crate) fn open_between(&mut self, anchor: (DomNodeId, u32), caret: (DomNodeId, u32), beside: bool) -> bool {
        if anchor.0 == caret.0 {
            let Some((block, range)) = self.range_in_block(caret.0, anchor.1, caret.1) else {
                return false;
            };
            match self.text_edit_manager.multi_cursor.as_mut().filter(|_| beside) {
                Some(mc) => {
                    let is_caret = anchor.1 == caret.1;
                    let _ = mc.add(block, if is_caret { Selection::Cursor(range.end) } else { Selection::Range(range) });
                }
                None => self.open_session(block, range),
            }
            return true;
        }
        let places = self.range_in_block(anchor.0, anchor.1, anchor.1).zip(self.range_in_block(caret.0, caret.1, caret.1));
        let Some(((from, at), (to, until))) = places else {
            return false;
        };
        // The session stands at the anchor, as a drag leaves it.
        self.open_session(from, at);
        let _ = self.set_cross_block_selection(from, at.start, to, until.end);
        true
    }

    /// Opens the editing with a caret or a selection at each of `spans`; the one at `primary` is the primary.
    fn open_each(&mut self, spans: &[DocumentSelectionSpan], primary: DocumentPosition) -> bool {
        let is_primary = |span: &DocumentSelectionSpan| {
            span.node == primary.node && [span.start_byte, span.end_byte].contains(&primary.text_byte)
        };
        let (last, others): (Vec<&DocumentSelectionSpan>, Vec<&DocumentSelectionSpan>) =
            spans.iter().partition(|span| is_primary(span));
        let mut is_open = false;
        for span in others.into_iter().chain(last) {
            is_open |= self.open_between((span.node, span.start_byte), (span.node, span.end_byte), is_open);
        }
        is_open
    }

    /// Shows where the person `owner` is: at every one of `spans`, in place of where they were. An element that is
    /// not on the page is left out. `false` for the owner of this keyboard.
    pub fn show_person(&mut self, owner: SelectionOwner, spans: &[DocumentSelectionSpan]) -> bool {
        if owner.is_local() || owner.is_seat() {
            return false;
        }
        let places: Vec<(TextBlock, Selection)> = spans
            .iter()
            .filter_map(|span| {
                let (block, range) = self.range_in_block(span.node, span.start_byte, span.end_byte)?;
                let is_caret = span.start_byte == span.end_byte;
                Some((block, if is_caret { Selection::Cursor(range.end) } else { Selection::Range(range) }))
            })
            .collect();
        self.text_edit_manager.set_person(owner, &places);
        for dom in spans.iter().map(|span| span.node.dom).collect::<alloc::collections::BTreeSet<_>>() {
            self.repaint_carets(dom);
        }
        true
    }

    /// The editing host the keyboard of seat `seat_id` writes in.
    #[must_use]
    pub fn host_of_seat(&self, seat_id: u64) -> Option<DomNodeId> {
        let block = self.text_edit_manager.caret_of(seat_id)?.block;
        Some(self.find_contenteditable_host(block.container_dom_node())?.dom_node())
    }

    /// The keyboard of seat `seat_id` has one caret or range now, `selection` in `block`.
    pub fn put_seat(&mut self, seat_id: u64, block: TextBlock, selection: Selection) {
        let key = self.contenteditable_session_key(block.dom(), block.container());
        self.text_edit_manager.open_seat(seat_id, block, selection, key);
    }

    /// Puts the caret in front of the first text of the host of blocks `node` is in. `false`, having changed
    /// nothing, for a field and for a host that is not laid out.
    pub(crate) fn open_at_the_top(&mut self, node: DomNodeId) -> bool {
        let first = self
            .find_contenteditable_host(node)
            .filter(|host| self.is_host_of_blocks(*host))
            .and_then(|host| self.text_blocks_within(host.dom_node()).first().copied());
        let Some((first, caret)) = first.and_then(|first| Some((first, self.block_edge_caret(first, false)?))) else {
            return false;
        };
        let caret = self.caret_past_markers(first, caret);
        self.open_session(first, SelectionRange { start: caret, end: caret });
        true
    }

    /// The editor the focus was in has gone with a rebuild, and `page` has one with the same DOM id: it shows
    /// another document now. Who wrote in the one before goes on in this one, from its top.
    pub(crate) fn follow_the_editor(&mut self, gone: &NodeData, dom: DomId, page: &StyledDom) {
        let id_of = |node: &NodeData| {
            let ids = node.attributes().as_ref();
            ids.iter().find_map(|attribute| attribute.as_id().map(String::from))
        };
        let Some(id) = id_of(gone).filter(|_| gone.is_contenteditable()) else {
            return;
        };
        let nodes = page.node_data.as_ref();
        let Some(next) = nodes.iter().position(|node| node.is_contenteditable() && node.has_id(&id)) else {
            return;
        };
        self.focus_mounted_autofocus(DomNodeId {
            dom,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(next))),
        });
    }

    /// The focus is in `host` again: the caret, or what was selected, is there again. `false` when nothing
    /// was left in `host`.
    pub(crate) fn resume_left_editing(&mut self, dom: DomId, host: NodeId) -> bool {
        let Some(left) = self.left_editing_now().cloned() else {
            return false;
        };
        let node = left.caret.node;
        let is_in_host = node.dom == dom
            && node.node.into_crate_internal().is_some_and(|node| self.node_is_self_or_descendant(dom, node, host));
        if !is_in_host {
            return false;
        }
        let caret = left.caret.text_byte;
        match (left.across, left.spans.as_slice()) {
            (Some(is_upwards), [first, .., last]) => {
                let (start, end) = ((first.node, first.start_byte), (last.node, last.end_byte));
                if is_upwards {
                    self.open_between(end, start, false)
                } else {
                    self.open_between(start, end, false)
                }
            }
            (None, [_, _, ..]) => self.open_each(&left.spans, left.caret),
            (_, [span]) if span.node == node && span.start_byte == caret => {
                self.open_between((node, span.end_byte), (node, caret), false)
            }
            (_, [span]) if span.node == node => self.open_between((node, span.start_byte), (node, caret), false),
            _ => self.open_between((node, caret), (node, caret), false),
        }
    }
}

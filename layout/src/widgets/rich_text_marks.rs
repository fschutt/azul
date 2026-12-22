//! What a spell checker needs of the editor: a wave under a range of a block's text, the place under the pointer, and another word for the one there.
//!
//! The ranges are [`RichTextSpan`]s, bytes of a block's text, as [`RichTextEditorState::get_selection`] gives them. They are paint alone: the runs of
//! the block, whose places in the DOM are their places in the document, stay as they are ([`crate::text_marks`]). A block without text of its own
//! (a table, a picture) has none.

use alloc::vec::Vec;

use azul_core::{
    callbacks::Update,
    dom::{DomId, DomNodeId, NodeId},
    geom::LogicalPosition,
    selection::DocumentSelectionSpan,
    styled_dom::NodeHierarchyItemId,
};
use azul_css::AzString;

use super::{model_path, Editor, page_place, part_bounds, OptionRichTextSpan, PagePlace, RichTextEditorState, RichTextSpan, RichTextSpanVec};
use crate::{
    callbacks::CallbackInfo,
    widgets::rich_text::{doc::floor_char_boundary, history::RichEditGroup},
};

/// The hosts of `editor` in the window: the one, or its pages, each with the place it shows.
fn hosts(info: &CallbackInfo, editor: Editor<'_>) -> Vec<(DomNodeId, PagePlace)> {
    let whole = PagePlace { first: 0, start_byte: 0, cut: None };
    let node = |dom: DomId, node: NodeId| DomNodeId { dom, node: NodeHierarchyItemId::from_crate_internal(Some(node)) };
    for (dom, result) in &info.get_layout_window().layout_results {
        if let Some(host) = info.get_node_id_by_id_attribute(*dom, editor.id).map(|id| node(*dom, id)) {
            return if editor.is_shown_in(info, host) { alloc::vec![(host, whole)] } else { Vec::new() };
        }
        let pages: Vec<(DomNodeId, PagePlace)> = (0..result.styled_dom.node_data.len())
            .map(|i| node(*dom, NodeId::new(i)))
            .filter_map(|n| Some((n, page_place(editor.id, info.get_node_id(n)?.as_str())?)))
            .filter(|(host, _)| editor.is_shown_in(info, *host))
            .collect();
        if !pages.is_empty() {
            return pages;
        }
    }
    Vec::new()
}

/// The part of `span` a host with this `place` shows, as bytes of the element it shows the block in. `None` for a block it does not show.
fn seen(span: &RichTextSpan, place: &PagePlace) -> Option<(usize, usize)> {
    let from = if span.block == place.first { place.start_byte } else { 0 };
    let to = place.cut.filter(|(block, _)| *block == span.block).map_or(usize::MAX, |(_, byte)| byte);
    let (start, end) = (span.start.max(from), span.end.min(to));
    (span.block >= place.first && start < end).then(|| (start - from, end - from))
}

impl RichTextEditorState {
    /// Draws a red wave under each of `marks` and takes away the ones from before, without a rebuild: for misspelled words. Call it in `on_change`
    /// and after a rebuild, because the ranges are those of the text as it is now.
    ///
    /// # Arguments
    ///
    /// * `info` - Info parameter (`CallbackInfo`, `CallbackInfo` callback wrapper).
    /// * `marks` - The marked ranges, each in one block (`RichTextSpanVec`); empty for none.
    pub fn set_marks(&self, mut info: CallbackInfo, marks: RichTextSpanVec) {
        for (host, place) in hosts(&info, self.named()) {
            // the elements of the blocks this host shows, in their order
            let mut blocks = Vec::new();
            let mut child = info.get_first_child(host);
            while let Some(node) = child {
                blocks.push(node);
                child = info.get_next_sibling(node);
            }
            let spans: Vec<DocumentSelectionSpan> = marks
                .as_ref()
                .iter()
                .filter(|mark| self.doc.block(mark.block).is_some_and(|b| b.kind.has_text()))
                .filter_map(|mark| {
                    let (start, end) = seen(mark, &place)?;
                    Some(DocumentSelectionSpan {
                        node: *blocks.get(mark.block.checked_sub(place.first)?)?,
                        start_byte: u32::try_from(start).ok()?,
                        end_byte: u32::try_from(end).ok()?,
                    })
                })
                .collect();
            info.set_text_marks(host, spans.into());
        }
    }

    /// The place in the document under a point of the window, as an empty span; the caret and the selection stay where they are.
    ///
    /// # Arguments
    ///
    /// * `info` - Info parameter (`CallbackInfo`, `CallbackInfo` callback wrapper).
    /// * `position` - A point of the window in logical pixels (for example the cursor's).
    ///
    /// # Returns
    ///
    /// The block and the byte (`start` and `end` alike) as `OptionRichTextSpan::Some`, or `OptionRichTextSpan::None` beside the text and in a table.
    #[must_use]
    pub fn position_at(&self, info: CallbackInfo, position: LogicalPosition) -> OptionRichTextSpan {
        let find = || {
            let at = info.get_document_position_at(position).into_option()?;
            let block = *model_path(&info, self.named(), at.node)?.first()? as usize;
            if !self.doc.block(block)?.kind.has_text() {
                return None;
            }
            let byte = part_bounds(&info, self.named(), at.node, block).0 + at.text_byte as usize;
            Some(RichTextSpan { block, start: byte, end: byte })
        };
        find().into()
    }

    /// Writes `text` in place of `span`: it takes the format of the run it starts in, and one undo brings the old text back. Returns
    /// `Update::RefreshDom` when the document changed.
    ///
    /// # Arguments
    ///
    /// * `info` - Info parameter (`CallbackInfo`, `CallbackInfo` callback wrapper).
    /// * `span` - The range that goes, in one block (`RichTextSpan`).
    /// * `text` - What stands there afterwards (for example `"word"`).
    ///
    /// # Returns
    ///
    /// Resulting `Update` value from `RichTextEditorState::replace_span`.
    pub fn replace_span(&mut self, mut info: CallbackInfo, span: RichTextSpan, text: AzString) -> Update {
        let host = self.host_node(&info);
        let _ = self.sync_text(&mut info, false);
        if self.replace_in_doc(span, text.as_str()) {
            self.put_caret(&mut info, host, self.caret_block, self.caret_byte);
            Update::RefreshDom
        } else {
            Update::DoNothing
        }
    }

    /// [`Self::replace_span`] on the document alone. The caret goes behind the new text.
    pub(super) fn replace_in_doc(&mut self, span: RichTextSpan, text: &str) -> bool {
        let Some(old) = self.doc.block(span.block).filter(|b| b.kind.has_text()).map(super::RichBlock::flat) else {
            return false;
        };
        let start = floor_char_boundary(&old, span.start.min(old.len()));
        let end = floor_char_boundary(&old, span.end.min(old.len())).max(start);
        let new = [&old[..start], text, &old[end..]].concat();
        let before = self.doc.clone();
        if !self.doc.sync_block_text(span.block, &new, None) {
            return false;
        }
        self.history.record(&before, RichEditGroup::None);
        self.typing = super::OptionRichTypingStyle::None;
        self.caret_block = span.block;
        self.caret_byte = start + text.len();
        self.revision += 1;
        true
    }
}

#[cfg(test)]
#[path = "rich_text_marks_test.rs"]
mod rich_text_marks_test;

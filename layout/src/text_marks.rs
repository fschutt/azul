//! Marks under ranges of an editor's text: the red wave under a misspelled word.
//!
//! A mark is paint. It changes no run, no node and no caret: the app names ranges of the text it has ([`DocumentSelectionSpan`], as
//! `CallbackInfo::get_document_selection` gives them), the window keeps them as ranges of the laid-out text and the display list draws a wave
//! under each line of them (`paint_text_marks`). A new list of marks replaces the one before it, for one editing host at a time.
//!
//! The ranges are those of the text as it was when they were set. An app sets them again after every change of the text, in the same callback: it
//! has to look at the changed text anyway. Until then a range whose text went is not painted. A rebuild of the DOM keeps the marks of the blocks
//! that are still there.
//!
//! Print, PDF and read-only views get none: they are laid out without the selections of a window, and the marks travel with those.

use std::collections::BTreeMap;

use azul_core::{
    dom::{DomId, DomNodeId, NodeId},
    geom::LogicalPosition,
    selection::{DocumentPosition, DocumentSelectionSpan, SelectionRange, TextBlock, TextSelection},
};

use crate::{
    block_content::{BlockContent, FlatByte},
    managers::{text_edit::TextEditManager, NodeIdMap},
    window::LayoutWindow,
};

/// The most marks of one editing host; the rest is left out.
pub const MAX_TEXT_MARKS: usize = 10_000;

/// A mark as it is painted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextMark {
    pub block: TextBlock,
    pub range: SelectionRange,
    /// The range as the app named it.
    pub span: DocumentSelectionSpan,
}

/// The marks of a window, by editing host.
pub type TextMarks = BTreeMap<DomNodeId, Vec<TextMark>>;

impl TextEditManager {
    /// The marks go into the map the display list paints the selections from. A DOM without a selection gets a collapsed one to hang them on, as the
    /// carets of other seats do: nothing else is painted from it.
    pub(crate) fn fold_text_marks(&self, map: &mut BTreeMap<DomId, TextSelection>) {
        for mark in self.text_marks.values().flatten() {
            map.entry(mark.block.dom())
                .or_insert_with(|| TextSelection::new_collapsed(mark.block, mark.range.start))
                .marks
                .entry(mark.block)
                .or_default()
                .push(mark.range);
        }
    }

    /// The marks follow their blocks into the rebuilt DOM; those of a block or a host that is gone go.
    pub(crate) fn remap_text_marks(&mut self, dom: DomId, map: &NodeIdMap) {
        let old = core::mem::take(&mut self.text_marks);
        for (host, marks) in old {
            if host.dom != dom {
                self.text_marks.insert(host, marks);
                continue;
            }
            let Some(host) = map.resolve_dom_node_id(dom, host) else { continue };
            let marks: Vec<TextMark> = marks
                .into_iter()
                .filter_map(|mark| {
                    let node = map.resolve_dom_node_id(dom, mark.span.node)?;
                    let block = mark.block.remap(|n| map.resolve(n))?;
                    Some(TextMark { block, span: DocumentSelectionSpan { node, ..mark.span }, ..mark })
                })
                .collect();
            if !marks.is_empty() {
                self.text_marks.insert(host, marks);
            }
        }
    }
}

impl LayoutWindow {
    /// Replaces the marks of the editing host `host` and paints the DOM's list again when they are others than before. Returns whether they are.
    ///
    /// A span that names no laid-out text, an empty one and one of another DOM are left out.
    pub fn set_text_marks(&mut self, host: DomNodeId, spans: &[DocumentSelectionSpan]) -> bool {
        // many marks lie in one block: its text is read once
        let mut blocks: BTreeMap<DomNodeId, Option<(TextBlock, BlockContent)>> = BTreeMap::new();
        let mut marks = Vec::new();
        for span in spans.iter().take(MAX_TEXT_MARKS) {
            if span.end_byte <= span.start_byte || span.node.dom != host.dom {
                continue;
            }
            let found = blocks.entry(span.node).or_insert_with(|| {
                let node: NodeId = span.node.node.into_crate_internal()?;
                Some((self.text_block_of(span.node)?, self.element_content(span.node.dom, node)))
            });
            let Some((block, content)) = found else { continue };
            let caret = |byte: u32| content.caret_at(FlatByte(byte as usize));
            let (Some(start), Some(end)) = (caret(span.start_byte), caret(span.end_byte)) else { continue };
            if start == end {
                continue;
            }
            marks.push(TextMark { block: *block, range: SelectionRange { start, end }, span: *span });
        }
        let changed = if marks.is_empty() {
            self.text_edit_manager.text_marks.remove(&host).is_some()
        } else {
            let before = self.text_edit_manager.text_marks.insert(host, marks);
            before.as_ref() != self.text_edit_manager.text_marks.get(&host)
        };
        if changed {
            self.regenerate_display_list_for_dom(host.dom);
        }
        changed
    }

    /// The marks of `host`, as they were set.
    #[must_use]
    pub fn text_marks_of(&self, host: DomNodeId) -> Vec<DocumentSelectionSpan> {
        self.text_edit_manager.text_marks.get(&host).map(|marks| marks.iter().map(|m| m.span).collect()).unwrap_or_default()
    }

    /// The place in the text under a point of the window: the character a press there would put the caret at. It moves no caret and ends no
    /// selection. `None` beside every text that can be selected, and in a block without an element of its own.
    #[must_use]
    pub fn document_position_at(&self, position: LogicalPosition) -> Option<DocumentPosition> {
        let (_, block, range) = self.text_hit_at(position).0?;
        let node = block.element_dom_node()?;
        Some(DocumentPosition { node, text_byte: self.resolve_cursor_to_text_byte(node.dom, block.element()?, &range.start) })
    }
}

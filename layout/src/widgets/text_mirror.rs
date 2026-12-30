//! The engine-mirror helpers `TextInput` and `TextArea` share.
//!
//! The engine owns a field's buffer; a widget keeps a MIRROR of it for its
//! hooks (`on_text_input` sees the would-be text before the engine commits
//! it). These read the engine's answer and compute the mirror's next text the
//! way the engine applies an insertion. One copy: the two widgets each had
//! their own, and a fix to one (typing over a selection replaces it, a
//! trailing caret stands after its cluster) left the other wrong (E2E-A,
//! 2026-10-06).

use alloc::string::String;

use azul_core::{dom::DomNodeId, selection::TextCursor};

use crate::callbacks::CallbackInfo;

/// The engine's text for `node` - an EMPTY answer too: it is the field the
/// user just cleared. `None` for a node the engine cannot read.
pub(crate) fn engine_text(info: &CallbackInfo, node: DomNodeId) -> Option<String> {
    info.get_node_text_content(node)
}

/// The byte of `node`'s text ([`engine_text`]) that `cursor` stands at. A caret names a byte of its RUN, and every line of a field of
/// several lines is a run of its own: read as a byte of the whole text, a caret in the second line stood in the first, and the mirror
/// put what was typed there.
fn caret_byte(info: &CallbackInfo, node: DomNodeId, cursor: &TextCursor) -> Option<usize> {
    let id = node.node.into_crate_internal()?;
    let at = info.get_layout_window().resolve_cursor_to_text_byte(node.dom, id, cursor);
    usize::try_from(at).ok()
}

/// The caret in `node` of the keyboard whose text is heard, as a byte offset into the engine's buffer.
pub(crate) fn engine_caret(info: &CallbackInfo, node: DomNodeId) -> Option<usize> {
    let cursor = info.get_layout_window().heard_caret(node)?;
    caret_byte(info, node, &cursor)
}

/// The engine's live selection in `node` as the byte range `[from, to)` of
/// `text` (the value before the edit), each end through its affinity. `None`
/// without a selection, for a collapsed one, or off `text`'s character
/// boundaries.
pub(crate) fn engine_selected_bytes(
    info: &CallbackInfo,
    node: DomNodeId,
    text: &str,
) -> Option<(usize, usize)> {
    let ranges = info.get_layout_window().heard_selection(node);
    let range = *ranges.first()?;
    let a = caret_byte(info, node, &range.start)?.min(text.len());
    let b = caret_byte(info, node, &range.end)?.min(text.len());
    let (from, to) = (a.min(b), a.max(b));
    (from < to && text.is_char_boundary(from) && text.is_char_boundary(to)).then_some((from, to))
}

/// The text after the engine applies `inserted` to `text`, and the caret
/// after it (a byte offset): a live selection (`selected`) is replaced, else
/// the text goes in at the caret when it is readable and on a character
/// boundary, else at the end (where the caret sits for every append-only
/// path).
pub(crate) fn insertion(
    text: &str,
    inserted: &str,
    caret: Option<usize>,
    selected: Option<(usize, usize)>,
) -> (String, usize) {
    let (from, to) = if let Some(range) = selected.filter(|&(a, b)| {
        a < b && b <= text.len() && text.is_char_boundary(a) && text.is_char_boundary(b)
    }) { range } else {
        let at = caret
            .filter(|at| *at <= text.len() && text.is_char_boundary(*at))
            .unwrap_or(text.len());
        (at, at)
    };
    let mut next = String::with_capacity(text.len() + inserted.len());
    next.push_str(&text[..from]);
    next.push_str(inserted);
    next.push_str(&text[to..]);
    (next, from.saturating_add(inserted.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_insertion_replaces_a_selection_and_goes_in_at_the_caret_otherwise() {
        assert_eq!(insertion("krug", "e", Some(4), Some((0, 4))), ("e".into(), 1));
        assert_eq!(insertion("krug", "X", Some(2), None), ("krXug".into(), 3));
        assert_eq!(insertion("krug", "X", None, None), ("krugX".into(), 5));
        assert_eq!(insertion("ä", "X", Some(1), None), ("äX".into(), 3), "off a boundary: appended");
    }
}

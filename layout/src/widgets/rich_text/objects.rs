//! The objects of a document (a picture, a table, a rule, a page break) on the clipboard.
//!
//! What lies between two pieces of text has no text of its own, so a copy across it carried only the text and a cut
//! lost the object. A selection with an object in it goes to the clipboard as HTML in which each object's element
//! names its key ([`OBJECT_ATTRIBUTE`]): a number made from what the object is, never the source of a picture. A paste
//! looks the key up in the document it goes into and in that document's history (a cut one is there). So a page that
//! was copied elsewhere can bring no object, only name one that this document holds or held; an object nobody knows
//! is pasted as the text it has.

use alloc::{format, string::String, vec::Vec};

use azul_core::dom::{AttributeType, Dom};

use super::{
    doc::{slice_runs, RichBlock, RichBlockKind, RichTextDoc},
    history::RichTextHistory,
    html,
};
use crate::paste_html::{OBJECT_ATTRIBUTE, OBJECT_CLASS_PREFIX};

/// The key of a rule: every rule is the same one.
const RULE_KEY: u64 = 1;
/// The key of a page break.
const PAGE_BREAK_KEY: u64 = 2;

/// What an object is called on the clipboard; `None` for a block of text.
pub(crate) fn key_of(kind: &RichBlockKind) -> Option<u64> {
    match kind {
        RichBlockKind::Rule => Some(RULE_KEY),
        RichBlockKind::PageBreak => Some(PAGE_BREAK_KEY),
        // FNV-1a over all that the object is.
        RichBlockKind::Image(_) | RichBlockKind::Table(_) => {
            Some(format!("{kind:?}").bytes().fold(0xcbf2_9ce4_8422_2325, |hash: u64, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
            }))
        }
        RichBlockKind::Paragraph
        | RichBlockKind::Heading(_)
        | RichBlockKind::Bullet(_)
        | RichBlockKind::Numbered(_)
        | RichBlockKind::Check(_)
        | RichBlockKind::Code(_) => None,
    }
}

/// The attribute that names the object of an element on the clipboard, with a space in front; nothing for text.
pub(crate) fn key_attribute(kind: &RichBlockKind) -> String {
    key_of(kind).map_or_else(String::new, |key| format!(" {OBJECT_ATTRIBUTE}=\"{key:016x}\""))
}

/// The key a pasted element carries.
pub(crate) fn key_in(dom: &Dom) -> Option<u64> {
    dom.root.attributes().as_ref().iter().find_map(|attr| match attr {
        AttributeType::Class(class) => u64::from_str_radix(class.as_str().strip_prefix(OBJECT_CLASS_PREFIX)?, 16).ok(),
        _ => None,
    })
}

/// The objects that pasted elements name and that `doc` holds or, by its history, held.
pub(crate) fn known(parts: &[Dom], doc: &RichTextDoc, history: &RichTextHistory) -> Vec<(u64, RichBlockKind)> {
    fn keys(parts: &[Dom], out: &mut Vec<u64>) {
        for part in parts {
            out.extend(key_in(part));
            keys(part.children.as_ref(), out);
        }
    }
    let mut named = Vec::new();
    keys(parts, &mut named);
    named.sort_unstable();
    named.dedup();
    let held = || {
        core::iter::once(doc)
            .chain(history.undo_stack.as_ref().iter().rev())
            .chain(history.redo_stack.as_ref().iter().rev())
            .flat_map(RichTextDoc::blocks)
    };
    let find = |key: u64| match key {
        RULE_KEY => Some(RichBlockKind::Rule),
        PAGE_BREAK_KEY => Some(RichBlockKind::PageBreak),
        _ => held().find(|block| key_of(&block.kind) == Some(key)).map(|block| block.kind.clone()),
    };
    named.into_iter().filter_map(|key| find(key).map(|kind| (key, kind))).collect()
}

/// The HTML of what is selected from `first` to `last` (each a block and a byte of its text) when an object lies in
/// between; `None` when there is none, or when an end is no text: the engine's own copy says all there is.
pub(crate) fn selection_html(doc: &RichTextDoc, first: (usize, usize), last: (usize, usize)) -> Option<String> {
    let blocks = doc.blocks().get(first.0..=last.0)?;
    let [head, middle @ .., tail] = blocks else {
        return None;
    };
    if !head.kind.has_text() || !tail.kind.has_text() || !middle.iter().any(|block| key_of(&block.kind).is_some()) {
        return None;
    }
    let part = |block: &RichBlock, start: usize, end: usize| {
        let mut part = block.clone();
        part.set_runs(slice_runs(block.runs.as_ref(), start, end));
        part
    };
    let mut cut = Vec::with_capacity(blocks.len());
    cut.push(part(head, first.1, head.flat().len()));
    cut.extend(middle.iter().cloned());
    cut.push(part(tail, 0, last.1));
    Some(html::doc_to_clipboard_html(&RichTextDoc::from_blocks(cut)))
}

#[cfg(test)]
#[path = "objects_test.rs"]
mod tests;

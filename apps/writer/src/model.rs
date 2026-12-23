//! An open document: azul's shared rich-text model (`RichTextDoc`, the one
//! AzNotes and AzMail's compose window edit too) in the editor's state - its
//! ONE undo history - plus what AzWriter knows about the file and about the
//! document's row in the sidebar (its pages, its save, its collaboration switch).
//!
//! A document is a Markdown file in the data tree, `writer/<uuid>.md`
//! (`crate::storage`), read with `RichTextDoc::create_from_markdown` and
//! written with `to_markdown` (headings, lists, check items, quotes, code,
//! tables, rules, page breaks and the alignment of paragraphs and headings round-trip).

use azul::{
    str::String as AzString,
    vec::{RichBlockVec, RichRunVec},
    widgets::{RichBlock, RichBlockKind, RichRun, RichTextDoc, RichTextEditorState},
};

use crate::{ids, paginate::Pages};

/// The name a document has before it has a title of its own.
pub const UNTITLED: &str = "Document1";

/// The Word file a document was made from, and the document as it was when it was made. A document that is the same as it was made is saved
/// as that file, with everything the editor does not show (styles, headers, comments, text boxes, fields, themes, pictures). A document that
/// changed is that file with the changes made in it (`azoffice::docx_keep`). Both are kept beside the document (`crate::storage`,
/// `<id>/original.docx` and `<id>/imported.markdown`), so a document opened tomorrow still has them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocxOrigin {
    /// Shared, so a copy of the document model does not copy the file.
    pub bytes: std::sync::Arc<Vec<u8>>,
    /// `None` when only the file was found beside the document (a sync that is not done yet): the file is read again then.
    pub doc: Option<RichTextDoc>,
}

/// A document AzWriter has open.
#[derive(Debug, Clone, PartialEq)]
pub struct DocumentModel {
    /// The file's id in the data tree (`writer/<id>.md`); minted from
    /// `azul_storage::ids::random_seed`, so no two launches pick the same.
    pub id: String,
    /// The editor's state: the document and its one history.
    pub editor: RichTextEditorState,
    /// The Markdown the file holds on disk ("" before the first save).
    pub saved: String,
    /// Counts the changes of the document: the pagination of an older
    /// generation is stale. Every open document counts its own, from 1.
    pub generation: u64,
    /// Where the pages of the print layout start, for `pages.generation`.
    pub pages: Pages,
    /// The generation a pagination thread is working on for this document.
    pub paginating: Option<u64>,
    /// Collaboration is switched on for this document (the sidebar row's icon). UI only: the
    /// sync kit that would connect it is a TODO.
    pub collab: bool,
    /// The last write of this document failed; cleared by the next write that lands.
    pub save_failed: bool,
    /// The Word file the document was made from, `None` for a document that was made here.
    pub docx_origin: Option<DocxOrigin>,
    /// The document was made from a Word file that is not beside it (a sync that is not done, a file that cannot be read): an export says so.
    pub docx_missing: bool,
    /// Where and when the document became this device's own version of one that another device changed (`crate::storage::from_file_text`), and
    /// the title it had then ([`Self::own_mark`]).
    pub own: Option<(String, String)>,
    /// The number of the opening (`crate::opening`) whose whole file has not replaced this document yet: the document is the first page of
    /// a Word file that is still being read. Such a document is read-only, is not saved, and counts as clean.
    pub opening: Option<u64>,
    /// The file does not say yet from which text it was made (`crate::together`): it is written again, also when it has the same text. This is no
    /// change of the person.
    pub is_mark_old: bool,
}

impl DocumentModel {
    /// A new, empty document (one empty paragraph to type into).
    #[must_use]
    pub fn untitled(id: String) -> Self {
        Self::from_doc(id, RichTextDoc::create(), String::new())
    }

    /// A document read from its file's Markdown. It is clean: a file another editor wrote spells the same document another way
    /// (`*` for `-`, two blank lines), and that is no change of the person who opened it.
    #[must_use]
    pub fn from_markdown(id: String, markdown: &str) -> Self {
        let doc = RichTextDoc::create_from_markdown(markdown);
        let saved = doc.to_markdown().as_str().to_string();
        Self::from_doc(id, doc, saved)
    }

    /// A document showing `doc`; `saved` is what its file holds.
    #[must_use]
    pub fn from_doc(id: String, doc: RichTextDoc, saved: String) -> Self {
        let mut editor = RichTextEditorState::create(doc);
        editor.host_id = ids::DOC_HOST;
        Self {
            id,
            editor,
            saved,
            generation: 1,
            pages: Pages::default(),
            paginating: None,
            collab: false,
            save_failed: false,
            docx_origin: None,
            docx_missing: false,
            own: None,
            opening: None,
            is_mark_old: false,
        }
    }

    /// Whether the document is the first page of a file that is still opening: nothing may change it until the whole file replaces it
    /// (what is typed now would be lost at that moment, and what is saved now would be a part of the file).
    #[must_use]
    pub fn is_read_only(&self) -> bool {
        self.opening.is_some()
    }

    /// Whether the document was made from a Word file, beside it or missing.
    #[must_use]
    pub const fn is_from_word(&self) -> bool {
        self.docx_origin.is_some() || self.docx_missing
    }

    /// The document (the editor's).
    #[must_use]
    pub fn doc(&self) -> &RichTextDoc {
        &self.editor.doc
    }

    /// The Markdown the document is now.
    #[must_use]
    pub fn markdown(&self) -> String {
        self.editor.doc.to_markdown().as_str().to_string()
    }

    /// Whether the document differs from its file (a new document counts
    /// once it has text).
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        if self.is_read_only() {
            return false;
        }
        if self.saved.is_empty() {
            return !self.editor.doc.is_blank();
        }
        self.markdown() != self.saved
    }

    /// The document changed: its pages are stale.
    pub fn touch(&mut self) {
        self.generation += 1;
    }

    /// The editor's new state (after typing, a command, an undo): kept,
    /// and the pagination starts over when the document changed.
    pub fn adopt(&mut self, state: RichTextEditorState) {
        let changed = state.doc != self.editor.doc;
        self.editor = state;
        if changed {
            self.touch();
        }
    }

    /// The title: the first heading's text, else the first line of text,
    /// else [`UNTITLED`].
    #[must_use]
    pub fn title(&self) -> String {
        title_of(&self.editor.doc)
    }

    /// The document is this device's own version since now, or since its file was written (`mark`).
    pub fn mark_own(&mut self, mark: String) {
        self.own = Some((mark, self.title()));
    }

    /// Where and when the document became a version of its own, while it has the title it had then: another title tells the two apart.
    #[must_use]
    pub fn own_mark(&self) -> Option<&str> {
        self.own.as_ref().filter(|(_, title)| *title == self.title()).map(|(mark, _)| mark.as_str())
    }

    /// The title as the window and the lists show it: a device's own version says where and when it became one.
    #[must_use]
    pub fn shown_title(&self) -> String {
        crate::storage::shown_title(&self.title(), self.own_mark())
    }

    /// Words in the document.
    #[must_use]
    pub fn word_count(&self) -> usize {
        self.editor.doc.word_count()
    }

    /// The file's key in the data tree.
    #[must_use]
    pub fn key(&self) -> String {
        crate::storage::doc_key(&self.id)
    }
}

/// The title of `doc`: its first heading, else its first line of text, else
/// [`UNTITLED`] - cut to 60 characters.
#[must_use]
pub fn title_of(doc: &RichTextDoc) -> String {
    let blocks = doc.blocks.as_slice();
    let heading = blocks
        .iter()
        .find(|b| matches!(b.kind, RichBlockKind::Heading(_)))
        .map(|b| b.get_text().as_str().trim().to_string())
        .filter(|t| !t.is_empty());
    let first = || {
        blocks
            .iter()
            .map(|b| b.get_text().as_str().trim().to_string())
            .find(|t| !t.is_empty())
    };
    let title = heading.or_else(first).unwrap_or_else(|| UNTITLED.to_string());
    let line = title.lines().next().unwrap_or(UNTITLED).trim().to_string();
    if line.chars().count() > 60 {
        let cut: String = line.chars().take(59).collect();
        format!("{cut}\u{2026}")
    } else {
        line
    }
}

/// `doc` with the title `text`: the text of its first heading changes, and a document with no heading gets one of the first level at its
/// head. `None` when there is no change to make: the text is empty, or it is the title the document has.
#[must_use]
pub fn retitled(doc: &RichTextDoc, text: &str) -> Option<RichTextDoc> {
    let text = text.lines().next().unwrap_or("").trim();
    if text.is_empty() || text == title_of(doc) {
        return None;
    }
    let mut blocks = doc.blocks.as_slice().to_vec();
    match blocks.iter().position(|b| matches!(b.kind, RichBlockKind::Heading(_))) {
        Some(index) => blocks[index].runs = RichRunVec::from_vec(vec![RichRun::plain(text)]),
        None => blocks.insert(0, RichBlock::create_text(RichBlockKind::Heading(1), AzString::from(text))),
    }
    let next = RichTextDoc::create_from_blocks(RichBlockVec::from_vec(blocks));
    (next != *doc).then_some(next)
}

/// A new document id: a v4 UUID from a seed that differs in every process
/// (`azul::uuid::Uuid::v4` is a process-local sequence - the first id of
/// every launch would be the same, and the new file would overwrite the
/// old).
#[must_use]
pub fn new_document_id() -> String {
    azul::uuid::Uuid::from_seed(azul_storage::ids::random_seed())
        .as_str()
        .to_string()
}

#[cfg(test)]
#[path = "model_test.rs"]
mod model_test;

//! The pages that are open with others (azlin-together-ui does the work).

use azul::{
    callbacks::{CallbackInfo, RefAny},
    widgets::{RichTextDoc, RichTextEditorState},
};
use azlin_together_ui::{
    program::{Program, Show, WithOthers},
    TextMark,
};

use crate::{editor, jobs, model::{self, Note}, AppState};

/// A page that others write in is saved so long after the first change, while they go on: a pause may not come.
const SAVED_WITHIN: std::time::Duration = std::time::Duration::from_secs(4);

impl AppState {
    /// Whether the open page may only be read, because its host says so.
    #[must_use]
    pub fn may_only_read(&self) -> bool {
        self.open.as_deref().is_some_and(|id| self.shared.is_read_only(id))
    }
}

impl Program for AppState {
    const NAME: &'static str = "AzNotes";

    fn with_others(&self) -> &WithOthers {
        &self.shared
    }

    fn with_others_mut(&mut self) -> &mut WithOthers {
        &mut self.shared
    }

    fn shown(&self) -> Option<String> {
        self.open_note().filter(|note| !note.is_trashed()).map(|note| note.id.clone())
    }

    fn text(&self, id: &str) -> Option<RichTextDoc> {
        self.library.get(id).filter(|note| !note.is_trashed()).map(|note| note.doc.clone())
    }

    fn older_file(&self, id: &str) -> Option<RichTextDoc> {
        let note = self.library.get(id).filter(|note| note.dirty && !note.saved.is_empty())?;
        Some(crate::markdown::parse_note(&note.saved, note.file_modified).1)
    }

    fn text_mark(&self, id: &str) -> Option<TextMark> {
        self.library.get(id)?.meta.text_mark()
    }

    fn set_text_mark(&mut self, id: &str, mark: TextMark) {
        if let Some(note) = self.library.get_mut(id) {
            note.meta.set_text_mark(mark);
            // (A page without a file has nothing that says anything.)
            if !note.saved.is_empty() {
                note.dirty = true;
                self.last_edit = self.last_edit.or_else(|| Some(std::time::Instant::now() + SAVED_WITHIN));
            }
        }
    }

    fn on_editor<R>(&mut self, id: &str, f: impl FnOnce(&mut RichTextEditorState) -> R) -> Option<R> {
        let doc = self.text(id)?;
        if self.open.as_deref() == Some(id) {
            return Some(f(&mut self.editor));
        }
        // A page that is not in the window has no editor: one is made of its text for a moment.
        let mut state = editor::state_for(&doc);
        let before = state.revision;
        let out = f(&mut state);
        if let Some(note) = self.library.get_mut(id).filter(|_| state.revision != before) {
            note.doc = state.doc;
        }
        Some(out)
    }

    fn changed(&mut self, id: &str) {
        if self.open.as_deref() == Some(id) {
            let doc = self.editor.doc.clone();
            if let Some(note) = self.open_note_mut() {
                note.doc = doc;
            }
        }
        if let Some(note) = self.library.get_mut(id) {
            note.touch(azul_storage::time::now_unix());
            note.adopt_text();
        }
        self.last_edit = self.last_edit.or_else(|| Some(std::time::Instant::now() + SAVED_WITHIN));
    }

    fn show(&mut self, id: &str, info: &mut CallbackInfo, app: &RefAny) -> Show {
        if !self.loaded {
            // The page may be among those that are being read.
            return Show::Later;
        }
        if self.library.get(id).is_none() {
            self.library.upsert(Note::new(id, model::DEFAULT_NOTEBOOK, azul_storage::time::now_unix()));
        }
        jobs::open_note(info, app, self, id);
        Show::Here
    }

    fn say(&mut self, words: String) {
        self.notice = words;
    }

    fn sync(&mut self, info: &mut CallbackInfo) {
        // drop: whether something was typed is asked by whoever saves
        let _ = editor::sync(self, info);
    }
}

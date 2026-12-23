//! The pages that are open with others (azlin-together-ui does the work).

use azul::{
    callbacks::{CallbackInfo, RefAny},
    widgets::{RichTextDoc, RichTextEditorState},
};
use azlin_together_ui::program::{Program, WithOthers};

use crate::{editor, jobs, model::{self, Note}, AppState};

/// A page that is not in the window has no editor: one is made of its text for a moment, always with this number, so that nobody
/// takes it for a change of the person.
const NOT_SHOWN: u64 = 1 << 60;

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

    fn on_editor<R>(&mut self, id: &str, f: impl FnOnce(&mut RichTextEditorState) -> R) -> Option<R> {
        let doc = self.text(id)?;
        if self.open.as_deref() == Some(id) {
            return Some(f(&mut self.editor));
        }
        let mut state = editor::state_for(&doc);
        state.revision = NOT_SHOWN;
        let out = f(&mut state);
        if let Some(note) = self.library.get_mut(id).filter(|_| state.revision != NOT_SHOWN) {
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
        self.last_edit = Some(std::time::Instant::now());
    }

    fn show(&mut self, id: &str, info: &mut CallbackInfo, app: &RefAny) -> bool {
        if self.library.get(id).is_none() {
            self.library.upsert(Note::new(id, model::DEFAULT_NOTEBOOK, azul_storage::time::now_unix()));
        }
        jobs::open_note(info, app, self, id);
        true
    }

    fn say(&mut self, words: String) {
        self.notice = words;
    }

    fn sync(&mut self, info: &mut CallbackInfo) {
        let _ = editor::sync(self, info);
    }
}

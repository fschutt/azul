//! The documents of AzWriter that are open with others (azlin-together-ui does the work).

use azul::{
    callbacks::{CallbackInfo, RefAny},
    widgets::{RichTextDoc, RichTextEditorState},
};
use azlin_together_ui::{
    program::{Program, Show, WithOthers},
    TextMark,
};

use crate::{
    app::{AppState, Screen},
    commands, storage,
};

impl AppState {
    /// Whether the shown document may only be read, because its host says so.
    #[must_use]
    pub fn may_only_read(&self) -> bool {
        self.doc().is_some_and(|doc| self.shared.reads_only(&doc.id))
    }

    /// The open documents whose files do not say yet from which text they were made. (After a write that failed they wait like the others.)
    pub(crate) fn unmarked_files(&self) -> Vec<usize> {
        self.open.iter().enumerate().filter(|(_, doc)| doc.is_mark_old && !doc.save_failed).map(|(at, _)| at).collect()
    }
}

impl Program for AppState {
    const NAME: &'static str = "AzWriter";

    fn kit(&self) -> &RefAny {
        &self.kit
    }

    fn with_others(&self) -> &WithOthers {
        &self.shared
    }

    fn with_others_mut(&mut self) -> &mut WithOthers {
        &mut self.shared
    }

    fn shown(&self) -> Option<String> {
        // (The first page of a file that is still opening is none.)
        self.doc().filter(|d| self.screen == Screen::Editor && !d.is_read_only()).map(|d| d.id.clone())
    }

    fn text(&self, id: &str) -> Option<RichTextDoc> {
        self.doc_by_id(id).map(|d| d.doc().clone())
    }

    fn older_file(&self, id: &str) -> Option<RichTextDoc> {
        self.doc_by_id(id).filter(|d| d.is_dirty() && !d.saved.is_empty()).map(|d| RichTextDoc::create_from_markdown(d.saved.as_str()))
    }

    fn text_mark(&self, id: &str) -> Option<TextMark> {
        self.text_marks.get(id).copied()
    }

    fn set_text_mark(&mut self, id: &str, mark: TextMark) {
        self.text_marks.insert(id.to_string(), mark);
        // (A document without a file, and with none on its way, has nothing that says anything.)
        let is_on_its_way = self.is_saving_doc(id);
        if let Some(doc) = self.open.iter_mut().find(|d| d.id == id && (is_on_its_way || !d.saved.is_empty())) {
            doc.is_mark_old = true;
        }
    }

    fn on_editor<R>(&mut self, id: &str, f: impl FnOnce(&mut RichTextEditorState) -> R) -> Option<R> {
        self.open.iter_mut().find(|d| d.id == id).map(|d| f(&mut d.editor))
    }

    fn changed(&mut self, id: &str) {
        if let Some(doc) = self.open.iter_mut().find(|d| d.id == id) {
            doc.touch();
        }
    }

    fn show(&mut self, id: &str, info: &mut CallbackInfo, app: &RefAny) -> Show {
        match self.index_of(id) {
            Some(at) => {
                self.active = at;
                self.screen = Screen::Editor;
                Show::Here
            }
            // (What this device had of it is in its file, or on its way there. When there is none, `on_files_done` shows an empty one.)
            None if !self.can_open_more() => {
                commands::say_too_many(self);
                Show::No
            }
            None => match self.reopened(id) {
                Some(model) => {
                    commands::show_document(self, model);
                    Show::Here
                }
                None => {
                    commands::spawn(self, info, app, storage::open_jobs(id), storage::tag::OPEN);
                    Show::Coming
                }
            },
        }
    }

    fn say(&mut self, words: String) {
        self.notice = words;
    }

    fn sync(&mut self, info: &mut CallbackInfo) {
        commands::sync_doc(self, info);
    }

    fn mark(&mut self, id: &str, is_with_others: bool) {
        if let Some(doc) = self.open.iter_mut().find(|d| d.id == id) {
            doc.collab = is_with_others;
        }
    }
}

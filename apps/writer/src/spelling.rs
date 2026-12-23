//! Spelling in AzWriter (azlin-appkit's `spelling` does the work): the red wave under a misspelled word of the shown document, in the flow and on
//! the sheets, and the menu on it.
//!
//! One document is in the window at a time, so there is one editor to look at. What changes a document (typing, a command, an undo, the people it
//! is shared with, a file that is open to its end) raises its generation: [`follow`] compares that with what was looked at last.

use azul::{
    callbacks::{CallbackInfo, RefAny, Update},
    component::ComponentEventFilter,
    css::{EventFilter, HoverEventFilter},
    dom::Dom,
    vec::RichTextSpanVec,
};
use azul_appkit::spelling::{self, Change, Hooks};

use crate::{backstage, model::DocumentModel, paginate, AppState};

/// What azlin-appkit's spelling asks of AzWriter.
pub(crate) const HOOKS: Hooks = Hooks { look: look_at_words, replace: replace_word };

/// The one editor.
const SHOWN: u32 = 0;

/// The text the marks in the window belong to: the document and its generation. None is shown: `doc` is empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Looked {
    doc: String,
    generation: u64,
}

/// What became of the shown text since the last look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
enum Since {
    Same,
    /// Another document is shown.
    Another,
    Changed,
}

impl Looked {
    /// The document `doc` is shown in this `generation`.
    fn since(&mut self, doc: &str, generation: u64) -> Since {
        if self.doc != doc {
            *self = Looked { doc: doc.to_string(), generation };
            Since::Another
        } else if std::mem::replace(&mut self.generation, generation) == generation {
            Since::Same
        } else {
            Since::Changed
        }
    }
}

/// The shown document when its words are checked: it is open to its end, and this person may write in it.
fn checked(st: &AppState) -> Option<&DocumentModel> {
    st.doc().filter(|doc| !doc.is_read_only() && !st.shared.reads_only(&doc.id))
}

/// The marks follow the shown text: after every change of it, and with the ticks of the pagination for what comes without one.
pub(crate) fn follow(st: &mut AppState, info: &mut CallbackInfo) {
    let Some((id, generation)) = checked(st).map(|doc| (doc.id.clone(), doc.generation)) else {
        st.looked = Looked::default();
        return;
    };
    let since = st.looked.since(&id, generation);
    let Some(doc) = st.doc() else { return };
    match since {
        Since::Same => {}
        Since::Another => spelling::opened(&st.spelling, info, SHOWN, &doc.editor),
        Since::Changed => spelling::typed(&st.spelling, info, SHOWN, &doc.editor),
    }
}

/// The same text stands on other pages now.
pub(crate) fn laid_out(st: &AppState, info: &mut CallbackInfo) {
    spelling::shown(&st.spelling, info, SHOWN);
}

/// A page of the text, with the menu on its words.
pub(crate) fn with_menu(page: Dom, app: &RefAny) -> Dom {
    // a right click (the menu key and the accessibility action come the same way) and a finger that stays
    page.with_callback(EventFilter::Hover(HoverEventFilter::RightMouseDown), app.clone(), on_word_menu)
        .with_callback(EventFilter::Hover(HoverEventFilter::LongPress), app.clone(), on_word_menu)
        // the File pages stood in its place, perhaps with the first dictionary in them, or it is a page more
        .with_callback(EventFilter::Component(ComponentEventFilter::AfterMount), app.clone(), on_page_shown)
}

fn look_at_words(app: &mut RefAny, info: &mut CallbackInfo, _which: u32, typing: bool) -> bool {
    let Some(st) = app.downcast_ref::<AppState>() else { return false };
    if backstage::shown(&st) {
        return false;
    }
    if let Some(doc) = checked(&st) {
        spelling::look(&st.spelling, info, SHOWN, &doc.editor, typing);
        return true;
    }
    if let Some(doc) = st.doc() {
        doc.editor.set_marks(*info, RichTextSpanVec::from_vec(Vec::new()));
    }
    false
}

fn replace_word(app: &mut RefAny, info: &mut CallbackInfo, _which: u32, change: &Change) -> Update {
    let handle = app.clone();
    let Some(mut st) = app.downcast_mut::<AppState>() else { return Update::DoNothing };
    let st = &mut *st;
    if checked(st).is_none() {
        return Update::DoNothing;
    }
    let Some(doc) = st.doc_mut() else { return Update::DoNothing };
    let before = doc.editor.revision;
    let update = spelling::replace(&mut doc.editor, info, change);
    if doc.editor.revision != before {
        doc.touch();
        st.quiet_ticks = 0;
        follow(st, info);
        paginate::ensure_when_due(st, info, &handle);
    }
    update
}

extern "C" fn on_page_shown(mut data: RefAny, mut info: CallbackInfo) -> Update {
    if let Some(st) = data.downcast_ref::<AppState>() {
        spelling::shown(&st.spelling, &mut info, SHOWN);
    }
    Update::DoNothing
}

/// The menu on a misspelled word; a press anywhere else stays what it was.
extern "C" fn on_word_menu(mut data: RefAny, mut info: CallbackInfo) -> Update {
    if let Some(st) = data.downcast_ref::<AppState>() {
        if checked(&st).is_some_and(|doc| spelling::menu_on_word(&st.spelling, &mut info, SHOWN, &doc.editor)) {
            info.stop_propagation();
            info.prevent_default();
        }
    }
    Update::DoNothing
}

#[cfg(test)]
#[path = "spelling_test.rs"]
mod spelling_test;

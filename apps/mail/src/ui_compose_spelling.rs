//! Spelling in the compose window (azlin-appkit's `spelling`): the wave under a misspelled word of the body, the menu on it. Every message window is an
//! editor of its own, numbered as its compose is.
//!
//! The text of a mail stays in memory here: nothing of it is written, sent or printed. Only a word the person adds to the dictionary is stored.

use azul::{
    callbacks::{CallbackInfo, RefAny, Update},
    css::{EventFilter, HoverEventFilter},
    dom::Dom,
};
use azul_appkit::spelling::{self, Change, Hooks};

use super::{compose_ref, target_of, with_compose, Compose};
use crate::MailApp;

/// What the kit's spelling asks of AzMail.
pub(crate) const HOOKS: Hooks = Hooks { look, replace };

/// The number of a compose as an editor of the spelling.
fn number(id: u64) -> u32 {
    u32::try_from(id).unwrap_or(u32::MAX)
}

/// The window's message is written now: its text is looked at when it is laid out (a draft that was opened again).
pub(super) fn opened(app: &RefAny, info: &mut CallbackInfo, id: u64) {
    let mut app = app.clone();
    let _ = with_compose(&mut app, id, |s, at, _| spelling::opened(&s.spelling, info, number(id), &s.composes[at].body));
}

/// The body changed.
pub(super) fn typed(s: &MailApp, at: usize, info: &mut CallbackInfo) {
    let c = &s.composes[at];
    spelling::typed(&s.spelling, info, number(c.id), &c.body);
}

/// The message is sent, saved or let go of.
pub(super) fn closed(s: &MailApp, id: u64) {
    spelling::closed(&s.spelling, number(id));
}

/// `editor` with the menu on its marked words: a right click, or a finger that stays.
pub(super) fn with_menu(editor: Dom, c: &Compose, app: &RefAny) -> Dom {
    editor
        .with_callback(EventFilter::Hover(HoverEventFilter::RightMouseDown), compose_ref(app, c.id), on_word_menu)
        .with_callback(EventFilter::Hover(HoverEventFilter::LongPress), compose_ref(app, c.id), on_word_menu)
}

/// Marks the words of message `which`, when its window is the one of `info`: a mark can only be set from its own window, and every message window
/// calls its editor by the same name.
fn look(app: &mut RefAny, info: &mut CallbackInfo, which: u32, typing: bool) -> bool {
    let window_id = info.get_current_window_state().window_id.as_str().to_string();
    let Some(s) = app.downcast_ref::<MailApp>() else { return false };
    let Some(c) = s.composes.iter().find(|c| number(c.id) == which && c.window_id == window_id) else { return false };
    spelling::look(&s.spelling, info, which, &c.body, typing);
    true
}

fn replace(app: &mut RefAny, info: &mut CallbackInfo, which: u32, change: &Change) -> Update {
    let Some(mut s) = app.downcast_mut::<MailApp>() else { return Update::DoNothing };
    let Some(c) = s.composes.iter_mut().find(|c| number(c.id) == which) else { return Update::DoNothing };
    let before = c.body.revision;
    let update = spelling::replace(&mut c.body, info, change);
    c.edited |= c.body.revision != before;
    update
}

extern "C" fn on_word_menu(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, id)) = target_of(&mut data) else { return Update::DoNothing };
    let opened = with_compose(&mut app, id, |s, at, _| spelling::menu_on_word(&s.spelling, &mut info, number(id), &s.composes[at].body));
    if opened == Some(true) {
        info.stop_propagation();
        info.prevent_default();
    }
    Update::DoNothing
}

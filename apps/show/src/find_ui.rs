//! The Find / Replace pane (Mod+F, Mod+H, HOME > Editing): the standard
//! `FindReplaceDialog` in the pane that comes on demand (`ui_notes`), over [`crate::find`]. Find next
//! goes to the slide and selects the element (or says "in the notes");
//! Replace rewrites the place found and goes on; Replace all is one undo
//! step.

use azul::{
    callbacks::{CallbackInfo, RefAny, StandardDialogOnEventCallbackType, Update},
    dom::Dom,
    str::String as AzString,
    widgets::{FindReplaceDialog, StandardDialogEvent, StandardDialogEventKind},
};

use azul_appkit::l10n::{t_args, Arg};

use crate::{
    app::AppState,
    find::{self, FindState},
};

/// The pane for the open find.
#[must_use]
pub fn pane(app: &RefAny, f: &FindState) -> Dom {
    let mut dialog = FindReplaceDialog::create(AzString::from(f.text.as_str()))
        .with_options(f.how.match_case, f.how.whole_word)
        .with_status(AzString::from(f.status.as_str()))
        .with_on_event(app.clone(), on_find_event as StandardDialogOnEventCallbackType);
    if f.show_replace {
        dialog = dialog.with_replace(AzString::from(f.replace.as_str()));
    }
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-shrink: 0; padding: 8px 12px;")
        .with_child(dialog.dom())
}

/// Goes to the next (or previous) match: its slide, its element selected.
fn go(s: &mut AppState, backwards: bool) {
    let (Some(f), Some(ed)) = (s.find.as_mut(), s.open.get_mut(s.active).map(|d| &mut d.editor)) else {
        return;
    };
    go_in(f, ed, backwards);
}

/// The next match of what the band's search line holds: its slide, its element selected. The line keeps its own state, so the find pane is
/// not opened by it. `backwards` goes to the previous match. Returns the words that say what came of it when nothing was found.
pub fn go_from_line(s: &mut AppState, backwards: bool) -> Option<String> {
    let ed = s.open.get_mut(s.active).map(|d| &mut d.editor)?;
    go_in(&mut s.search, ed, backwards);
    s.search.last.is_none().then(|| s.search.status.clone())
}

/// [`go`] on the state `f` and the editor `ed`.
fn go_in(f: &mut FindState, ed: &mut crate::editor::Editor, backwards: bool) {
    match find::find_next(&ed.deck, f.last, &f.text, f.how, backwards) {
        Some(place) => {
            ed.go_to(place.slide);
            f.status = match place.element {
                Some(id) => {
                    if let Some(i) = ed.slide().elements.iter().position(|e| e.id == id) {
                        ed.select_element(i, false, false);
                    }
                    t_args("azshow-slide-n", &[("n", Arg::from((place.slide + 1).to_string()))])
                }
                None => t_args("azshow-slide-n-notes", &[("n", Arg::from((place.slide + 1).to_string()))]),
            };
            f.last = Some(place);
        }
        None => {
            f.status = t_args("azshow-not-found", &[("text", Arg::from(&f.text))]);
            f.last = None;
        }
    }
}

extern "C" fn on_find_event(mut data: RefAny, mut info: CallbackInfo, event: StandardDialogEvent) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let kind = event.kind;
    if kind == StandardDialogEventKind::FieldChanged {
        // Kept, no rebuild: the field shows its own text.
        if let Some(f) = s.find.as_mut() {
            let text = event.text.as_str().to_string();
            if event.index == 0 {
                f.text = text;
                f.last = None;
            } else {
                f.replace = text;
            }
        }
        return Update::DoNothing;
    }
    if s.find.as_ref().is_some_and(|f| f.text.is_empty()) && kind != StandardDialogEventKind::Cancel {
        return Update::DoNothing;
    }
    // the first slides of a file that is still opening are read-only: the pane finds, it does not replace (`crate::opening`)
    if s.is_frozen() && matches!(kind, StandardDialogEventKind::Replace | StandardDialogEventKind::ReplaceAll) {
        return Update::DoNothing;
    }
    match kind {
        StandardDialogEventKind::OptionToggled => {
            if let Some(f) = s.find.as_mut() {
                if event.index == 0 {
                    f.how.match_case = event.checked;
                } else {
                    f.how.whole_word = event.checked;
                }
            }
        }
        StandardDialogEventKind::FindNext => go(s, false),
        StandardDialogEventKind::FindPrevious => go(s, true),
        StandardDialogEventKind::Replace => {
            if let (Some(f), Some(ed)) = (s.find.as_ref(), s.open.get_mut(s.active).map(|d| &mut d.editor)) {
                if let Some(place) = f.last {
                    let mut copy = ed.deck.clone();
                    if find::replace_in(&mut copy, place, &f.text, &f.replace, f.how) {
                        ed.checkpoint();
                        ed.deck = copy;
                    }
                }
            }
            go(s, false);
        }
        StandardDialogEventKind::ReplaceAll => {
            if let (Some(f), Some(ed)) = (s.find.as_mut(), s.open.get_mut(s.active).map(|d| &mut d.editor)) {
                let mut copy = ed.deck.clone();
                let n = find::replace_all(&mut copy, &f.text, &f.replace, f.how);
                if n > 0 {
                    // One undo step for all of it.
                    ed.checkpoint();
                    ed.deck = copy;
                }
                f.status = t_args("azshow-replaced", &[("count", Arg::from(n))]);
                f.last = None;
            }
        }
        StandardDialogEventKind::Cancel => s.find = None,
        _ => return Update::DoNothing,
    }
    if matches!(kind, StandardDialogEventKind::FindNext | StandardDialogEventKind::FindPrevious | StandardDialogEventKind::Replace) {
        // the flow scrolls to it, and chooses no text of the slide behind it
        let needle = s.find.as_ref().map(|f| f.text.clone()).unwrap_or_default();
        crate::flow_ui::show_found(s, &mut info, &app, &needle);
    }
    crate::flow_ui::after_command(s, &mut info, &app);
    Update::RefreshDom
}

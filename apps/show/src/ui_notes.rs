//! The pane that comes on demand: azul's `Preview`, opt-in and closed by default. It holds the
//! shown slide's speaker notes while you edit them (and the Find pane while a Find is open). On a
//! desktop it stands at the right of the slide, on a phone it is the bottom pane (the widget docks
//! itself by the form factor).
//!
//! The Preview owns nothing: the APP keeps whether it shows (`AppState::notes_open`, a Find
//! open) and the size the person dragged it to (`notes_size`), hears every change of the size
//! through ONE callback and closes the pane through its own close button, the ribbon's and the
//! status bar's Notes toggle. The pane holds the item itself and nothing else.

use azul::{
    callbacks::{ButtonOnClickCallbackType, CallbackInfo, PreviewOnEventCallbackType, RefAny, Update},
    dom::Dom,
    str::String as AzString,
    widgets::{Button, ButtonType, Preview, PreviewEvent, PreviewEventKind},
};
use azul_appkit::l10n::label;

use crate::{
    app::{command, AppState, Command},
    commands::{on_command, run},
    find_ui, ids, pane, views,
};

/// The key of the pane's title: the Find while one is open. The card of the notes carries no title: its field says what it is for.
#[must_use]
pub(crate) const fn title_key(find_open: bool) -> Option<&'static str> {
    if find_open {
        Some("azshow-pane-find")
    } else {
        None
    }
}

/// What the pane holds: a Find on top, the notes field of the shown slide under it.
fn content(app: &RefAny, st: &AppState) -> Dom {
    // as tall as what it holds, or the room the pane has: the pane's own slot scrolls when it is more
    let mut column = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; flex-shrink: 0; min-width: 0px;");
    if let Some(find) = st.find.as_ref() {
        column.add_child(find_ui::pane(app, find));
    }
    if st.pane_holds_notes() {
        if let Some(ed) = st.editor() {
            column.add_child(
                Dom::create_div()
                    .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 120px; padding: 4px 8px;")
                    .with_child(views::notes_field(app, &ed.slide().notes)),
            );
        }
    }
    column
}

/// The pane's close button, at the end of its header: it closes the notes and a Find. The pane never
/// closes itself: the cross is the app's. It is the icon alone, with no border.
fn close_button(app: &RefAny) -> Dom {
    Button::with_type(AzString::from(""), ButtonType::Link)
        .with_icon(AzString::from("close"))
        .with_on_click(command(app, Command::ClosePane), on_command as ButtonOnClickCallbackType)
        .dom()
        .with_id(ids::PANE_CLOSE)
        .with_accessibility_name(label("azshow-close-pane"))
}

/// The pane that comes on demand, for the frame to put beside the main view (right on a desktop,
/// the bottom pane of a phone: the frame's form decides); `None` while the state says it is closed.
#[must_use]
pub(crate) fn pane(app: &RefAny, st: &AppState) -> Option<Preview> {
    if !st.pane_shown() || st.deck().is_none() {
        return None;
    }
    Some(
        Preview::create(Dom::create_div(), content(app, st))
            .with_title(title_key(st.find.is_some()).map_or_else(|| AzString::from(""), label))
            // the card of the notes has no word over it; a screen reader hears what it holds
            .with_accessibility_name(label("azshow-notes-prompt"))
            .with_header_end(close_button(app))
            .with_dom_id(ids::PANE)
            .with_size(st.notes_size)
            .with_open(true)
            .with_on_event(app.clone(), on_preview as PreviewOnEventCallbackType),
    )
}

/// The pane's size, as a drag or a key leaves it: kept while it moves (no new page: the widget
/// follows the pointer by itself) and when it settles on a detent or where it was let go. The foot row "Collapse" closes the pane
/// as the cross at the end of its header does.
extern "C" fn on_preview(mut data: RefAny, mut info: CallbackInfo, event: PreviewEvent) -> Update {
    if event.kind == PreviewEventKind::Collapsed {
        return run(&mut data, Command::ClosePane, &mut info);
    }
    let Some(mut st) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    st.notes_size = pane::kept_size(event.size);
    match event.kind {
        // the foot row is answered above, before the state is borrowed
        PreviewEventKind::Resized | PreviewEventKind::Collapsed => Update::DoNothing,
        PreviewEventKind::Settled => Update::RefreshDom,
    }
}

#[cfg(test)]
#[path = "ui_notes_test.rs"]
mod ui_notes_test;

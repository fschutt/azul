//! The location block at the head of the ribbon's File tab (azul's `LocationBar`): "Presentations"
//! as the parent line, the shown deck's title big and bold under it. The old File menu is gone:
//! its pages (Info, New, Open, Save, Export, Close) are the backstage, which the `...` beside the
//! title opens, and the crumb "Presentations" opens its Open page. The pen turns the title into a
//! text field: the deck takes the title typed (one undo step), and the sidebar's row follows.

use azul::{
    callbacks::{CallbackInfo, LocationOnEventCallbackType, RefAny, Update},
    dom::Dom,
    str::String as AzString,
    widgets::{LocationBar, LocationCrumb, LocationEvent, LocationEventKind},
};
use azul_appkit::l10n::t;

use crate::app::{AppState, BackstagePage, Command};

/// The tag of the "Presentations" crumb.
const PRESENTATIONS: usize = 1;

/// What the location says: the title big, "Presentations" as the parent. With nothing open it is the
/// app's own name.
#[must_use]
pub(crate) fn place(st: &AppState) -> String {
    st.editor().map_or_else(|| "AzShow".to_string(), |e| e.deck.title.clone())
}

/// The location block of the File tab. The pen is there while a deck is open (a title to rename).
#[must_use]
pub(crate) fn location(app: &RefAny, st: &AppState) -> Dom {
    let open = st.editor().is_some();
    LocationBar::create(place(st))
        .with_parent(LocationCrumb::create(t("azshow-location-presentations"), PRESENTATIONS))
        .with_editable(open)
        .with_editing(open && st.renaming, AzString::from(st.rename_text.as_str()))
        .with_more(true)
        .with_on_event(app.clone(), on_location as LocationOnEventCallbackType)
        .dom()
}

/// The block's reports: the crumb opens the list of decks, `...` File's other pages, the pen starts a
/// rename, every key of the field is kept, Enter gives the deck its new title, Escape gives it up.
extern "C" fn on_location(mut data: RefAny, mut info: CallbackInfo, event: LocationEvent) -> Update {
    let cmd = match event.kind {
        LocationEventKind::CrumbClicked if event.tag == PRESENTATIONS => Command::OpenBackstage(BackstagePage::Open),
        LocationEventKind::MoreClicked => Command::OpenBackstage(BackstagePage::Info),
        LocationEventKind::EditStarted => {
            let Some(mut st) = data.downcast_mut::<AppState>() else {
                return Update::DoNothing;
            };
            let title = place(&st);
            st.renaming = true;
            st.rename_text = title;
            return Update::RefreshDom;
        }
        // the field shows its own text: nothing to build again
        LocationEventKind::EditChanged => {
            let Some(mut st) = data.downcast_mut::<AppState>() else {
                return Update::DoNothing;
            };
            st.rename_text = event.text.as_str().to_string();
            return Update::DoNothing;
        }
        LocationEventKind::EditCommitted => Command::Rename(event.text.as_str().to_string()),
        LocationEventKind::EditCancelled => {
            let Some(mut st) = data.downcast_mut::<AppState>() else {
                return Update::DoNothing;
            };
            st.renaming = false;
            st.rename_text.clear();
            return Update::RefreshDom;
        }
        _ => return Update::DoNothing,
    };
    crate::commands::run(&mut data, cmd, &mut info)
}

#[cfg(test)]
#[path = "ui_location_test.rs"]
mod ui_location_test;

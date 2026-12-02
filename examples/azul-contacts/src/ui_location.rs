//! The location block at the head of the ribbon's File tab (azul's `LocationBar`): "Contacts" as the
//! crumb, the name of what the main view shows - the list (All contacts, Favourites, a group), or the
//! screen that replaced it - big and bold under it. The old File menu is gone: its items are behind
//! the `...` beside the name (`ui_more`). There is no pen: a group has no name of its own to edit
//! (it is a category of each member's file), and renaming it would rewrite every one of them.

use azul::{
    callbacks::LocationOnEventCallbackType,
    prelude::*,
    widgets::{LocationBar, LocationCrumb, LocationEvent, LocationEventKind},
};
use azul_appkit::l10n::t;

use crate::{
    actions::{self, Action},
    nav::{self, PlaceWords, Screen},
    ui::{ContactsApp, Reading},
    ui_more,
};

/// What the main view is, for the place.
#[must_use]
pub(crate) fn screen_of(reading: &Reading) -> Screen {
    match reading {
        Reading::Card => Screen::Card,
        Reading::Edit(form) => Screen::Edit { new: form.original.is_none() },
        Reading::Import(_) => Screen::Import,
        Reading::Merge(_) => Screen::Merge,
    }
}

/// The words of the place, in the window's language.
fn words() -> PlaceWords {
    PlaceWords {
        contacts: t("azcontacts-contacts"),
        all: t("azcontacts-all-contacts"),
        favourites: t("azcontacts-favourites"),
        recent: t("azcontacts-recently-added"),
        duplicates: t("azcontacts-possible-duplicates"),
        new_contact: t("azcontacts-new-contact"),
        edit_contact: t("azcontacts-edit-contact"),
        import: t("azcontacts-import-contacts"),
    }
}

/// The location block of the File tab.
pub(crate) fn location(s: &ContactsApp, app: &RefAny) -> Dom {
    let place = nav::place_of(&s.shown, screen_of(&s.reading), &words());
    LocationBar::create(place.name.as_str())
        .with_parent(LocationCrumb::create(place.parent.as_str(), 0))
        .with_editable(false)
        .with_more(true)
        .with_form(s.form)
        .with_on_event(app.clone(), on_location as LocationOnEventCallbackType)
        .dom()
}

/// The block's reports: the crumb shows all contacts, `...` opens File's old items.
extern "C" fn on_location(mut data: RefAny, mut info: CallbackInfo, event: LocationEvent) -> Update {
    match event.kind {
        LocationEventKind::CrumbClicked => actions::run(&mut data, &mut info, Action::ShowAll),
        LocationEventKind::MoreClicked => ui_more::open(&mut data, &mut info),
        // no pen: nothing is edited here
        _ => Update::DoNothing,
    }
}

#[cfg(test)]
#[path = "ui_location_test.rs"]
mod ui_location_test;

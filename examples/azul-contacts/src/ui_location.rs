//! The location block at the head of the ribbon's File tab (azul's `LocationBar`): "Contacts" as the
//! crumb, the name of what the main view shows - the list (All contacts, Favorites, a group), or the
//! screen that replaced it - big and bold under it. The old File menu is gone: its items are behind
//! the `...` beside the name (`ui_more`). There is no pen: a group has no name of its own to edit
//! (it is a category of each member's file), and renaming it would rewrite every one of them.
//!
//! The Home tab shows the band (azul-appkit's `HomeBand`), the same three rows as in the other document apps:
//!
//! - where the person is: the shown list and how many contacts it holds, or "Contacts" over a screen that replaced the list;
//! - the name of the selected contact, or the name of the screen or the list, big;
//! - the bar, which searches the contacts and takes `/commands` (`ui_bar.rs`).
//!
//! At the side of the two rows stand four buttons of one size in a grid of two by two: new contact, edit, favorite and delete. On a
//! desktop the groups of the Home tab follow the band. On a phone the band is the whole tab.

use azul::{
    callbacks::{ButtonOnClickCallbackType, LocationOnEventCallbackType},
    prelude::*,
    widgets::{LocationBar, LocationCrumb, LocationEvent, LocationEventKind},
};
use azul_appkit::{
    command_bar::command_bar,
    edit_line::band_button,
    home_band::{HomeBand, Row, LEAD_PX},
    l10n::t,
};

use crate::{
    actions::{self, Action},
    ids,
    nav::{self, Need, PlaceWords, Screen},
    ui::{self, ContactsApp, Facts, Reading},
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
        favorites: t("azcontacts-favorites"),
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

/// The two upper rows of the band: where the person is, and the thing the band is about. Over the list with a contact selected they
/// are the shown list with its count and the contact's name. Else they are the place's parent and name ("Contacts", "All contacts" or
/// the name of the screen).
#[must_use]
pub(crate) fn rows_of(place: &nav::Place, selected: Option<&str>, listed: usize) -> (String, String) {
    match selected {
        Some(name) => (format!("{} \u{b7} {listed}", place.name), name.to_string()),
        None => (place.parent.clone(), place.name.clone()),
    }
}

/// One button of the band: it runs `action`. A `reason` makes it idle and says why.
fn band_action(app: &RefAny, icon: &str, name: &str, action: Action, toggled: bool, reason: Option<&str>, phone: bool) -> Dom {
    band_button(icon, name, actions::action_ref(app, action), actions::on_action as ButtonOnClickCallbackType, toggled, reason, phone)
}

/// The band of the Home tab. On a phone it is the whole tab, on a desktop the groups follow it.
#[must_use]
pub(crate) fn band(s: &ContactsApp, app: &RefAny, facts: &Facts, phone: bool, window_width: f32) -> Dom {
    let place = nav::place_of(&s.shown, screen_of(&s.reading), &words());
    let contact = s.selected_index().map(|i| &s.book[i]);
    let name = contact.filter(|_| matches!(s.reading, Reading::Card)).map(ui::shown_name);
    let (context, thing) = rows_of(&place, name.as_deref(), facts.list.view.len() + facts.list.more);
    let (has_phone, has_email) = s.reachable();
    let idle = nav::why_not(Need::Contact, contact.is_some(), has_phone, has_email);
    let favorite = contact.is_some_and(|c| c.favorite);
    let band = HomeBand::create(ids::BAND.as_str(), Row::Text(context), Row::Text(thing), command_bar::<ContactsApp>(app, s, window_width))
        .with_buttons(vec![
            band_action(app, "person_add", "azcontacts-new-contact", Action::New, false, None, phone),
            band_action(app, "edit", "azcontacts-edit", Action::Edit, false, idle, phone),
            band_action(app, "star", "azcontacts-favorite", Action::ToggleFavorite, favorite, idle, phone),
            band_action(app, "delete", "azcontacts-delete", Action::Delete, false, idle, phone),
        ])
        .with_phone(phone);
    if phone {
        band.dom()
    } else {
        band.with_width(LEAD_PX).dom()
    }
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

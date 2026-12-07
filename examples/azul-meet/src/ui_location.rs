//! The location block at the head of the ribbon's File tab (azul's `LocationBar`): "Rooms" as the
//! trail, the room's name - "Chat room xq4-8kd-2nm", "Meeting 4k7-29q" - big and bold under it. The
//! old File items (the settings, the direct call, the connection to the meeting server) are behind
//! the `...` beside the name: a desktop's menu, a phone's action sheet. There is no pen: a room has
//! the name its code gives it, nobody renames it.

use super::*;

use azul::{
    callbacks::LocationOnEventCallbackType,
    menu::{Menu, MenuItem, MenuPopupPosition, StringMenuItem},
    widgets::{LocationBar, LocationCrumb, LocationEvent, LocationEventKind},
};
use azul_appkit::l10n::label;

use crate::{
    ui::{CallView, SheetView, UiScreen},
    ui_frame,
};

/// What the location says: the trail, and the name under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    /// The parents, outermost first, each with its tag.
    pub crumbs: Vec<(String, usize)>,
    pub name: String,
}

/// The tag of the "Rooms" crumb.
pub(crate) const TAG_ROOMS: usize = 0;

/// The words a place is said in (the window's language).
pub(crate) struct Words {
    pub rooms: String,
    pub direct: String,
    pub waiting: String,
    pub call: String,
    pub settings: String,
}

/// The place `screen` is about: the start screen is "Rooms"; a room, a waiting room and a call are
/// the room's name under "Rooms" (a call or a waiting room with no name says what it is); the
/// direct-call page and the settings have their own names.
#[must_use]
pub(crate) fn place_of(screen: UiScreen, room_title: Option<&str>, words: &Words) -> Place {
    let under_rooms = |name: String| Place {
        crumbs: vec![(words.rooms.clone(), TAG_ROOMS)],
        name,
    };
    match screen {
        UiScreen::Lobby => Place { crumbs: Vec::new(), name: words.rooms.clone() },
        UiScreen::Settings => Place { crumbs: Vec::new(), name: words.settings.clone() },
        UiScreen::Direct => Place { crumbs: Vec::new(), name: words.direct.clone() },
        UiScreen::Room => under_rooms(room_title.map_or_else(|| words.rooms.clone(), str::to_string)),
        UiScreen::Waiting => under_rooms(room_title.map_or_else(|| words.waiting.clone(), str::to_string)),
        UiScreen::Call => under_rooms(room_title.map_or_else(|| words.call.clone(), str::to_string)),
    }
}

/// The place the window shows now.
#[must_use]
pub(crate) fn place(view: &CallView) -> Place {
    place_of(
        view.screen,
        view.room_title.as_deref(),
        &Words {
            rooms: t("azmeet-sidebar-rooms"),
            direct: t("azmeet-direct-title"),
            waiting: t("azmeet-waiting-room"),
            call: t("azmeet-location-call"),
            settings: t("azmeet-settings"),
        },
    )
}

/// The location block of the File tab.
pub(crate) fn location(view: &CallView, app: &RefAny) -> Dom {
    let place = place(view);
    let mut bar = LocationBar::create(place.name.as_str())
        .with_editable(false)
        .with_more(true)
        .with_form(view.frame.form)
        .with_on_event(app.clone(), on_location as LocationOnEventCallbackType);
    for (name, tag) in &place.crumbs {
        bar = bar.with_parent(LocationCrumb::create(name.as_str(), *tag));
    }
    bar.dom()
}

/// The block's reports: the "Rooms" crumb leaves the room's view for the start screen, `...` opens
/// File's items.
extern "C" fn on_location(mut data: RefAny, mut info: CallbackInfo, event: LocationEvent) -> Update {
    match event.kind {
        LocationEventKind::CrumbClicked => {
            // a room's view is left for the start screen; a call is left with Leave, not with a crumb
            let in_room_view = data
                .downcast_ref::<MeetState>()
                .is_some_and(|s| s.open_room.is_some() && s.room.as_ref().is_some_and(|r| r.stage == Stage::Start));
            if in_room_view {
                on_room_back(data, info)
            } else {
                Update::DoNothing
            }
        }
        LocationEventKind::MoreClicked => {
            let phone = data
                .downcast_ref::<MeetState>()
                .is_some_and(|s| ui_frame::phone_now(s.form, s.window_width));
            if phone {
                if let Some(mut s) = data.downcast_mut::<MeetState>() {
                    s.sheet = Some(SheetView::File);
                }
                return Update::RefreshDom;
            }
            open_file_menu(&data, &mut info);
            Update::DoNothing
        }
        // no pen: nothing is edited here
        LocationEventKind::EditStarted
        | LocationEventKind::EditChanged
        | LocationEventKind::EditCommitted
        | LocationEventKind::EditCancelled => Update::DoNothing,
    }
}

/// File's items as a drop-down menu under the `...`: Settings, Direct call, Connection settings.
fn open_file_menu(app: &RefAny, info: &mut CallbackInfo) {
    let item = |key: &str, callback: azul::callbacks::CallbackType| {
        MenuItem::String(StringMenuItem::create(label(key)).with_callback(app.clone(), callback))
    };
    let menu = Menu::create(vec![
        item("azmeet-settings", on_settings_open),
        item("azmeet-direct-title", ui_frame::go_direct_call),
        item("azmeet-connection-settings", on_connection_settings),
    ])
    .with_popup_position(MenuPopupPosition::BottomOfHitRect);
    if !info.open_menu_for_hit_node(menu.clone()) {
        info.open_menu(menu);
    }
}

#[cfg(test)]
#[path = "ui_location_test.rs"]
mod ui_location_test;

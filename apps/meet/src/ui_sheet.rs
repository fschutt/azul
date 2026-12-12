//! The phone's quick-action sheets (azul's `ActionSheet`): a room's (a long press on its row in the
//! sidebar: Open, Join call, Copy link, Leave room in red) and File's (the `...` of the location:
//! Settings, Direct call, Connection settings). They lie over the whole frame; a scrim tap or Escape
//! closes them. A desktop has none (it has the ribbon, the menus and the Preview).

use super::*;

use azul::{
    callbacks::ActionSheetOnEventCallbackType,
    widgets::{ActionSheet, ActionSheetEvent, ActionSheetEventKind, ActionSheetItem},
};
use azul_appkit::l10n::label;

use crate::{
    ui::{CallView, SheetView},
    ui_frame,
};

/// What a row of File's sheet is, in order: the key of its name, its icon.
pub(crate) static FILE_ROWS: [(&str, &str); 3] = [
    ("azmeet-settings", "settings"),
    ("azmeet-direct-title", "phone_in_talk"),
    ("azmeet-connection-settings", "cloud"),
];

/// What a row of a room's sheet is, in order: the key of its name, its icon, whether it is
/// dangerous (drawn in red). A sheet is a phone's, so the link row shares (the system's sheet).
pub(crate) static ROOM_ROWS: [(&str, &str, bool); 4] = [
    ("azmeet-sheet-open", "open_in_new", false),
    ("azmeet-join-call", "call", false),
    ("azmeet-share-link", "link", false),
    ("azmeet-leave-room", "logout", true),
];

/// The sheet over the frame, when a phone has one open.
pub(crate) fn sheet(view: &CallView, app: &RefAny, phone: bool) -> Option<Dom> {
    let kind = view.frame.sheet.as_ref().filter(|_| phone)?;
    let mut sheet = ActionSheet::create()
        .with_open(true)
        .with_form(view.frame.form)
        .with_on_event(app.clone(), on_sheet as ActionSheetOnEventCallbackType);
    match kind {
        SheetView::File => {
            sheet = sheet.with_title(t("azmeet-file-sheet-title").as_str(), t("azmeet-file-sheet-detail").as_str());
            for (i, (name, icon)) in FILE_ROWS.iter().enumerate() {
                sheet = sheet.with_item(ActionSheetItem::create(label(name), *icon, i));
            }
        }
        SheetView::Room(id) => {
            let row = view.lobby.as_ref().and_then(|l| l.rooms.iter().find(|r| r.room == *id))?;
            sheet = sheet.with_title(row.title.as_str(), row.detail.as_str());
            for (i, (name, icon, danger)) in ROOM_ROWS.iter().enumerate() {
                sheet = sheet.with_item(ActionSheetItem::create(label(name), *icon, i).with_danger(*danger));
            }
        }
    }
    Some(sheet.dom())
}

/// A row chosen runs its command; a scrim tap closes the sheet.
extern "C" fn on_sheet(mut data: RefAny, info: CallbackInfo, event: ActionSheetEvent) -> Update {
    let kind = data.downcast_mut::<MeetState>().and_then(|mut s| s.sheet.take());
    let Some(kind) = kind else {
        return Update::RefreshDom;
    };
    if event.kind != ActionSheetEventKind::ItemChosen {
        return Update::RefreshDom;
    }
    match kind {
        SheetView::File => match event.tag {
            0 => on_settings_open(data, info),
            1 => ui_frame::go_direct_call(data, info),
            2 => on_connection_settings(data, info),
            _ => Update::RefreshDom,
        },
        SheetView::Room(id) => {
            // every row opens the room first: Join call, Copy link and Leave room act on the open room
            ui_frame::leave_settings(&mut data);
            if let Some(mut s) = data.downcast_mut::<MeetState>() {
                s.direct.open = false;
                open_room_view(&mut s, &id, false);
            }
            match event.tag {
                0 => Update::RefreshDom,
                1 => ui_frame::go_room_call(data, info),
                2 => on_room_copy(data, info),
                3 => on_room_leave(data, info),
                _ => Update::RefreshDom,
            }
        }
    }
}

#[cfg(test)]
#[path = "ui_sheet_test.rs"]
mod ui_sheet_test;

//! "Import from another service" of File's `...`: the import window of azlin-importer with AzCalendar's calendars as its target. What an import or its
//! undo changed is read in the way every change from outside is.

use azul::{
    callbacks::{CallbackInfo, LayoutCallbackInfo, RefAny},
    dom::Dom,
};
use azul_importer::{
    model::Kind,
    plan::Shown,
    ui::{self as import_ui, Target},
    work,
};

use crate::{outside, ui_frame, CalState};

/// What AzCalendar takes from an export.
static KINDS: [Kind; 1] = [Kind::Events];

/// Opens the import window (one at a time).
pub(crate) fn open(info: &mut CallbackInfo, app: &RefAny, s: &CalState) {
    let target = Target {
        app: "calendar",
        name: "AzCalendar",
        kinds: &KINDS,
        places: work::places(std::sync::Arc::new(azul_storage::LocalDrive::new(&s.data_dir)), None, None),
        downloads: import_ui::downloads(),
        phone: ui_frame::phone_now(s),
        shown,
        on_changed,
    };
    s.importer.open(info, app, target, layout);
}

extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // the host is taken out first: the window's content must not hold the app's state
    let host = data.downcast_ref::<CalState>().map(|s| s.importer.clone());
    host.map_or_else(Dom::create_body, |host| host.dom(&info))
}

/// The events of the accounts: they have no file, and an export of the same account holds them all.
fn shown(app: &mut RefAny) -> Shown {
    let theirs = app.downcast_ref::<CalState>().map(|s| s.events.iter().filter(|e| s.from_server.has_calendar(&e.calendar)).cloned().collect()).unwrap_or_default();
    Shown { events: std::sync::Arc::new(theirs), ..Shown::default() }
}

fn on_changed(app: &mut RefAny, _info: &mut CallbackInfo, removed: &[String]) -> bool {
    app.downcast_mut::<CalState>().is_some_and(|mut s| {
        let changes = s.data.changed_here(removed);
        outside::take_data(&mut s, &changes)
    })
}

//! "Import from another service" of File's `...`: the import window of azlin-importer with AzNotes' notes as its target. What an import or its
//! undo changed is read in the way every change from outside is.

use azul::{
    callbacks::{CallbackInfo, LayoutCallbackInfo, RefAny},
    dom::Dom,
};
use azul_importer::{
    model::Kind,
    ui::{self as import_ui, Target},
    work,
};

use crate::{jobs, ui_frame, AppState};

/// What AzNotes takes from an export.
static KINDS: [Kind; 1] = [Kind::Notes];

/// Opens the import window (one at a time).
pub(crate) fn open(info: &mut CallbackInfo, app: &RefAny, s: &AppState) {
    let target = Target {
        app: "notes",
        name: "AzNotes",
        kinds: &KINDS,
        places: work::places(s.drive.clone(), None, None),
        downloads: import_ui::downloads(),
        phone: ui_frame::phone_now(s),
        shown: import_ui::nothing_shown,
        on_changed,
    };
    s.importer.open(info, app, target, layout);
}

extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // the host is taken out first: the window's content must not hold the app's state
    let host = data.downcast_ref::<AppState>().map(|s| s.importer.clone());
    host.map_or_else(Dom::create_body, |host| host.dom(&info))
}

fn on_changed(app: &mut RefAny, info: &mut CallbackInfo, _removed: &[String]) -> bool {
    let handle = app.clone();
    if let Some(mut s) = app.downcast_mut::<AppState>() {
        jobs::rescan(info, &handle, &mut s);
    }
    false
}

#[cfg(test)]
#[path = "import_other_test.rs"]
mod import_other_test;

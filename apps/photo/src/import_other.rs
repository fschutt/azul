//! "Import from another service" of File's `...`: the import window of azlin-importer with the Pictures folder as its target. The
//! pictures are files: AzPhoto opens them from there.

use azul::{
    callbacks::{CallbackInfo, LayoutCallbackInfo, RefAny},
    dom::Dom,
};
use azul_importer::{
    model::Kind,
    ui::{self as import_ui, Target},
    work,
};

use crate::PhotoApp;

/// What AzPhoto takes from an export.
static KINDS: [Kind; 1] = [Kind::Pictures];

/// Opens the import window (one at a time).
pub(crate) fn open(info: &mut CallbackInfo, app: &RefAny, s: &PhotoApp) {
    let target = Target {
        app: "photo",
        name: "AzPhoto",
        kinds: &KINDS,
        places: work::places(s.drive.clone(), None, import_ui::pictures()),
        downloads: import_ui::downloads(),
        phone: false,
        shown: import_ui::nothing_shown,
        on_changed,
    };
    s.importer.open(info, app, target, layout);
}

extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // the host is taken out first: the window's content must not hold the app's state
    let host = data.downcast_ref::<PhotoApp>().map(|s| s.importer.clone());
    host.map_or_else(Dom::create_body, |host| host.dom(&info))
}

/// Nothing of AzPhoto's own changed: its documents are not touched by an import.
fn on_changed(_app: &mut RefAny, _info: &mut CallbackInfo, _removed: &[String]) -> bool {
    false
}

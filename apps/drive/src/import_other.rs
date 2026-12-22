//! "Import from another service" of File's `...`: the import window of azlin-importer with the Documents and Pictures folders as its
//! target. What an import or its undo changed shows after the refresh every other change on disk gets.

use azul::{
    callbacks::{CallbackInfo, LayoutCallbackInfo, RefAny},
    dom::Dom,
};
use azul_importer::{
    model::Kind,
    ui::{self as import_ui, Target},
    work,
};

use crate::DriveState;

/// What AzDrive takes from an export.
static KINDS: [Kind; 2] = [Kind::Files, Kind::Pictures];

/// Where the journals of the imports are: the data folder of the Azlin apps.
fn data_root(s: &DriveState) -> Option<std::path::PathBuf> {
    s.kit.clone().downcast_ref::<azul_appkit::ui::Kit>().map(|kit| kit.data_root.clone())
}

/// Opens the import window (one at a time).
pub(crate) fn open(info: &mut CallbackInfo, app: &RefAny, s: &DriveState) {
    let Some(root) = data_root(s) else { return };
    let target = Target {
        app: "drive",
        name: "AzDrive",
        kinds: &KINDS,
        places: work::places(std::sync::Arc::new(azul_storage::LocalDrive::new(root)), import_ui::documents(), import_ui::pictures()),
        downloads: import_ui::downloads(),
        phone: s.phone,
        shown: import_ui::nothing_shown,
        on_changed,
    };
    s.importer.open(info, app, target, layout);
}

extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // the host is taken out first: the window's content must not hold the app's state
    let host = data.downcast_ref::<DriveState>().map(|s| s.importer.clone());
    host.map_or_else(Dom::create_body, |host| host.dom(&info))
}

fn on_changed(app: &mut RefAny, info: &mut CallbackInfo, _removed: &[String]) -> bool {
    let handle = app.clone();
    if let Some(mut s) = app.downcast_mut::<DriveState>() {
        crate::refresh(info, &handle, &mut s);
    }
    true
}

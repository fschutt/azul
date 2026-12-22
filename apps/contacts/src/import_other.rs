//! "Import from another service" of File's `...`: the import window of azlin-importer with AzContacts' address book as its target. What an import or its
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

use crate::ui::{self, ContactsApp};

/// What AzContacts takes from an export.
static KINDS: [Kind; 1] = [Kind::Contacts];

/// Opens the import window (one at a time).
pub(crate) fn open(info: &mut CallbackInfo, app: &RefAny, s: &ContactsApp) {
    let target = Target {
        app: "contacts",
        name: "AzContacts",
        kinds: &KINDS,
        places: work::places(std::sync::Arc::new(azul_storage::LocalDrive::new(&s.data_root)), None, None),
        downloads: import_ui::downloads(),
        phone: s.phone,
        shown,
        on_changed,
    };
    s.importer.open(info, app, target, layout);
}

extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // the host is taken out first: the window's content must not hold the app's state
    let host = data.downcast_ref::<ContactsApp>().map(|s| s.importer.clone());
    host.map_or_else(Dom::create_body, |host| host.dom(&info))
}

/// The contacts of the accounts: they have no file, and an export of the same account holds them all.
fn shown(app: &mut RefAny) -> Shown {
    let theirs = app.downcast_ref::<ContactsApp>().map(|s| s.book.iter().filter(|c| s.server.has(&c.uid)).cloned().collect()).unwrap_or_default();
    Shown { contacts: std::sync::Arc::new(theirs), ..Shown::default() }
}

fn on_changed(app: &mut RefAny, _info: &mut CallbackInfo, removed: &[String]) -> bool {
    app.downcast_mut::<ContactsApp>().is_some_and(|mut s| {
        let changes = s.folder.changed_here(removed);
        ui::take_changes(&mut s, &changes)
    })
}

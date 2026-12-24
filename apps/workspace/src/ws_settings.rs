//! Settings: the storage question (where the storage is, two optional fields), the account, and the language. The storage fields are the ones of the first install
//! page (`storage`): one answer, kept in the shared config.

use azul::prelude::*;
use azul_appkit::{
    l10n::t,
    ui::{language_switch, Kit},
};

use crate::{
    storage,
    ws_look::{card, frame_page, heading},
    ws_nav::View,
    Manager,
};

/// The page of the open view.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    match m.ws.view() {
        View::Services => services(m, app),
        View::Language => language(m),
        _ => page_of("workspace-page-storage", vec![storage::section(m, app)]),
    }
}

fn page_of(id: &str, children: Vec<Dom>) -> Dom {
    frame_page(id, children)
}

/// The account: who uses it, the recovery code, what it says to the person, and the accounts of this computer.
/// Sign out is in the sidebar's user area, on every page.
fn services(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let mut rows = vec![heading(&t("azworkspace-who-title")), card("workspace-services-who", vec![crate::ws_who::setting(ws, app)])];
    let account = crate::ws_accounts::setting(ws, app);
    if !account.is_empty() {
        rows.push(heading(&t("azworkspace-account-title")));
        rows.push(card("workspace-services-account", account));
    }
    rows.extend([
        heading(&t("azworkspace-recovery-title")),
        card("workspace-services-recovery", crate::ws_recovery::setting(ws, app)),
        heading(&t("azworkspace-notify-title")),
        card("workspace-services-notify", vec![crate::ws_host_mesh::notify_switch(ws, app)]),
    ]);
    frame_page("workspace-page-services", rows)
}

/// The language of the window: the kit's switch, which keeps the choice in the settings of the app.
fn language(m: &Manager) -> Dom {
    let mut kit = m.kit.clone();
    let now = kit.downcast_ref::<Kit>().map(|k| k.language()).unwrap_or_default();
    frame_page("workspace-page-language", vec![language_switch(&m.kit, now)])
}

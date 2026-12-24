//! Settings: what every Azlin app's settings begin with (the kit's General: the language, light or
//! dark, the design), the storage question (where the storage is, two optional fields) and the
//! services the workspace talks to. The storage fields are the ones of the first install
//! page (`storage`): one answer, kept in the shared config.

use azul::prelude::*;
use azul_appkit::{l10n::t, ui::general};

use crate::{
    storage,
    ws_look::{button, card, controls, frame_page, heading, plain},
    ws_nav::View,
    Manager,
};

/// The page of the open view.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    match m.ws.view() {
        View::Services => services(m, app),
        View::Storage => page_of("workspace-page-storage", vec![storage::section(m, app)]),
        _ => page_of("workspace-page-general", general(&m.kit)),
    }
}

fn page_of(id: &str, children: Vec<Dom>) -> Dom {
    frame_page(id, children)
}

/// What the workspace talks to: this computer, the servers of the company, the provider's page,
/// public DNS. Nothing else, and nothing is sent anywhere without a button. The account and Sign out
/// are in the sidebar's user area, on every page.
fn services(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let servers = ws.workspace.servers.len();
    let domains = ws.workspace.domains.len();
    let mut rows = vec![
        card(
            "workspace-services-list",
            vec![
                crate::ws_updates::setting(&t("azworkspace-services-servers"), plain(&servers.to_string())),
                crate::ws_updates::setting(&t("azworkspace-services-domains"), plain(&domains.to_string())),
            ],
        ),
        heading(&t("azworkspace-recovery-title")),
        card("workspace-services-recovery", crate::ws_recovery::setting(ws, app)),
        heading(&t("azworkspace-notify-title")),
        card("workspace-services-notify", vec![crate::ws_host_mesh::notify_switch(ws, app)]),
    ];
    let account = crate::ws_accounts::setting(ws, app);
    if !account.is_empty() {
        rows.push(heading(&t("azworkspace-account-title")));
        rows.push(card("workspace-services-account", account));
    }
    rows.push(controls(vec![button(app, "azworkspace-view-keys", "workspace-settings-keys", crate::ws_sshkeys::open_page())]));
    frame_page("workspace-page-services", rows)
}

//! Settings: the storage question (where the storage is, two optional fields), the services the
//! workspace talks to, and the language. The storage fields are the ones of the first install
//! page (`storage`): one answer, kept in the shared config.

use azul::prelude::*;
use azul_appkit::{l10n::t, pieces};

use crate::{
    storage,
    ws_look::{card, frame_page, heading, muted, plain},
    ws_nav::View,
    Manager,
};

/// The page of the open view.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    match m.ws.view() {
        View::Services => services(m, app),
        View::Language => language(),
        _ => page_of("workspace-page-storage", vec![storage::section(m, app)]),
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
    let rows = vec![
        heading(&t("azworkspace-services-title")),
        plain(&t("azworkspace-services-note")),
        card(
            "workspace-services-list",
            vec![
                muted(&t("azworkspace-services-servers")),
                pieces::text(servers.to_string()),
                muted(&t("azworkspace-services-domains")),
                pieces::text(domains.to_string()),
                muted(&t("azworkspace-services-dns")),
            ],
        ),
        heading(&t("azworkspace-notify-title")),
        card("workspace-services-notify", vec![crate::ws_host_mesh::notify_switch(ws, app), muted(&t("azworkspace-notify-note"))]),
    ];
    frame_page("workspace-page-services", rows)
}

/// The language is the system's (or the one `--language` names): the page says so.
fn language() -> Dom {
    frame_page(
        "workspace-page-language",
        vec![heading(&t("azworkspace-language-title")), plain(&t("azworkspace-language-note"))],
    )
}

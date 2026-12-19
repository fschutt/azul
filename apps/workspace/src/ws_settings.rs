//! Settings: the storage question (where the storage is, two optional fields), the services the
//! workspace talks to, and the language. The storage fields are the ones of the first install
//! page (`storage`): one answer, kept in the shared config.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::account;

use crate::{
    storage,
    ws_actions::Act,
    ws_login::LoginAct,
    ws_look::{button, card, heading, muted, frame_page, plain},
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
/// public DNS. Nothing else, and nothing is sent anywhere without a button.
fn services(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let servers = ws.workspace.servers.len();
    let domains = ws.workspace.domains.len();
    let mut rows = account_rows(m, app);
    rows.extend([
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
    ]);
    frame_page("workspace-page-services", rows)
}

/// The account that signed in and "Sign out", at the top of the page. A sample run has no login and shows none.
fn account_rows(m: &Manager, app: &RefAny) -> Vec<Dom> {
    let login = &m.ws.login;
    let Some(id) = login.signed_in_id().filter(|_| login.required) else { return Vec::new() };
    vec![
        heading(&t("azworkspace-account-title")),
        card(
            "workspace-account",
            vec![
                plain(&t_args("azworkspace-login-account", &[("id", Arg::from(account::short_id(id)))])),
                muted(&t("azworkspace-account-note")),
                button(app, "azworkspace-account-sign-out", "workspace-account-sign-out", Act::Login(LoginAct::SignOut)),
            ],
        ),
    ]
}

/// The language is the system's (or the one `--language` names): the page says so.
fn language() -> Dom {
    frame_page(
        "workspace-page-language",
        vec![heading(&t("azworkspace-language-title")), plain(&t("azworkspace-language-note"))],
    )
}

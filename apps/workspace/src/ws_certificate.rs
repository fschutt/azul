//! The certificate of the mail server: the card that gets it. Mail programs trust a server only
//! with a real certificate, and the authority gives one only when the names of the domain point at
//! the server. So the card offers the button once the lines are there, and until then it says why
//! it waits.
//!
//! What the card knows is what the last look at the server found (the `certificate` check) and
//! whether the server was told, in this run, to ask for it. Nothing here is saved.

use azul::prelude::*;
use azul_appkit::{l10n::t, pieces};
use azworkspace_core::{
    admin_model::Server,
    checks::{Fix, Level},
    dns_records::required_ready,
};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_jobs,
    ws_look::{self, button, card, controls, dot, heading, idle_button, muted, plain, primary},
};

/// Where the certificate of a domain's mail server stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// There is no server to ask: the card is not shown.
    NoServer,
    /// The lines of the domain are not all there: the authority would not find the server.
    WaitingForLines,
    /// The lines are there: the button is.
    Ready,
    /// The server was told to ask; a real certificate takes a minute or two.
    Asked,
    /// The server shows a real certificate.
    Valid,
}

/// The server that holds the mail of `domain`, if it is one the app can reach.
fn server_of<'a>(ws: &'a Ws, domain: &str) -> Option<&'a Server> {
    let id = ws_jobs::mail_server_of(ws, domain)?;
    ws.workspace.server(&id).filter(|s| s.host_key.is_some() && s.key.is_some())
}

/// Where the certificate stands: what the last look found, the lines, and the ask of this run.
pub(crate) fn state(ws: &Ws, domain: &str) -> State {
    let Some(server) = server_of(ws, domain) else {
        return State::NoServer;
    };
    let valid = server.checks.iter().any(|c| c.id == "certificate" && c.level == Level::Ok);
    if valid {
        return State::Valid;
    }
    if ws.cert_asked.contains(&server.id) {
        return State::Asked;
    }
    let lines = ws.workspace.domain(domain).is_some_and(|d| !d.records.is_empty() && required_ready(&d.records));
    if lines { State::Ready } else { State::WaitingForLines }
}

/// The card, or nothing when there is no server to ask.
pub(crate) fn card_of(ws: &Ws, app: &RefAny, domain: &str) -> Option<Dom> {
    let server = server_of(ws, domain)?;
    let id = server.id.as_str();
    let running = ws.running > 0;
    let state = state(ws, domain);
    let level = match state {
        State::Valid => Level::Ok,
        _ => Level::Warn,
    };
    let mut rows = vec![
        pieces::flex_row("gap: 8px; align-items: center;", vec![dot(level), heading(&t("azworkspace-cert-title"))]),
        plain(&t("azworkspace-cert-lead")),
    ];
    match state {
        State::Valid => rows.push(plain(&t("azworkspace-check-certificate-ok"))),
        State::WaitingForLines => rows.push(muted(&t("azworkspace-cert-wait-lines"))),
        State::Ready => {
            if let Some(check) = server.checks.iter().find(|c| c.id == "certificate") {
                rows.push(muted(&ws_look::say(&check.words)));
            }
            let act = Act::ServerFix(id.to_string(), Fix::GetCertificate);
            rows.push(controls(vec![if running {
                idle_button(app, "azworkspace-cert-get", "workspace-cert-get", act, "azworkspace-busy")
            } else {
                primary(app, "azworkspace-cert-get", "workspace-cert-get", act)
            }]));
        }
        State::Asked => {
            rows.push(muted(&t("azworkspace-cert-asked")));
            let act = Act::CheckServer(id.to_string());
            rows.push(controls(vec![if running {
                idle_button(app, "azworkspace-cert-look", "workspace-cert-look", act, "azworkspace-busy")
            } else {
                button(app, "azworkspace-cert-look", "workspace-cert-look", act)
            }]));
        }
        State::NoServer => return None,
    }
    Some(card("workspace-certificate", rows))
}

#[cfg(test)]
#[path = "ws_certificate_test.rs"]
mod ws_certificate_test;

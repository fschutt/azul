//! The sheet that lies over the page: the lines of the Advanced page as a text to copy, the page of
//! the provider that adds the lines, and (with the server pages) the form of a server, the key of a
//! server to confirm, the pasted key, a mailbox password shown once.
//!
//! One content for both forms: a phone draws it as a bottom sheet, a desktop as a dialog. The
//! content is built once here and the frame puts it where the form wants it.

use azul::{prelude::*, str::String as AzString};
use azul_appkit::{l10n::t, pieces};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::Act,
    ws_frame,
    ws_look::{button, code, code_block, controls, heading, muted, primary},
};

fn s(text: &str) -> AzString {
    AzString::from(text)
}

/// The title (a key) and the content of the open sheet, if one is open.
fn content(ws: &Ws, app: &RefAny) -> Option<(&'static str, Dom)> {
    match &ws.sheet {
        Sheet::None => None,
        // the first setup shows the key of the server on its page
        Sheet::HostKey { .. } if ws.onboarding_open => None,
        Sheet::Text { title, text, name } => Some((*title, text_sheet(app, title, text, name))),
        Sheet::Connect { domain, url } => Some(("azworkspace-connect-title", connect_sheet(ws, app, domain, url))),
        Sheet::AddServer | Sheet::HostKey { .. } | Sheet::Key | Sheet::Password { .. } => crate::ws_servers::sheet(ws, app),
    }
}

/// A text of the lines to copy: what was copied, and the text for a look.
fn text_sheet(app: &RefAny, title: &str, text: &str, name: &str) -> Dom {
    let zone = title == "azworkspace-adv-sheet-zone";
    let again = if zone { Act::CopyZone(name.to_string()) } else { Act::CopyAll(name.to_string()) };
    let mut row = vec![primary(app, "azworkspace-adv-copy-again", "workspace-sheet-copy", again)];
    if zone {
        row.push(button(app, "azworkspace-adv-save", "workspace-sheet-save", Act::SaveZone(name.to_string())));
    }
    row.push(button(app, "azworkspace-adv-check", "workspace-sheet-check", Act::LookNow(name.to_string())));
    row.push(button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet));
    pieces::column(
        "gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;",
        vec![
            heading(&t(title)),
            muted(&t("azworkspace-adv-copied")),
            code_block("workspace-sheet-text", text),
            controls(row),
            muted(&t(if zone { "azworkspace-adv-zone-note" } else { "azworkspace-adv-table-note" })),
        ],
    )
}

/// The provider's page that adds the lines. A sample run does not load a page: it shows the link.
fn connect_sheet(ws: &Ws, app: &RefAny, domain: &str, url: &str) -> Dom {
    let provider = ws
        .domain_view_of(domain)
        .and_then(|v| v.discovery.as_ref())
        .and_then(|d| d.provider_name())
        .unwrap_or_default();
    let page = if ws.services.sample_dns.is_some() {
        pieces::column("padding: 10px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 6px;", vec![code(url)])
    } else {
        Dom::create_webview(s(url)).with_css(if ws.phone { "width: 100%; height: 420px;" } else { "width: 100%; height: 440px;" })
    }
    .with_id(s("workspace-connect-page"));
    pieces::column(
        "gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;",
        vec![
            heading(&crate::ws_look::say(&azul_workspace_core::words::Words::new("azworkspace-connect-title").arg("provider", provider))),
            muted(&t("azworkspace-connect-note")),
            page,
            controls(vec![
                primary(app, "azworkspace-connect-done", "workspace-connect-done", Act::ConnectDone(domain.to_string())),
                button(app, "azworkspace-connect-browser", "workspace-connect-browser", Act::OpenUrl(url.to_string())),
                button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet),
            ]),
        ],
    )
}

/// The sheet as a dialog, on a desktop.
pub(crate) fn desktop(ws: &Ws, app: &RefAny) -> Option<Dom> {
    let (title, body) = content(ws, app)?;
    let body = pieces::column("min-width: 420px; max-width: 640px;", vec![body]);
    Some(ws_frame::dialog(&t(title), body, app))
}

/// The sheet as a bottom sheet, on a phone.
pub(crate) fn phone(ws: &Ws, app: &RefAny, info: &LayoutCallbackInfo) -> Option<Dom> {
    let (_, body) = content(ws, app)?;
    Some(ws_frame::bottom_sheet(body, app, info))
}

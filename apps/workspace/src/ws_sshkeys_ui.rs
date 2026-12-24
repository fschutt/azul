//! What stands around a public key: the key with "Copy key", its QR code and the steps of the hosting company, and the question before the
//! old key of a server is removed. The page of the keys is `ws_keys_ui`.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
    qr::QrCode,
    ui::qr_dom,
};
use azworkspace_core::vm::paste_places::{place, PASTE_PLACES};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_groups_ui::chip,
    ws_look::{button, button_text, code, controls, danger, heading, muted, plain},
    ws_sshkeys::{SshAct, SshSheet},
};

fn act(a: SshAct) -> Act {
    Act::Ssh(a)
}

/// A public line: shortened when long, with "Copy key" and "Show the whole key" beside it. Copy
/// always copies the whole line.
pub(crate) fn public_key(ws: &Ws, app: &RefAny, line: &str, id: &str) -> Vec<Dom> {
    let whole = ws.ssh_ui.whole_keys.iter().any(|l| l == line);
    let mut buttons = vec![button(app, "azworkspace-key-copy", &format!("workspace-key-copy{id}"), Act::CopyText(line.to_string()))];
    if line.chars().count() > crate::ws_sshkeys::SHORT_KEY_CHARS {
        let label = if whole { "azworkspace-key-show-less" } else { "azworkspace-key-show-whole" };
        buttons.push(button(app, label, &format!("workspace-key-whole{id}"), act(SshAct::WholeKey(line.to_string()))));
    }
    vec![code(&crate::ws_sshkeys::shown_key(line, whole)), controls(buttons)]
}

/// The id of the "other company" choice.
const OTHER: &str = "other";

/// Under a new public line: its QR code (for a phone that has the company's page open), the
/// companies, and the steps of the chosen one with the day they were checked.
pub(crate) fn paste_help(ws: &Ws, app: &RefAny, line: &str) -> Dom {
    let mut rows = Vec::new();
    if let Ok(symbol) = QrCode::encode(line.as_bytes()) {
        rows.push(pieces::flex_row("gap: 12px; align-items: center;", vec![qr_dom(&symbol, 3)]).with_id("workspace-key-qr"));
    }
    rows.push(heading(&t("azworkspace-paste-title")));
    let chosen = ws.ssh_ui.provider.as_deref();
    let mut chips: Vec<Dom> = PASTE_PLACES
        .iter()
        .map(|p| chip(app, p.name, &format!("workspace-paste-{}", p.id), act(SshAct::PickProvider(Some(p.id.to_string()))), chosen == Some(p.id)))
        .collect();
    chips.push(chip(app, &t("azworkspace-paste-other-name"), "workspace-paste-other", act(SshAct::PickProvider(Some(OTHER.to_string()))), chosen == Some(OTHER)));
    rows.push(controls(chips));
    match chosen.and_then(place) {
        Some(p) => {
            let steps: Vec<Dom> = p.steps.iter().enumerate().map(|(i, step)| plain(&format!("{}. {}", i + 1, t(step)))).collect();
            rows.push(pieces::column("gap: 4px;", steps).with_id("workspace-paste-steps"));
            if let Some(note) = p.note {
                rows.push(muted(&t(note)));
            }
            rows.push(controls(vec![button_text(app, &t_args("azworkspace-paste-open", &[("company", Arg::from(p.name))]), "workspace-paste-open", Act::OpenUrl(p.url.to_string()))]));
            rows.push(muted(&t_args("azworkspace-paste-checked", &[("day", Arg::from(p.checked)), ("company", Arg::from(p.name))])).with_id("workspace-paste-checked"));
        }
        None if chosen == Some(OTHER) => rows.push(plain(&t("azworkspace-paste-other")).with_id("workspace-paste-steps")),
        None => {}
    }
    pieces::column("gap: 6px;", rows)
}

/// The sheets of the SSH keys.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &SshSheet) -> (&'static str, Dom) {
    match sheet {
        SshSheet::RemoveClassical { server } => {
            let name = ws.workspace.server(server).map(|s| s.name.clone()).unwrap_or_default();
            let body = pieces::column(
                "gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;",
                vec![
                    plain(&t_args("azworkspace-ssh-classical-ask", &[("server", Arg::from(name.as_str()))])),
                    controls(vec![
                        button(app, "azworkspace-cancel", "workspace-sheet-close", Act::CloseSheet),
                        danger(app, "azworkspace-ssh-classical-remove-yes", "workspace-classical-remove-yes", act(SshAct::RemoveClassical(server.clone()))),
                    ]),
                ],
            )
            .with_id("workspace-classical-remove");
            ("azworkspace-ssh-classical-title", body)
        }
        SshSheet::Key(sheet) => crate::ws_keys_ui::sheet(ws, app, sheet),
    }
}

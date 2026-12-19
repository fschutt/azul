//! The views of the SSH keys: the QR code and the steps of the hosting company under a new key,
//! the old Ed25519 key of a server with its removal, and the audit of the keys of this computer.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
    qr::QrCode,
    ui::qr_dom,
};
use azworkspace_core::{
    admin_model::Server,
    ssh_audit::{AuditFix, AuditReport, AuditedKey},
    vm::paste_places::{place, PASTE_PLACES},
};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_groups_ui::chip,
    ws_look::{self, button, button_text, card, code, controls, danger, heading, line_row, muted, plain, primary},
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

/// The words of a fix.
fn fix_words(fix: AuditFix) -> &'static str {
    match fix {
        AuditFix::MoveToKeyring => "azworkspace-audit-fix-keyring",
        AuditFix::Replace => "azworkspace-audit-fix-replace",
        AuditFix::FixMode => "azworkspace-audit-fix-mode",
        AuditFix::EditConfig => "azworkspace-audit-fix-config",
        AuditFix::KeepOne => "azworkspace-audit-fix-keep-one",
        AuditFix::LimitOption => "azworkspace-audit-fix-limit",
        AuditFix::Note => "azworkspace-audit-fix-note",
    }
}

/// One key of the audit: what it is, where it is used.
fn audited_key(key: &AuditedKey, index: usize) -> Dom {
    let name = if key.path.is_empty() { t("azworkspace-audit-agent") } else { key.path.clone() };
    let kind = match key.bits {
        Some(bits) => format!("{} ({bits} bit)", key.algorithm),
        None => key.algorithm.clone(),
    };
    let protection = match key.encrypted {
        Some(true) => t("azworkspace-audit-passphrase"),
        Some(false) => t("azworkspace-audit-no-passphrase"),
        None => String::new(),
    };
    let hosts = if key.hosts.is_empty() { t("azworkspace-audit-no-hosts") } else { t_args("azworkspace-audit-hosts", &[("hosts", Arg::from(key.hosts.join(" ")))]) };
    pieces::column(
        "gap: 2px;",
        vec![pieces::block("font-weight: bold;", pieces::text(name.as_str())), muted(&format!("{kind}  {protection}")), muted(&hosts)],
    )
    .with_id(format!("workspace-audit-key-{index}").as_str())
}

/// The audit's part of the Keys page: the button, and what the last audit found.
pub(crate) fn audit_card(ws: &Ws, app: &RefAny) -> Dom {
    let mut rows = vec![heading(&t("azworkspace-audit-title"))];
    rows.push(controls(vec![button(app, "azworkspace-audit-run", "workspace-audit-run", act(SshAct::Audit))]));
    if let Some(report) = &ws.ssh_ui.audit {
        rows.extend(report_rows(app, report));
    }
    card("workspace-audit", rows)
}

fn report_rows(app: &RefAny, report: &AuditReport) -> Vec<Dom> {
    let mut rows = Vec::new();
    if report.keys.is_empty() {
        rows.push(plain(&t("azworkspace-audit-none")));
    }
    for (i, key) in report.keys.iter().enumerate() {
        rows.push(audited_key(key, i));
    }
    if !report.findings.is_empty() {
        rows.push(heading(&t("azworkspace-audit-findings")));
    }
    for (i, finding) in report.findings.iter().enumerate() {
        let text = format!("{} {}", ws_look::say(&finding.words), t(fix_words(finding.fix)));
        rows.push(line_row(&format!("workspace-audit-finding-{i}"), finding.level, "", &text, crate::ws_sshagent_ui::finding_buttons(app, report, finding, i)));
    }
    if report.truncated {
        rows.push(muted(&t("azworkspace-audit-truncated")));
    }
    rows
}

/// The old key of a server that moved to the hybrid key: its line is still on the server until the
/// person removes it.
pub(crate) fn classical_rows(app: &RefAny, server: &Server) -> Vec<Dom> {
    let Some(old) = &server.classical_key else { return Vec::new() };
    let mut rows = vec![muted(&t_args("azworkspace-ssh-classical-kept", &[("type", Arg::from(old.algorithm.as_str()))]))];
    if let Some(fingerprint) = &old.fingerprint {
        rows.push(code(fingerprint));
    }
    rows.push(controls(vec![button(app, "azworkspace-ssh-classical-remove", &format!("workspace-classical-remove-{}", server.id), act(SshAct::AskRemoveClassical(server.id.clone())))]));
    rows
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
                        danger(app, "azworkspace-ssh-classical-remove-yes", "workspace-classical-remove-yes", act(SshAct::RemoveClassical(server.clone()))),
                        primary(app, "azworkspace-cancel", "workspace-sheet-close", Act::CloseSheet),
                    ]),
                ],
            )
            .with_id("workspace-classical-remove");
            ("azworkspace-ssh-classical-title", body)
        }
        SshSheet::Agent(sheet) => crate::ws_sshagent_ui::sheet(ws, app, sheet),
    }
}

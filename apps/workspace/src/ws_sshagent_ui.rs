//! The views of the key agent: its card on the Keys page (on or off, the keys with their rules,
//! the signature log), the keys moved into the keyring, the question sheet, the move sheet step by
//! step, the replace sheet, and the password sheets of a server.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
    qr::QrCode,
    ui::qr_dom,
};
use azworkspace_core::{
    admin_model::Server,
    checks::Level,
    ssh_agent_policy::{AtLogin, Confirm, KeyPolicy, Unanswered, Verdict},
    ssh_audit::{AuditFix, AuditReport, Finding},
    ssh_move::{INCLUDE_LINE, MIN_BACKUP_PASSPHRASE},
    ssh_vault::agent_keys,
};

use crate::{
    ws::{Field, Ws},
    ws_actions::Act,
    ws_groups_ui::chip,
    ws_look::{ago_seconds, button, card, code, code_block, controls, danger, field, heading, line_row, muted, plain, primary, secret_field},
    ws_runners_ui::switch,
    ws_sshagent::{AgentAct, AgentSheet, BackupPick, DestKind, MoveStep, Reply, SshField},
    ws_sshkeys::SshAct,
};

fn act(a: AgentAct) -> Act {
    Act::Ssh(SshAct::Agent(a))
}

/// Enter in a field of the keys.
pub(crate) fn enter(field: SshField) -> Option<Act> {
    match field {
        SshField::Passphrase => Some(act(AgentAct::MoveRead)),
        SshField::BackupPass | SshField::BackupAgain | SshField::BackupPath => Some(act(AgentAct::MoveSaveBackup)),
        SshField::Password => None,
    }
}

fn confirm_chips(app: &RefAny, fp: &str, index: usize, confirm: Confirm) -> Dom {
    let pick = |c: Confirm, key: &str, id: &str| chip(app, &t(key), &format!("workspace-agent-{id}-{index}"), act(AgentAct::SetConfirm(fp.to_string(), c)), confirm == c);
    controls(vec![
        pick(Confirm::Always, "azworkspace-agent-confirm-always", "always"),
        pick(Confirm::ForMinutes(10), "azworkspace-agent-confirm-minutes", "minutes"),
        pick(Confirm::NeverForHosts, "azworkspace-agent-confirm-never", "never"),
    ])
}

/// The wait of a question (30 s, the default 60 s, 5 min), what silence means, and what the agent
/// at login does with the key. The defaults: 60 s, a no, held only for programs alone.
fn wait_chips(app: &RefAny, fp: &str, index: usize, policy: &KeyPolicy) -> Vec<Dom> {
    let wait = policy.wait_seconds();
    let secs = |n: u32, key: &str, id: &str| chip(app, &t(key), &format!("workspace-agent-wait-{id}-{index}"), act(AgentAct::SetWait(fp.to_string(), n)), wait == n);
    let silence = |u: Unanswered, key: &str, id: &str| chip(app, &t(key), &format!("workspace-agent-silence-{id}-{index}"), act(AgentAct::SetUnanswered(fp.to_string(), u)), policy.unanswered == u);
    let login = |l: AtLogin, key: &str, id: &str| chip(app, &t(key), &format!("workspace-agent-at-login-{id}-{index}"), act(AgentAct::SetAtLogin(fp.to_string(), l)), policy.at_login == l);
    let allow = silence(Unanswered::AllowOnce, "azworkspace-agent-silence-allow", "allow");
    vec![
        muted(&t("azworkspace-agent-wait")),
        controls(vec![secs(30, "azworkspace-agent-wait-30", "30"), secs(60, "azworkspace-agent-wait-60", "60"), secs(300, "azworkspace-agent-wait-300", "300")]),
        muted(&t("azworkspace-agent-silence")),
        controls(vec![
            silence(Unanswered::Deny, "azworkspace-agent-silence-deny", "deny"),
            if policy.unanswered == Unanswered::AllowOnce { pieces::block("color: #b3261e;", allow) } else { allow },
        ]),
        muted(&t("azworkspace-agent-at-login")),
        controls(vec![
            login(AtLogin::Automation, "azworkspace-agent-at-login-automation", "automation"),
            login(AtLogin::AskInWindow, "azworkspace-agent-at-login-window", "window"),
            login(AtLogin::Off, "azworkspace-agent-at-login-off", "off"),
        ]),
    ]
}

/// The agent's card on the Keys page (desktop).
pub(crate) fn agent_card(ws: &Ws, app: &RefAny) -> Dom {
    let agent = &ws.ssh_ui.agent;
    let mut rows = vec![heading(&t("azworkspace-agent-title")), muted(&t("azworkspace-agent-note"))];
    match &agent.running {
        Some(running) => {
            rows.push(line_row("workspace-agent-status", Level::Ok, "", &t_args("azworkspace-agent-on", &[("keys", Arg::from(running.keys)), ("socket", Arg::from(running.socket.display().to_string()))]), Vec::new()));
            rows.push(controls(vec![button(app, "azworkspace-agent-stop", "workspace-agent-stop", act(AgentAct::Stop)), button(app, "azworkspace-agent-read-log", "workspace-agent-read-log", act(AgentAct::ReadLog))]));
        }
        None => {
            rows.push(plain(&t("azworkspace-agent-off")).with_id("workspace-agent-status"));
            rows.push(controls(vec![primary(app, "azworkspace-agent-start", "workspace-agent-start", act(AgentAct::Start))]));
        }
    }
    rows.push(switch(app, "workspace-agent-login", &t("azworkspace-agent-login"), ws.workspace.ssh.agent_at_login, act(AgentAct::LoginItem), true));
    rows.push(muted(&t("azworkspace-agent-login-note")));
    let keys = agent_keys(&ws.workspace);
    if !keys.is_empty() {
        rows.push(heading(&t("azworkspace-agent-keys")));
    }
    for (i, (key, policy)) in keys.iter().enumerate() {
        let fp = key.fingerprint.clone().unwrap_or_default();
        rows.push(pieces::block("font-weight: bold;", pieces::text(key.label.as_str())));
        rows.push(muted(&format!("{}  {fp}", key.algorithm)));
        if !policy.hosts.is_empty() {
            rows.push(muted(&t_args("azworkspace-agent-hosts", &[("count", Arg::from(policy.hosts.len()))])));
        }
        rows.push(confirm_chips(app, &fp, i, policy.confirm));
        rows.push(switch(app, &format!("workspace-agent-auto-{i}"), &t("azworkspace-agent-automation"), policy.automation, act(AgentAct::ToggleAutomation(fp.clone())), !policy.hosts.is_empty()));
        let any = switch(app, &format!("workspace-agent-any-{i}"), &t("azworkspace-agent-any"), policy.automation_any_destination, act(AgentAct::ToggleAnyDestination(fp.clone())), true);
        rows.push(if policy.automation_any_destination { pieces::block("color: #b3261e;", any) } else { any });
        rows.extend(wait_chips(app, &fp, i, policy));
    }
    if !agent.log.is_empty() {
        rows.push(heading(&t("azworkspace-agent-log")));
    }
    let now = azul_appkit::update::unix_now();
    for (i, line) in agent.log.iter().enumerate() {
        let level = match line.verdict {
            Verdict::Allow => Level::Ok,
            Verdict::Ask => Level::Warn,
            Verdict::Deny => Level::Fail,
        };
        let program = if line.peer.program.is_empty() { t("azworkspace-agent-program-unknown") } else { line.peer.program.clone() };
        let text = t_args(
            "azworkspace-agent-log-line",
            &[("ago", Arg::from(ago_seconds(now.saturating_sub(line.time)))), ("program", Arg::from(program)), ("dest", Arg::from(line.dest.as_str())), ("name", Arg::from(line.name.as_str()))],
        );
        rows.push(line_row(&format!("workspace-agent-log-{i}"), level, "", &text, Vec::new()));
    }
    card("workspace-agent", rows)
}

/// The keys moved into the keyring: where each was, how far its move got, the undo.
pub(crate) fn moved_card(ws: &Ws, app: &RefAny) -> Option<Dom> {
    let moved = &ws.workspace.ssh.moved;
    if moved.is_empty() {
        return None;
    }
    let mut rows = vec![heading(&t("azworkspace-moved-title"))];
    for (i, m) in moved.iter().enumerate() {
        let fp = m.key.fingerprint.clone().unwrap_or_default();
        let state = if m.progress.deleted { t("azworkspace-moved-done") } else { t("azworkspace-moved-open") };
        rows.push(line_row(&format!("workspace-moved-{i}"), if m.progress.deleted { Level::Ok } else { Level::Warn }, "", &format!("{}  {state}", m.file), Vec::new()));
        rows.push(code(&fp));
        let mut buttons = Vec::new();
        if !m.progress.deleted {
            buttons.push(button(app, "azworkspace-moved-continue", &format!("workspace-moved-continue-{i}"), act(AgentAct::MoveContinue(fp.clone()))));
        } else {
            buttons.push(button(app, "azworkspace-moved-write-back", &format!("workspace-moved-write-back-{i}"), act(AgentAct::WriteBack(fp.clone()))));
        }
        rows.push(controls(buttons));
    }
    Some(card("workspace-moved", rows))
}

/// The buttons beside a finding of the audit: move it into the keyring, or replace it.
pub(crate) fn finding_buttons(app: &RefAny, report: &AuditReport, finding: &Finding, index: usize) -> Vec<Dom> {
    let hosts = report.keys.iter().find(|k| k.path == finding.path).map(|k| k.hosts.clone()).unwrap_or_default();
    match finding.fix {
        AuditFix::MoveToKeyring => vec![button(app, "azworkspace-keymove-button", &format!("workspace-audit-move-{index}"), act(AgentAct::MoveAsk(finding.path.clone())))],
        AuditFix::Replace if hosts.iter().any(|h| !h.contains(['*', '?', '!'])) => {
            vec![button(app, "azworkspace-rotate-button", &format!("workspace-audit-rotate-{index}"), act(AgentAct::RotateAsk(finding.path.clone())))]
        }
        _ => Vec::new(),
    }
}

/// The password buttons of a server whose key the app keeps.
pub(crate) fn server_rows(app: &RefAny, server: &Server) -> Vec<Dom> {
    if server.key.as_ref().and_then(|k| k.store_name()).is_none() {
        return Vec::new();
    }
    vec![controls(vec![
        button(app, "azworkspace-first-login-button", &format!("workspace-first-login-{}", server.id), act(AgentAct::FirstLoginAsk(server.id.clone()))),
        button(app, "azworkspace-password-off-button", &format!("workspace-password-off-{}", server.id), act(AgentAct::PasswordOffAsk(server.id.clone()))),
    ])]
}

fn sheet_body(id: &str, rows: Vec<Dom>) -> Dom {
    pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows).with_id(id)
}

fn ask_sheet(ws: &Ws, app: &RefAny) -> Dom {
    let Some(asked) = ws.ssh_ui.agent.asks.first() else { return sheet_body("workspace-agent-ask", vec![plain(&t("azworkspace-agent-ask-none"))]) };
    let program = if asked.peer.program.is_empty() { t("azworkspace-agent-program-unknown") } else { asked.peer.program.clone() };
    let chain = if asked.peer.parents.is_empty() { String::new() } else { asked.peer.parents.iter().rev().cloned().collect::<Vec<_>>().join(" → ") };
    let pid = asked.peer.pid.map(|p| p.to_string()).unwrap_or_default();
    let dest = match asked.dest_kind {
        DestKind::Host => t_args("azworkspace-agent-ask-host", &[("host", Arg::from(asked.dest.as_str())), ("user", Arg::from(asked.user.as_str()))]),
        DestKind::Forwarded => t_args("azworkspace-agent-ask-forwarded", &[("host", Arg::from(asked.dest.as_str()))]),
        DestKind::File => t_args("azworkspace-agent-ask-file", &[("namespace", Arg::from(asked.dest.as_str()))]),
        DestKind::Unknown => t("azworkspace-agent-ask-unknown"),
    };
    let mut rows = vec![
        plain(&t_args("azworkspace-agent-ask-who", &[("program", Arg::from(program)), ("pid", Arg::from(pid))])),
    ];
    if !chain.is_empty() {
        rows.push(muted(&t_args("azworkspace-agent-ask-chain", &[("chain", Arg::from(chain))])));
    }
    rows.push(plain(&dest));
    rows.push(muted(&t_args("azworkspace-agent-ask-key", &[("key", Arg::from(asked.comment.as_str())), ("fingerprint", Arg::from(asked.key.as_str()))])));
    if ws.ssh_ui.agent.asks.len() > 1 {
        rows.push(muted(&t_args("azworkspace-agent-ask-more", &[("count", Arg::from(ws.ssh_ui.agent.asks.len() - 1))])));
    }
    rows.push(controls(vec![
        primary(app, "azworkspace-agent-allow-once", "workspace-agent-allow-once", act(AgentAct::Reply(Reply::Once))),
        button(app, "azworkspace-agent-allow-minutes", "workspace-agent-allow-minutes", act(AgentAct::Reply(Reply::TenMinutes))),
        danger(app, "azworkspace-agent-deny", "workspace-agent-deny", act(AgentAct::Reply(Reply::Deny))),
    ]));
    sheet_body("workspace-agent-ask", rows)
}

fn move_sheet(ws: &Ws, app: &RefAny) -> Dom {
    let Some(moving) = &ws.ssh_ui.agent.moving else { return sheet_body("workspace-move", Vec::new()) };
    let drafts = &ws.ssh_ui.agent.drafts;
    let mut rows = vec![plain(&t_args("azworkspace-keymove-file", &[("path", Arg::from(moving.path.as_str()))]))];
    if !moving.hosts.is_empty() {
        rows.push(muted(&t_args("azworkspace-audit-hosts", &[("hosts", Arg::from(moving.hosts.join(" ")))])));
    }
    match &moving.step {
        MoveStep::Start => {
            rows.push(muted(&t("azworkspace-keymove-start-note")));
            if cfg!(target_os = "linux") {
                rows.push(muted(&t("azworkspace-keymove-linux-note")));
            }
            rows.push(controls(vec![primary(app, "azworkspace-keymove-read", "workspace-move-read", act(AgentAct::MoveRead))]));
        }
        MoveStep::NeedsPassphrase => {
            rows.push(plain(&t("azworkspace-keymove-needs-passphrase")));
            rows.push(secret_field(app, Field::Ssh(SshField::Passphrase), &drafts.passphrase, "azworkspace-keymove-passphrase", "azworkspace-keymove-passphrase-placeholder", "workspace-move-passphrase", "gap: 3px;"));
            rows.push(controls(vec![primary(app, "azworkspace-keymove-read", "workspace-move-read", act(AgentAct::MoveRead))]));
        }
        MoveStep::NotMoved(algorithm) => {
            rows.push(plain(&t_args("azworkspace-keymove-not-moved", &[("type", Arg::from(algorithm.as_str()))])));
        }
        MoveStep::Backup => {
            rows.push(heading(&t("azworkspace-keymove-backup-title")));
            let pick = moving.pick;
            let mut chips = vec![
                chip(app, &t("azworkspace-keymove-backup-file"), "workspace-move-pick-file", act(AgentAct::MovePick(BackupPick::File)), pick == Some(BackupPick::File)),
            ];
            if moving.paper.is_some() {
                chips.push(chip(app, &t("azworkspace-keymove-backup-paper"), "workspace-move-pick-paper", act(AgentAct::MovePick(BackupPick::Paper)), pick == Some(BackupPick::Paper)));
            }
            chips.push(chip(app, &t("azworkspace-keymove-backup-own"), "workspace-move-pick-own", act(AgentAct::MovePick(BackupPick::Own)), pick == Some(BackupPick::Own)));
            rows.push(controls(chips));
            match pick {
                Some(BackupPick::File) => {
                    rows.push(muted(&t_args("azworkspace-keymove-backup-file-note", &[("min", Arg::from(MIN_BACKUP_PASSPHRASE))])));
                    rows.push(field(app, Field::Ssh(SshField::BackupPath), &drafts.backup_path, "azworkspace-keymove-backup-path", "azworkspace-keymove-backup-path-placeholder", "workspace-move-backup-path", "gap: 3px;"));
                    rows.push(secret_field(app, Field::Ssh(SshField::BackupPass), &drafts.backup_pass, "azworkspace-keymove-backup-pass", "azworkspace-keymove-backup-pass-placeholder", "workspace-move-backup-pass", "gap: 3px;"));
                    rows.push(secret_field(app, Field::Ssh(SshField::BackupAgain), &drafts.backup_again, "azworkspace-keymove-backup-again", "azworkspace-keymove-backup-pass-placeholder", "workspace-move-backup-again", "gap: 3px;"));
                    rows.push(controls(vec![primary(app, "azworkspace-keymove-backup-save", "workspace-move-backup-save", act(AgentAct::MoveSaveBackup))]));
                }
                Some(BackupPick::Paper) => {
                    if let Some(paper) = &moving.paper {
                        rows.push(muted(&t("azworkspace-keymove-paper-note")));
                        if let Ok(symbol) = QrCode::encode(paper.as_bytes()) {
                            rows.push(qr_dom(&symbol, 3).with_id("workspace-move-paper-qr"));
                        }
                        rows.push(code_block("workspace-move-paper", paper));
                        rows.push(controls(vec![primary(app, "azworkspace-keymove-paper-done", "workspace-move-paper-done", act(AgentAct::MovePaperDone))]));
                    }
                }
                Some(BackupPick::Own) => rows.push(controls(vec![primary(app, "azworkspace-keymove-own-done", "workspace-move-own-done", act(AgentAct::MoveOwnDone))])),
                None => {}
            }
        }
        MoveStep::Test => {
            rows.push(heading(&t("azworkspace-keymove-test-title")));
            if moving.hosts.is_empty() {
                rows.push(plain(&t("azworkspace-keymove-no-hosts")));
                rows.push(controls(vec![primary(app, "azworkspace-keymove-no-host", "workspace-move-no-host", act(AgentAct::MoveNoHost))]));
            } else {
                rows.push(muted(&t("azworkspace-keymove-test-note")));
                if ws.ssh_ui.agent.running.is_none() {
                    rows.push(controls(vec![primary(app, "azworkspace-agent-start", "workspace-agent-start", act(AgentAct::Start))]));
                } else {
                    rows.push(controls(vec![primary(app, "azworkspace-keymove-test", "workspace-move-test", act(AgentAct::MoveTest))]));
                }
                for (i, (host, problem)) in moving.tests.iter().enumerate() {
                    let (level, text) = match problem {
                        None => (Level::Ok, t_args("azworkspace-keymove-test-passed", &[("host", Arg::from(host.as_str()))])),
                        Some(why) => (Level::Fail, t_args("azworkspace-keymove-test-failed", &[("host", Arg::from(host.as_str())), ("reason", Arg::from(why.as_str()))])),
                    };
                    rows.push(line_row(&format!("workspace-move-test-{i}"), level, "", &text, Vec::new()));
                }
            }
        }
        MoveStep::Config => {
            rows.push(heading(&t("azworkspace-keymove-config-title")));
            rows.push(muted(&t("azworkspace-keymove-config-note")));
            rows.push(code(INCLUDE_LINE));
            rows.push(controls(vec![primary(app, "azworkspace-keymove-config", "workspace-move-config", act(AgentAct::MoveConfig))]));
        }
        MoveStep::Delete => {
            rows.push(plain(&t_args("azworkspace-keymove-delete-ask", &[("path", Arg::from(moving.path.as_str()))])));
            rows.push(muted(&t("azworkspace-keymove-delete-note")));
            rows.push(controls(vec![
                danger(app, "azworkspace-keymove-delete", "workspace-move-delete", act(AgentAct::MoveDelete)),
                button(app, "azworkspace-cancel", "workspace-sheet-close", Act::CloseSheet),
            ]));
        }
        MoveStep::Done => rows.push(plain(&t_args("azworkspace-keymove-done", &[("path", Arg::from(moving.path.as_str()))]))),
    }
    sheet_body("workspace-move", rows)
}

/// The sheets of the agent.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &AgentSheet) -> (&'static str, Dom) {
    match sheet {
        AgentSheet::Ask => ("azworkspace-agent-ask-title", ask_sheet(ws, app)),
        AgentSheet::Move => ("azworkspace-keymove-title", move_sheet(ws, app)),
        AgentSheet::Rotate { path } => {
            let hosts = ws.ssh_ui.audit.as_ref().and_then(|r| r.keys.iter().find(|k| k.path == *path)).map(|k| k.hosts.join(" ")).unwrap_or_default();
            let body = sheet_body(
                "workspace-rotate",
                vec![
                    plain(&t_args("azworkspace-rotate-ask", &[("path", Arg::from(path.as_str())), ("hosts", Arg::from(hosts))])),
                    muted(&t("azworkspace-rotate-note")),
                    controls(vec![primary(app, "azworkspace-rotate-yes", "workspace-rotate-yes", act(AgentAct::Rotate(path.clone()))), button(app, "azworkspace-cancel", "workspace-sheet-close", Act::CloseSheet)]),
                ],
            );
            ("azworkspace-rotate-title", body)
        }
        AgentSheet::FirstLogin { server } => {
            let name = ws.workspace.server(server).map(|s| s.name.clone()).unwrap_or_default();
            let body = sheet_body(
                "workspace-first-login",
                vec![
                    plain(&t_args("azworkspace-first-login-ask", &[("server", Arg::from(name.as_str()))])),
                    muted(&t("azworkspace-first-login-note")),
                    secret_field(app, Field::Ssh(SshField::Password), &ws.ssh_ui.agent.drafts.password, "azworkspace-first-login-password", "azworkspace-first-login-password-placeholder", "workspace-first-login-password", "gap: 3px;"),
                    controls(vec![primary(app, "azworkspace-first-login-yes", "workspace-first-login-yes", act(AgentAct::FirstLogin(server.clone()))), button(app, "azworkspace-cancel", "workspace-sheet-close", Act::CloseSheet)]),
                ],
            );
            ("azworkspace-first-login-title", body)
        }
        AgentSheet::PasswordOff { server } => {
            let name = ws.workspace.server(server).map(|s| s.name.clone()).unwrap_or_default();
            let body = sheet_body(
                "workspace-password-off",
                vec![
                    plain(&t_args("azworkspace-password-off-ask", &[("server", Arg::from(name.as_str()))])),
                    muted(&t("azworkspace-password-off-note")),
                    controls(vec![
                        danger(app, "azworkspace-password-off-yes", "workspace-password-off-yes", act(AgentAct::PasswordOff(server.clone()))),
                        button(app, "azworkspace-password-on-button", "workspace-password-on", act(AgentAct::PasswordOn(server.clone()))),
                        button(app, "azworkspace-cancel", "workspace-sheet-close", Act::CloseSheet),
                    ]),
                ],
            );
            ("azworkspace-password-off-title", body)
        }
    }
}

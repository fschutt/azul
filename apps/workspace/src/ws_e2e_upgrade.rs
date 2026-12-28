//! The scenes of the upgrade of the mail server: the card among the programs of a server and the
//! sheet over it, step by step. The sample server of a scene is `ws_upgrade_fakes::UpgradeServer`;
//! it keeps the program, the data and the marker file the scripts change, and a scene says how it
//! goes wrong. **No scene reaches a real server.**
//!
//! | scene | what it shows |
//! |---|---|
//! | `upgrade` | the programs of the server: 1.2.4 runs, 1.4.0 is out, the card offers "Upgrade" |
//! | `upgrade-pending` | the card of a server where an upgrade was begun and not ended |
//! | `sheet-upgrade-list` | the look: what was found, the check of the room, "Continue" |
//! | `sheet-upgrade-space` | the room is not enough: the line is red and there is no "Continue" |
//! | `sheet-upgrade-failed` | the server cannot be reached: nothing was changed |
//! | `sheet-upgrade-confirm` | what changes; the notes ask to be read, so the button waits for the tick |
//! | `sheet-upgrade-ticked` | the same after "I read the notes" |
//! | `sheet-upgrade-running` | the steps while the work runs: four done, the backup running |
//! | `sheet-upgrade-done` | the new version runs; where the copy is |
//! | `sheet-upgrade-rolled-back` | the new version did not start; the old one runs again |
//! | `sheet-upgrade-rollback-failed` | the old version could not be put back; mail stays paused |
//! | `sheet-upgrade-lost` | the connection broke after the copy: look at the server |
//! | `sheet-upgrade-unfinished` | an upgrade that was begun and not ended: continue or go back |
//! | `sheet-upgrade-resume-confirm` | what "Continue" does |
//! | `sheet-upgrade-back-confirm` | what "Roll back" does |
//! | `sheet-upgrade-back-done` | after "Roll back": the old version runs, the copy was put back |

use std::sync::Arc;

use azworkspace_core::{
    admin_model,
    upgrade_run::{Finish, Stage, UpStep},
};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_e2e::{made_key, press, reset},
    ws_fakes::SampleSsh,
    ws_servers::ServerTab,
    ws_upgrade::{self, act, Answer, Mark, Plan, UpAct, UpUi},
    ws_upgrade_fakes::{Trouble, UpgradeServer},
};

/// The scenes this file makes.
static SCENES: &[&str] = &[
    "upgrade",
    "upgrade-pending",
    "sheet-upgrade-list",
    "sheet-upgrade-space",
    "sheet-upgrade-failed",
    "sheet-upgrade-confirm",
    "sheet-upgrade-ticked",
    "sheet-upgrade-running",
    "sheet-upgrade-done",
    "sheet-upgrade-rolled-back",
    "sheet-upgrade-mail-back",
    "mail-test",
    "sheet-upgrade-rollback-failed",
    "sheet-upgrade-lost",
    "sheet-upgrade-unfinished",
    "sheet-upgrade-resume-confirm",
    "sheet-upgrade-back-confirm",
    "sheet-upgrade-back-done",
];

/// Whether `name` is one of them.
pub(crate) fn is_scene(name: &str) -> bool {
    SCENES.contains(&name)
}

/// What the state op calls the way the work ended.
fn finish_name(up: &UpUi) -> &'static str {
    match &up.finish {
        None => "none",
        Some(Finish::Upgraded { .. }) => "upgraded",
        Some(Finish::RolledBack { .. }) => "rolled-back",
        Some(Finish::RollbackFailed { .. }) => "rollback-failed",
        Some(Finish::Undecided { .. }) => "undecided",
    }
}

/// What the state op calls how far an upgrade that was not ended got.
fn stage_name(stage: Stage) -> &'static str {
    match stage {
        Stage::Held => "held",
        Stage::Stopped => "stopped",
        Stage::BackedUp => "backed-up",
        Stage::Replaced => "replaced",
        Stage::Started => "started",
    }
}

/// The steps as one text: `preflight:done,hold:running`.
fn steps_text(up: &UpUi) -> String {
    let marks: Vec<String> = up
        .steps
        .iter()
        .map(|(step, mark)| {
            let how = match mark {
                Mark::Running => "running",
                Mark::Done => "done",
                Mark::Failed(_) => "failed",
            };
            format!("{}:{how}", step.name())
        })
        .collect();
    marks.join(",")
}

/// The server whose card the state op tells about: the one of the sheet, or, before any sheet was
/// opened, the first server of the workspace (its programs are open).
fn shown_server(ws: &Ws) -> String {
    if ws.upgrade.server.is_empty() {
        ws.workspace.servers.first().map(|server| server.id.clone()).unwrap_or_default()
    } else {
        ws.upgrade.server.clone()
    }
}

/// The keys the upgrade adds to the state op.
pub(crate) fn add_state(state: &mut serde_json::Value, ws: &Ws) {
    let up = &ws.upgrade;
    let rows = ws_upgrade::rows(up);
    let keys = serde_json::json!({
        "upgrade_step": up.step.name(),
        "upgrade_server": up.server,
        "upgrade_rows": rows.len(),
        "upgrade_rows_red": rows.iter().filter(|row| row.level == azworkspace_core::checks::Level::Fail).count(),
        "upgrade_target": up.target.as_ref().map(|target| target.stalwart.clone()).unwrap_or_default(),
        "upgrade_notes_first": up.notes_first,
        "upgrade_ticked": up.ticked,
        "upgrade_steps": steps_text(up),
        "upgrade_finish": finish_name(up),
        "upgrade_pending": up.pending.len(),
        "upgrade_marker": up.marker().map(|marker| stage_name(marker.stage)).unwrap_or("none"),
        "upgrade_card": crate::ws_upgrade::card_of(ws, &shown_server(ws)).map(|card| format!("{:?}", card.state).to_ascii_lowercase()).unwrap_or_default(),
    });
    if let (Some(into), Some(from)) = (state.as_object_mut(), keys.as_object()) {
        into.extend(from.iter().map(|(name, value)| (name.clone(), value.clone())));
    }
}

/// The programs of the server of the sample workspace, looked at: the mail program one version behind. The
/// server of the scene goes wrong the way `trouble` says. The server is returned.
fn start(ws: &mut Ws, trouble: Trouble) -> (Arc<UpgradeServer>, String) {
    reset(ws, admin_model::sample());
    if let Some(server) = ws.workspace.servers.first_mut() {
        server.key = Some(made_key());
    }
    let server = Arc::new(UpgradeServer::new(trouble));
    ws.services.ssh = Arc::new(SampleSsh::with_upgrade(server.clone()));
    let id = ws.workspace.servers.first().map(|entry| entry.id.clone()).unwrap_or_default();
    ws.show_server(&id, ServerTab::Programs);
    press(ws, Act::LookVersions);
    (server, id)
}

/// "Upgrade" pressed on the card: the sheet opens and the server is looked at.
fn open(ws: &mut Ws, trouble: Trouble) {
    let (_server, id) = start(ws, trouble);
    press(ws, act(UpAct::Open(id)));
}

/// The list, then the page that says what changes.
fn confirm(ws: &mut Ws, trouble: Trouble) {
    open(ws, trouble);
    press(ws, act(UpAct::Ask(Plan::Upgrade)));
}

/// The whole way: the list, what changes, the tick, the press that starts the work.
fn through(ws: &mut Ws, trouble: Trouble) {
    confirm(ws, trouble);
    press(ws, act(UpAct::Tick));
    press(ws, act(UpAct::Go));
}

/// Puts the window into the scene `name`.
pub(crate) fn scene(ws: &mut Ws, name: &str) -> Result<(), String> {
    match name {
        "upgrade" => {
            start(ws, Trouble::None);
        }
        "upgrade-pending" => {
            open(ws, Trouble::Unfinished);
            press(ws, act(UpAct::Close));
        }
        "sheet-upgrade-list" => open(ws, Trouble::None),
        "sheet-upgrade-space" => open(ws, Trouble::NoSpace),
        "sheet-upgrade-failed" => open(ws, Trouble::Unreachable),
        "sheet-upgrade-confirm" => confirm(ws, Trouble::None),
        "sheet-upgrade-ticked" => {
            confirm(ws, Trouble::None);
            press(ws, act(UpAct::Tick));
        }
        "sheet-upgrade-running" => {
            // the work runs on a worker: the scene shows the window after four steps
            confirm(ws, Trouble::None);
            press(ws, act(UpAct::Tick));
            ws.upgrade.step = ws_upgrade::Step::Running(Plan::Upgrade);
            let server = ws.upgrade.server.clone();
            for (step, mark) in [(UpStep::Preflight, Mark::Done), (UpStep::MailBefore, Mark::Done), (UpStep::Hold, Mark::Done), (UpStep::Stop, Mark::Done), (UpStep::Backup, Mark::Running)] {
                let _next = ws_upgrade::apply(ws, Answer::Step { server: server.clone(), step, mark });
            }
        }
        "sheet-upgrade-done" => through(ws, Trouble::None),
        "sheet-upgrade-rolled-back" => through(ws, Trouble::NewDoesNotStart),
        "sheet-upgrade-mail-back" => through(ws, Trouble::NewLosesMail),
        "mail-test" => {
            start(ws, Trouble::None);
            let server = shown_server(ws);
            press(ws, act(UpAct::Test(server)));
        }
        "sheet-upgrade-rollback-failed" => through(ws, Trouble::RollbackFails),
        "sheet-upgrade-lost" => through(ws, Trouble::LoseAfterBackup),
        "sheet-upgrade-unfinished" => open(ws, Trouble::Unfinished),
        "sheet-upgrade-resume-confirm" => {
            open(ws, Trouble::Unfinished);
            press(ws, act(UpAct::Ask(Plan::Resume)));
        }
        "sheet-upgrade-back-confirm" => {
            open(ws, Trouble::Unfinished);
            press(ws, act(UpAct::Ask(Plan::Back)));
        }
        "sheet-upgrade-back-done" => {
            open(ws, Trouble::Unfinished);
            press(ws, act(UpAct::Ask(Plan::Back)));
            press(ws, act(UpAct::Go));
        }
        other => return Err(format!("no scene named {other}")),
    }
    ws.notice = None;
    Ok(())
}

#[cfg(test)]
#[path = "ws_e2e_upgrade_test.rs"]
mod ws_e2e_upgrade_test;

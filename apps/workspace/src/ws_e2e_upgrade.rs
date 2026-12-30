//! The scenes of the upgrade of the mail server: the card among the programs of a server and the
//! sheet over it, step by step. The mail server of a scene is a `SampleMail`, which remembers what
//! the orders made, and a scene says how it goes wrong. **No scene reaches a real server.**
//!
//! | scene | what it shows |
//! |---|---|
//! | `upgrade` | the programs of the server: 1.2.4 runs, 1.4.0 is out, the card offers "Upgrade" |
//! | `upgrade-pending` | the card of a server that works on an upgrade while nobody watches it |
//! | `sheet-upgrade-list` | the look: what was found, "Continue" |
//! | `sheet-upgrade-unhealthy` | the mail server does not run: the line is red and there is no "Continue" |
//! | `sheet-upgrade-failed` | the server cannot be reached: nothing was changed |
//! | `sheet-upgrade-confirm` | what changes; the notes ask to be read, so the button waits for the tick |
//! | `sheet-upgrade-ticked` | the same after "I read the notes" |
//! | `sheet-upgrade-running` | the steps while the server is at it: the new version is there, the copy runs |
//! | `sheet-upgrade-done` | the new version runs; where the copy is |
//! | `sheet-upgrade-rolled-back` | the new version did not answer; the old one runs again |
//! | `sheet-upgrade-lost` | the server gives no answer after it began: it goes on by itself |

use std::sync::Arc;

use azworkspace_core::{
    admin_model,
    mail_setup::version_of,
    mail_setup_fake::{Newer, OLD},
    mail_upgrade::{Finish, Mark, UpStep},
    server_orders::{
        program::{Answers, Runs, Trouble},
        Seen,
    },
    words::Words,
};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_e2e::{made_key, press, reset},
    ws_fakes::SampleDoor,
    ws_servers::ServerTab,
    ws_upgrade::{self, act, Answer, UpAct, UpUi},
};

/// The scenes this file makes.
static SCENES: &[&str] = &[
    "upgrade",
    "upgrade-pending",
    "sheet-upgrade-list",
    "sheet-upgrade-unhealthy",
    "sheet-upgrade-failed",
    "sheet-upgrade-confirm",
    "sheet-upgrade-ticked",
    "sheet-upgrade-running",
    "sheet-upgrade-done",
    "sheet-upgrade-rolled-back",
    "sheet-upgrade-lost",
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
        Some(Finish::WentBack { .. }) => "went-back",
    }
}

/// The steps as one text: `fetch:done,copies:running`.
fn steps_text(up: &UpUi) -> String {
    let marks: Vec<String> = up
        .steps
        .iter()
        .map(|(step, mark)| {
            let how = match mark {
                Mark::Running => "running",
                Mark::Again(_) => "again",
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
        "upgrade_target": up.target.map(|target| target.to_string()).unwrap_or_default(),
        "upgrade_notes_first": up.notes_first,
        "upgrade_ticked": up.ticked,
        "upgrade_steps": steps_text(up),
        "upgrade_finish": finish_name(up),
        "upgrade_pending": up.pending.len(),
        "upgrade_card": crate::ws_upgrade::card_of(ws, &shown_server(ws)).map(|card| format!("{:?}", card.state).to_ascii_lowercase()).unwrap_or_default(),
    });
    if let (Some(into), Some(from)) = (state.as_object_mut(), keys.as_object()) {
        into.extend(from.iter().map(|(name, value)| (name.clone(), value.clone())));
    }
}

/// The programs of the server of the sample workspace, looked at: the mail program one version behind. The next upgrade
/// turns out as `newer` says. The server is returned.
fn start(ws: &mut Ws, newer: Newer) -> (Arc<SampleDoor>, String) {
    reset(ws, admin_model::sample());
    if let Some(server) = ws.workspace.servers.first_mut() {
        server.key = Some(made_key());
    }
    let door = Arc::new(SampleDoor::default());
    door.mail_server().turns_out(newer);
    // no scene downloads anything: the new version is on the server already
    let approved = version_of(&ws.services.approved.release.stalwart);
    door.mail_server().change(|stand| stand.brought = Seen::Known([OLD].into_iter().chain(approved).collect()));
    ws.services.door = door.clone();
    let id = ws.workspace.servers.first().map(|entry| entry.id.clone()).unwrap_or_default();
    ws.show_server(&id, ServerTab::Programs);
    press(ws, Act::LookVersions);
    (door, id)
}

/// "Upgrade" pressed on the card: the sheet opens and the server is looked at.
fn open(ws: &mut Ws, newer: Newer) {
    let (_door, id) = start(ws, newer);
    press(ws, act(UpAct::Open(id)));
}

/// The list, then the page that says what changes.
fn confirm(ws: &mut Ws, newer: Newer) {
    open(ws, newer);
    press(ws, act(UpAct::Ask));
}

/// The whole way: the list, what changes, the tick, the press that starts the work.
fn through(ws: &mut Ws, newer: Newer) {
    confirm(ws, newer);
    press(ws, act(UpAct::Tick));
    press(ws, act(UpAct::Go));
}

/// The words for a server that gives no answer.
fn no_answer() -> Words {
    Words::new("azworkspace-ssh-unreachable").arg("host", "203.0.113.10")
}

/// Puts the window into the scene `name`.
pub(crate) fn scene(ws: &mut Ws, name: &str) -> Result<(), String> {
    match name {
        "upgrade" => {
            start(ws, Newer::Good);
        }
        "upgrade-pending" => {
            through(ws, Newer::Unwatched(no_answer()));
            press(ws, act(UpAct::Close));
        }
        "sheet-upgrade-list" => open(ws, Newer::Good),
        "sheet-upgrade-unhealthy" => {
            let (door, id) = start(ws, Newer::Good);
            door.mail_server().change(|stand| (stand.runs, stand.answers) = (Seen::Known(Runs::No), Answers::No));
            press(ws, act(UpAct::Open(id)));
        }
        "sheet-upgrade-failed" => {
            let (door, id) = start(ws, Newer::Good);
            door.mail_server().refuse(Some(no_answer()));
            press(ws, act(UpAct::Open(id)));
        }
        "sheet-upgrade-confirm" => confirm(ws, Newer::Good),
        "sheet-upgrade-ticked" => {
            confirm(ws, Newer::Good);
            press(ws, act(UpAct::Tick));
        }
        "sheet-upgrade-running" => {
            // the work runs on a worker: the scene shows the window after one step
            confirm(ws, Newer::Good);
            press(ws, act(UpAct::Tick));
            ws.upgrade.step = ws_upgrade::Step::Running;
            let server = ws.upgrade.server.clone();
            for (step, mark) in [(UpStep::Fetch, Mark::Done), (UpStep::Copies, Mark::Running)] {
                let _next = ws_upgrade::apply(ws, Answer::Step { server: server.clone(), step, mark });
            }
        }
        "sheet-upgrade-done" => through(ws, Newer::Good),
        "sheet-upgrade-rolled-back" => through(ws, Newer::Worse([Trouble::DoesNotAnswer].into())),
        "sheet-upgrade-lost" => through(ws, Newer::Unwatched(no_answer())),
        other => return Err(format!("no scene named {other}")),
    }
    ws.notice = None;
    Ok(())
}

#[cfg(test)]
#[path = "ws_e2e_upgrade_test.rs"]
mod ws_e2e_upgrade_test;

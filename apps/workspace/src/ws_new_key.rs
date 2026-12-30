//! A new signing key for this computer after the recovery code: the line, the sheet and the work ([`azworkspace_core::signing_change`]).
//!
//! ```text
//! the code brought the key of the computer before -> the sheet asks -> a new key -> each server puts it in the place of the old one
//! ```
//!
//! A server that was not reached stays in the line, and any later work on it changes the key there too, also the look once a minute.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::{Id, Role, TakesOrders},
    checks::Level,
    server_orders::Stay,
    signing_change::{self, Noted, Step},
    words::{Outcome, Words},
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, work_quietly, Act, Effect},
    ws_jobs::{Next, WsJob},
    ws_key_work::{KeyAct, KeyJob, KeySheet},
    ws_lines::{Line, Place},
    ws_look::{button, controls, danger, muted, plain, primary, say},
    ws_orders::{keep, place_of, Came, Door, Place as At, Whose},
    ws_sshkeys::{SshAct, SshJob, SshSheet},
};

/// What the window holds of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct NewKeyUi {
    makes: Makes,
    /// The servers that are asked now.
    asked: BTreeSet<Id>,
    /// Why a server still takes the old key, as the last look at it said.
    why: BTreeMap<Id, Words>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Makes {
    #[default]
    Nothing,
    AtWork,
    Not(Words),
}

/// The presses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NewKeyAct {
    Open,
    Make,
    /// Asks the servers again that still take the old key.
    Again,
}

/// The work.
#[derive(Clone)]
pub(crate) enum NewKeyJob {
    Make { door: Arc<dyn Door> },
    Ask { of: Whose, at: At, door: Arc<dyn Door> },
}

/// What the work came to.
#[derive(Clone, Debug)]
pub(crate) enum NewKeyAnswer {
    Made(Outcome<()>),
    Asked { of: Whose, came: Came<()> },
}

/// Runs the work.
pub(crate) fn run(job: NewKeyJob) -> NewKeyAnswer {
    match job {
        NewKeyJob::Make { door } => NewKeyAnswer::Made(door.new_key()),
        NewKeyJob::Ask { of, at, door } => NewKeyAnswer::Asked { of, came: door.meet(&at) },
    }
}

fn job_of(job: NewKeyJob) -> WsJob {
    WsJob::Ssh(Box::new(SshJob::Key(Box::new(KeyJob::NewKey(Box::new(job))))))
}

fn open(ws: &mut Ws) {
    ws.sheet = Sheet::Ssh(SshSheet::Key(KeySheet::NewKey));
}

fn is_open(ws: &Ws) -> bool {
    ws.sheet == Sheet::Ssh(SshSheet::Key(KeySheet::NewKey))
}

fn make(ws: &mut Ws) -> WsJob {
    ws.ssh_ui.new_key.makes = Makes::AtWork;
    job_of(NewKeyJob::Make { door: ws.services.door.clone() })
}

/// Somebody signed in. After the recovery code the window asks whether this computer gets a key of its own. Without a server that takes orders there is
/// no question: the new key changes nothing for anybody.
pub(crate) fn after_sign_in(ws: &mut Ws) -> Next {
    match (signing_change::noted(&ws.dir), ws.workspace.signing.step) {
        (Noted::No, _) | (Noted::CameBack, Step::Waits) => {}
        (Noted::CameBack, Step::Settled | Step::Changed) => {
            let takes = |server: &&azworkspace_core::admin_model::Server| match server.orders {
                TakesOrders::Yes { .. } => true,
                TakesOrders::NotYet => false,
            };
            let servers = ws.workspace.servers.iter().filter(takes).map(|server| server.id.clone()).collect();
            ws.workspace.signing.came_back(servers);
        }
    }
    match ws.workspace.signing.step {
        Step::Settled | Step::Changed => Next::nothing(),
        Step::Waits => {
            let mut next = Next::save();
            if ws.workspace.signing.still.is_empty() {
                next.jobs.push(make(ws));
            } else if ws.sheet == Sheet::None {
                open(ws);
            }
            next
        }
    }
}

/// The work on every server that still takes the old key and is not asked already.
fn asks(ws: &mut Ws) -> Vec<WsJob> {
    let mut jobs = Vec::new();
    for id in ws.workspace.signing.still.clone() {
        if ws.ssh_ui.new_key.asked.contains(&id) {
            continue;
        }
        match place_of(ws, &id) {
            Some((of, at)) => {
                ws.ssh_ui.new_key.asked.insert(id);
                jobs.push(job_of(NewKeyJob::Ask { of, at, door: ws.services.door.clone() }));
            }
            None => {
                ws.ssh_ui.new_key.why.insert(id, Words::new("azworkspace-fix-needs-key"));
            }
        }
    }
    jobs
}

/// A press.
pub(crate) fn reduce(ws: &mut Ws, act: NewKeyAct, out: &mut Vec<Effect>) {
    match act {
        NewKeyAct::Open => open(ws),
        NewKeyAct::Make => match (ws.workspace.signing.step, &ws.ssh_ui.new_key.makes) {
            (Step::Settled | Step::Changed, _) | (Step::Waits, Makes::AtWork) => {}
            (Step::Waits, Makes::Nothing | Makes::Not(_)) => {
                let job = make(ws);
                work(ws, "azworkspace-busy-key", job, out);
            }
        },
        NewKeyAct::Again => {
            for job in asks(ws) {
                work_quietly(ws, job, out);
            }
        }
    }
}

/// An answer.
pub(crate) fn apply(ws: &mut Ws, answer: NewKeyAnswer) -> Next {
    let mut next = Next::save();
    match answer {
        NewKeyAnswer::Made(Ok(())) => {
            ws.ssh_ui.new_key.makes = Makes::Nothing;
            signing_change::forget(&ws.dir);
            ws.workspace.signing.changed();
            next.jobs = asks(ws);
            next.jobs.extend(crate::ws_groups_file::again(ws));
        }
        NewKeyAnswer::Made(Err(words)) => {
            if !is_open(ws) {
                ws.notice = Some(words.clone());
            }
            ws.ssh_ui.new_key.makes = Makes::Not(words);
        }
        NewKeyAnswer::Asked { of, came } => {
            ws.ssh_ui.new_key.asked.remove(&of.server);
            if let Err(words) = came.result {
                ws.ssh_ui.new_key.why.insert(of.server.clone(), words);
            }
            // drop: a server that went out of the list, or got another address, is in no list of old keys any more
            let _ = keep(ws, &of, came.orders, came.met);
        }
    }
    next
}

/// A server was asked and still takes the old key.
pub(crate) fn stays(ws: &mut Ws, server: &str, stay: Stay) {
    match stay {
        Stay::NotAsked => {}
        Stay::Refused(words) => {
            ws.ssh_ui.new_key.why.insert(server.to_string(), words);
        }
    }
}

/// The last server put the new key in the place of the old one.
pub(crate) fn settled(ws: &mut Ws) {
    ws.ssh_ui.new_key.why.clear();
    if is_open(ws) {
        ws.sheet = Sheet::None;
    }
    ws.notice = Some(Words::new("azworkspace-new-key-done"));
}

/// The names of the servers that still take the old key.
fn names(ws: &Ws) -> String {
    let name = |id: &Id| ws.workspace.server(id).map(|server| server.name.clone());
    ws.workspace.signing.still.iter().filter_map(name).collect::<Vec<_>>().join(", ")
}

/// The line of the overview.
pub(crate) fn lines(ws: &Ws) -> Vec<Line> {
    let words = match ws.workspace.signing.step {
        Step::Settled => return Vec::new(),
        Step::Waits if ws.workspace.signing.still.is_empty() => match &ws.ssh_ui.new_key.makes {
            Makes::Nothing | Makes::AtWork => return Vec::new(),
            Makes::Not(words) => words.clone(),
        },
        Step::Waits => Words::new("azworkspace-new-key-line"),
        Step::Changed => Words::new("azworkspace-new-key-still").arg("servers", names(ws)),
    };
    vec![Line { id: "keys:signing".to_string(), level: Level::Warn, source: String::new(), words, fix: None, place: Place::NewKey }]
}

/// The other owners: each of them can take the old key out at once.
fn other_owner(ws: &Ws) -> Option<Dom> {
    let me = ws.actor();
    let names: Vec<&str> = ws.workspace.people.iter().filter(|person| person.id != me && person.role == Role::Owner).map(|person| person.name.as_str()).collect();
    (!names.is_empty()).then(|| muted(&t_args("azworkspace-new-key-owner", &[("name", Arg::from(names.join(", ")))])).with_id("workspace-new-key-owner"))
}

/// The sheet: its title and what stands in it.
pub(crate) fn sheet(ws: &Ws, app: &RefAny) -> (&'static str, Dom) {
    let act = |act| Act::Ssh(SshAct::Key(KeyAct::NewKey(act)));
    let close = |key| button(app, key, "workspace-sheet-close", Act::CloseSheet);
    let ui = &ws.ssh_ui.new_key;
    let mut lines = Vec::new();
    match (ws.workspace.signing.step, &ui.makes) {
        (Step::Settled, _) => lines.push(controls(vec![close("azworkspace-close")])),
        (Step::Waits, Makes::AtWork) => {
            lines.push(plain(&t("azworkspace-busy-key")));
            lines.push(controls(vec![close("azworkspace-close")]));
        }
        (Step::Waits, makes @ (Makes::Nothing | Makes::Not(_))) => {
            lines.push(plain(&t("azworkspace-new-key-ask")));
            lines.push(plain(&t_args("azworkspace-new-key-servers", &[("servers", Arg::from(names(ws)))])));
            lines.extend(other_owner(ws));
            match makes {
                Makes::Not(words) => lines.push(plain(&say(words)).with_id("workspace-new-key-not")),
                Makes::Nothing | Makes::AtWork => {}
            }
            // the computer of before gives no order any more, also when somebody still works on it
            lines.push(controls(vec![close("azworkspace-step-later"), danger(app, "azworkspace-new-key-make", "workspace-new-key-make", act(NewKeyAct::Make))]));
        }
        (Step::Changed, _) => {
            lines.push(plain(&t("azworkspace-new-key-open")));
            for id in &ws.workspace.signing.still {
                let Some(server) = ws.workspace.server(id) else { continue };
                let words = match ui.why.get(id) {
                    _ if ui.asked.contains(id) => t("azworkspace-busy-server"),
                    Some(words) => say(words),
                    None => t("azworkspace-new-key-not-yet"),
                };
                lines.push(plain(&format!("{}: {words}", server.name)).with_id(format!("workspace-new-key-{id}")));
            }
            lines.extend(other_owner(ws));
            let mut buttons = vec![close("azworkspace-close")];
            if ws.workspace.signing.still.iter().any(|id| !ui.asked.contains(id)) {
                buttons.push(primary(app, "azworkspace-try-again", "workspace-new-key-again", act(NewKeyAct::Again)));
            }
            lines.push(controls(buttons));
        }
    }
    ("azworkspace-new-key-title", pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", lines).with_id("workspace-new-key"))
}

#[cfg(test)]
#[path = "ws_new_key_test.rs"]
mod ws_new_key_test;

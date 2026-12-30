//! New keys for this computer after the recovery code: the line, the sheet and the work ([`azworkspace_core::signing_change`]).
//!
//! ```text
//! the code brought the keys of the computer before -> the sheet asks -> a new signing key -> each server puts it in the place of the old one
//!                                                                    -> a new SSH key for each one that opens a server
//! ```
//!
//! The SSH keys come after the servers were asked, so that no server gets two orders with two signing keys at once. Each is replaced as with "Replace key"
//! on its page ([`crate::ws_key_work`]). One that could not be replaced stays on the sheet, with the reason.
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
    key_list::{ListedKey, Todo, UsedOn},
    server_orders::Stay,
    signing_change::{self, Noted, Step},
    words::{Outcome, Words},
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, work_quietly, Act, Effect},
    ws_jobs::{Next, WsJob},
    ws_key_work::{start_replace, KeyAct, KeyJob, KeySheet, Start},
    ws_lines::{Line, Place},
    ws_look::{button, controls, danger, muted, plain, primary, say},
    ws_orders::{keep, place_of, Came, Door, Place as At, Whose},
    ws_sshkeys::{listed, SshAct, SshJob, SshSheet},
};

/// What the window holds of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct NewKeyUi {
    makes: Makes,
    /// The servers that are asked now.
    asked: BTreeSet<Id>,
    /// Why a server still takes the old key, as the last look at it said.
    why: BTreeMap<Id, Words>,
    /// Why an SSH key of the computer before still opens a server, by the id of the key.
    login_why: BTreeMap<String, Words>,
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

/// The names of the servers that `key` opens.
fn opens(key: &ListedKey) -> impl Iterator<Item = &str> {
    key.used_on.iter().filter_map(|used| match used {
        UsedOn::Server { name, .. } => Some(name.as_str()),
        UsedOn::Host(_) | UsedOn::SameServer(_) | UsedOn::Rule(_) | UsedOn::AnyHost => None,
    })
}

/// The keys of the keychain that open a server, by their ids. Right after the recovery code each of them is a key of the computer before.
pub(crate) fn kept_logins(ws: &Ws) -> Vec<String> {
    listed(ws).into_iter().filter(|key| key.is_kept() && opens(key).next().is_some()).map(|key| key.id).collect()
}

/// The SSH keys of the computer before that still open a server.
fn old_logins(ws: &Ws) -> Vec<ListedKey> {
    let old = &ws.workspace.signing.logins;
    if old.is_empty() {
        return Vec::new();
    }
    listed(ws).into_iter().filter(|key| old.contains(&key.id) && opens(key).next().is_some()).collect()
}

/// Somebody signed in. After the recovery code the window asks whether this computer gets keys of its own. When no server takes orders and no key of the
/// keychain opens one, there is no question: the new key changes nothing for anybody.
pub(crate) fn after_sign_in(ws: &mut Ws) -> Next {
    match (signing_change::noted(&ws.dir), ws.workspace.signing.step) {
        (Noted::No, _) | (Noted::CameBack, Step::Waits) => {}
        (Noted::CameBack, Step::Settled | Step::Changed) => {
            let takes = |server: &&azworkspace_core::admin_model::Server| match server.orders {
                TakesOrders::Yes { .. } => true,
                TakesOrders::NotYet => false,
            };
            let servers = ws.workspace.servers.iter().filter(takes).map(|server| server.id.clone()).collect();
            let logins = kept_logins(ws);
            ws.workspace.signing.came_back(servers, logins);
        }
    }
    match ws.workspace.signing.step {
        Step::Settled | Step::Changed => Next::nothing(),
        Step::Waits => {
            let mut next = Next::save();
            if ws.workspace.signing.still.is_empty() && old_logins(ws).is_empty() {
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

/// The work that replaces the SSH keys of the computer before, once no server is asked about the signing key any more.
fn replaces(ws: &mut Ws) -> Vec<WsJob> {
    if !ws.ssh_ui.new_key.asked.is_empty() {
        return Vec::new();
    }
    let mut jobs = Vec::new();
    for key in old_logins(ws) {
        match start_replace(ws, &key.id) {
            Start::Job(job) => {
                ws.ssh_ui.new_key.login_why.remove(&key.id);
                jobs.push(*job);
            }
            Start::Held(words) => {
                // the new key is there already, and only the line of the old one is left: the page of the server takes it off
                let still_on = key.todo.iter().find_map(|todo| if let Todo::StillOn { name, .. } = todo { Some(name) } else { None });
                let words = still_on.map_or(words, |server| Words::new("azworkspace-rotate-older-first").arg("server", server));
                ws.ssh_ui.new_key.login_why.insert(key.id, words);
            }
            Start::AtWork | Start::NotHere => {}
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
            let mut jobs = asks(ws);
            jobs.extend(replaces(ws));
            for job in jobs {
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
            next.jobs.extend(replaces(ws));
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
            next.jobs = replaces(ws);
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

/// The SSH key `key` was not replaced.
pub(crate) fn login_stays(ws: &mut Ws, key: &str, why: &Words) {
    if ws.workspace.signing.logins.iter().any(|id| id == key) {
        ws.ssh_ui.new_key.login_why.insert(key.to_string(), why.clone());
    }
}

/// The SSH key `key` was replaced. `said` names the servers that still let it in, when there are any.
pub(crate) fn login_moved(ws: &mut Ws, key: &str, said: &Words) {
    if ws.workspace.signing.logins.iter().any(|id| id == key) {
        ws.ssh_ui.new_key.login_why.insert(key.to_string(), said.clone());
        if ws.workspace.signing.is_settled() {
            settled(ws);
        }
    }
}

/// Every server has the new signing key in the place of the old one. When no SSH key of the computer before opens a server either, it is over.
pub(crate) fn settled(ws: &mut Ws) {
    ws.ssh_ui.new_key.why.clear();
    if !old_logins(ws).is_empty() {
        return;
    }
    ws.workspace.signing.logins.clear();
    ws.ssh_ui.new_key.login_why.clear();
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

/// The names of the servers that `keys` open, each once.
fn servers_of(keys: &[ListedKey]) -> String {
    let names: BTreeSet<&str> = keys.iter().flat_map(opens).collect();
    names.into_iter().collect::<Vec<_>>().join(", ")
}

/// The names of the servers that the computer before can still use.
fn all_names(ws: &Ws) -> String {
    let logins = old_logins(ws);
    let takes = ws.workspace.signing.still.iter().filter_map(|id| ws.workspace.server(id)).map(|server| server.name.as_str());
    let names: BTreeSet<&str> = takes.chain(logins.iter().flat_map(opens)).collect();
    names.into_iter().collect::<Vec<_>>().join(", ")
}

/// The lines of the overview.
pub(crate) fn lines(ws: &Ws) -> Vec<Line> {
    let line = |id: &str, words| Line { id: id.to_string(), level: Level::Warn, source: String::new(), words, fix: None, place: Place::NewKey };
    let logins = old_logins(ws);
    let of_logins = (!logins.is_empty()).then(|| line("keys:logins", Words::new("azworkspace-new-key-logins-still").arg("servers", servers_of(&logins))));
    let words = match ws.workspace.signing.step {
        Step::Settled => return of_logins.into_iter().collect(),
        Step::Waits if ws.workspace.signing.still.is_empty() && logins.is_empty() => match &ws.ssh_ui.new_key.makes {
            Makes::Nothing | Makes::AtWork => return Vec::new(),
            Makes::Not(words) => words.clone(),
        },
        Step::Waits => Words::new("azworkspace-new-key-line"),
        Step::Changed => {
            let still = line("keys:signing", Words::new("azworkspace-new-key-still").arg("servers", names(ws)));
            return std::iter::once(still).chain(of_logins).collect();
        }
    };
    vec![line("keys:signing", words)]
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
    let logins = old_logins(ws);
    match (ws.workspace.signing.step, &ui.makes) {
        (Step::Settled, _) if logins.is_empty() => lines.push(controls(vec![close("azworkspace-close")])),
        (Step::Waits, Makes::AtWork) => {
            lines.push(plain(&t("azworkspace-busy-key")));
            lines.push(controls(vec![close("azworkspace-close")]));
        }
        (Step::Waits, makes @ (Makes::Nothing | Makes::Not(_))) => {
            lines.push(plain(&t("azworkspace-new-key-ask")));
            lines.push(plain(&t_args("azworkspace-new-key-servers", &[("servers", Arg::from(all_names(ws)))])));
            lines.extend(other_owner(ws));
            match makes {
                Makes::Not(words) => lines.push(plain(&say(words)).with_id("workspace-new-key-not")),
                Makes::Nothing | Makes::AtWork => {}
            }
            // the computer of before gives no order any more, also when somebody still works on it
            lines.push(controls(vec![close("azworkspace-step-later"), danger(app, "azworkspace-new-key-make", "workspace-new-key-make", act(NewKeyAct::Make))]));
        }
        (Step::Settled | Step::Changed, _) => {
            if !ws.workspace.signing.still.is_empty() {
                lines.push(plain(&t("azworkspace-new-key-open")));
            }
            for id in &ws.workspace.signing.still {
                let Some(server) = ws.workspace.server(id) else { continue };
                let words = match ui.why.get(id) {
                    _ if ui.asked.contains(id) => t("azworkspace-busy-server"),
                    Some(words) => say(words),
                    None => t("azworkspace-new-key-not-yet"),
                };
                lines.push(plain(&format!("{}: {words}", server.name)).with_id(format!("workspace-new-key-{id}")));
            }
            if !logins.is_empty() {
                lines.push(plain(&t("azworkspace-new-key-logins")));
            }
            for (number, key) in logins.iter().enumerate() {
                let words = match ui.login_why.get(&key.id) {
                    _ if ws.ssh_ui.replacing.contains(&key.id) => t("azworkspace-busy-rotate"),
                    Some(words) => say(words),
                    None => t("azworkspace-new-key-not-yet"),
                };
                lines.push(plain(&format!("{}: {words}", key.name)).with_id(format!("workspace-new-key-login-{number}")));
            }
            lines.extend(other_owner(ws));
            let mut buttons = vec![close("azworkspace-close")];
            let asks_more = ws.workspace.signing.still.iter().any(|id| !ui.asked.contains(id));
            if asks_more || logins.iter().any(|key| !ws.ssh_ui.replacing.contains(&key.id)) {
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

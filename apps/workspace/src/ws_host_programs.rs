//! The window as the host of the screen of the programs on a server (`ws_programs`, `ws_programs_ui`): what it hands the screen,
//! and what it does with what the screen asks. An install goes to a worker; its answers come back through [`apply`].

use std::collections::BTreeSet;

use azul::prelude::*;
use azworkspace_core::{admin_model::Server, installs::Program, server_orders::Port};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Effect},
    ws_host::{carry, facts, next_of, Pre},
    ws_jobs::{Next, WsJob},
    ws_nav::View,
    ws_orders::{before_programs, open_for, with_scripts, Then},
    ws_programs::{self, Answer, Out, ProgramsAct},
    ws_programs_ui,
};

impl Ws {
    /// Whether an install is on its way.
    #[cfg(test)]
    pub(crate) fn install_running(&self) -> bool {
        self.programs_ui.install_running()
    }
}

/// A sheet of the programs was closed, by whatever way: a run that ended is forgotten.
pub(crate) fn closed(ws: &mut Ws) {
    ws_programs::closed(&mut ws.programs_ui);
}

/// What the window does with what the screen asks only for itself, when a button was pressed: an install goes to a worker
/// that the window shows as running.
fn carry_pressed(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { busy, job } => work(ws, busy, WsJob::Programs(Box::new(job)), out),
        Out::Sync(network, change) => {
            if let Some(job) = crate::ws_host_networks::sync_job(ws, &network, change) {
                work(ws, "azworkspace-busy-network", job, out);
            }
        }
        Out::OpenNetworks(kind) => crate::ws_host_networks::open_networks(ws, kind),
        Out::Leave(left) => ws.leave(left),
    }
}

/// The same when an answer came back: the work that follows is counted by the one that handles the answer, so it is handed
/// on as it is.
fn carry_answered(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { job, .. } => out.push(Effect::Job(Box::new(WsJob::Programs(Box::new(job))))),
        Out::Sync(network, change) => out.extend(crate::ws_host_networks::sync_job(ws, &network, change).map(|job| Effect::Job(Box::new(job)))),
        Out::OpenNetworks(kind) => crate::ws_host_networks::open_networks(ws, kind),
        Out::Leave(left) => ws.leave(left),
    }
}

/// What the buttons of the programs do. A server gets its first program only after it was locked down.
pub(crate) fn reduce(ws: &mut Ws, act: ProgramsAct, out: &mut Vec<Effect>) {
    let (server, is_new) = {
        let is_new = |server: &str, programs: &[Program]| !programs.iter().any(|program| ws.workspace.has_program(server, *program));
        match &act {
            // the sheet of the lock down would stand over the steps of the install that runs
            ProgramsAct::Install { .. } | ProgramsAct::InstallMany { .. } if ws.programs_ui.install_running() => return start(ws, act, out),
            ProgramsAct::Install { server, program } => (server.clone(), is_new(server, &[*program])),
            ProgramsAct::InstallMany { server, programs, .. } => (server.clone(), is_new(server, programs)),
            ProgramsAct::Show | ProgramsAct::Done | ProgramsAct::OpenNetworks => return start(ws, act, out),
        }
    };
    if is_new {
        before_programs(ws, server, act, out);
    } else {
        with_scripts(ws, &server, Then::Programs(act), out);
    }
}

/// The same for a server that is locked down and takes scripts.
pub(crate) fn start(ws: &mut Ws, act: ProgramsAct, out: &mut Vec<Effect>) {
    let pre = Pre::of(ws);
    let cmds = {
        let f = facts!(ws, pre, ws.view() == View::Servers);
        ws_programs::update(&mut ws.programs_ui, &mut ws.workspace, &f, act)
    };
    carry(ws, cmds, Sheet::Programs, carry_pressed, out);
}

/// The server and the ports of a program that was just installed.
fn to_open(answer: &Answer) -> Option<(String, BTreeSet<Port>)> {
    match answer {
        Answer::Ended { plan, result: Ok(installed), .. } => Some((plan.server.clone(), installed.reached_by.ports())),
        Answer::Ended { result: Err(_), .. } | Answer::Step { .. } => None,
    }
}

/// Puts an answer into the window.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    ws.look_keys();
    let ports = to_open(&answer);
    let pre = Pre::of(ws);
    let cmds = {
        let f = facts!(ws, pre, ws.view() == View::Servers);
        ws_programs::apply(&mut ws.programs_ui, &mut ws.workspace, &f, answer)
    };
    let mut out = Vec::new();
    carry(ws, cmds, Sheet::Programs, carry_answered, &mut out);
    let mut next = next_of(out);
    // a server that was locked down before keeps the visitors of the new program out until then
    next.jobs.extend(ports.and_then(|(server, ports)| open_for(ws, &server, ports)));
    next
}

/// The card of the programs on the open server.
pub(crate) fn card_of(ws: &Ws, app: &RefAny, server: &Server) -> Dom {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Servers);
    ws_programs_ui::card_of(&ws.programs_ui, &ws.workspace, &f, app, server, ws.fleet_ui.bare.contains(&server.id))
}

/// The install on `server`, on a page of a flow.
pub(crate) fn steps_of(ws: &Ws, app: &RefAny, server: &str) -> Vec<Dom> {
    ws_programs_ui::steps_on_page(&ws.programs_ui, &ws.workspace, app, server)
}

/// The title (a key) and the content of the sheet of an install.
pub(crate) fn sheet(ws: &Ws, app: &RefAny) -> (&'static str, Dom) {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Servers);
    ws_programs_ui::sheet(&ws.programs_ui, &ws.workspace, &f, app)
}

#[cfg(test)]
#[path = "ws_host_programs_test.rs"]
mod ws_host_programs_test;

#[cfg(test)]
#[path = "ws_host_programs_ui_test.rs"]
mod ws_host_programs_ui_test;

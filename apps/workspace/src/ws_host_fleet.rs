//! The window as the host of the updates of the servers (`ws_fleet`, `ws_fleet_ui`): what it hands the screen, and what it
//! does with what the screen asks.

use azul::prelude::*;
use azworkspace_core::admin_model::KeyOpens;

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Effect},
    ws_fleet::{self, Answer, FleetAct, FleetSheet, Out},
    ws_fleet_ui,
    ws_host::{carry, facts, next_of, Pre},
    ws_jobs::{Next, WsJob},
    ws_lines::Line,
    ws_mesh::MeshAct,
    ws_nav::{Section, View},
    ws_orders::{opens_noted, with_scripts, Then},
    Manager,
};

/// Shows the Servers view of the updates.
pub(crate) fn open(ws: &mut Ws) {
    open_view(ws, View::Fleet);
}

/// Shows a view of the updates: the servers, the apps of this computer, or their channel.
pub(crate) fn open_view(ws: &mut Ws, view: View) {
    ws.open_view(Section::Updates, view);
}

fn carry_pressed(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { busy, job } => work(ws, busy, WsJob::Fleet(Box::new(job)), out),
        other => carry_answered(ws, other, out),
    }
}

/// The same when an answer came back: the work that follows is counted by the one that handles the answer.
fn carry_answered(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { job, .. } => out.push(Effect::Job(Box::new(WsJob::Fleet(Box::new(job))))),
        Out::PickFolder => out.push(Effect::PickFolder),
        Out::OpenApps => open_view(ws, View::Apps),
        Out::Machine(machine) => crate::ws_host_mesh::reduce(ws, MeshAct::Update(machine), out),
    }
}

/// What the buttons do.
pub(crate) fn reduce(ws: &mut Ws, act: FleetAct, out: &mut Vec<Effect>) {
    // the server that is being ended leaves the workspace when its provider answers
    if ws.vm.ending.is_some() && matches!(act, FleetAct::Update(_) | FleetAct::UpdateThese { .. } | FleetAct::Back(_) | FleetAct::Adopt(_) | FleetAct::Publish(_)) {
        ws.notice = Some(azworkspace_core::words::Words::new("azworkspace-busy"));
        return;
    }
    // the look reads the folder of azproxy with a script
    if let FleetAct::Adopt(server) = &act {
        match opens_noted(ws, server) {
            KeyOpens::OnlyOrders | KeyOpens::ShellForAScript => {
                with_scripts(ws, server, Then::Adopt, out);
                return;
            }
            KeyOpens::Shell => {}
        }
    }
    let pre = Pre::of(ws);
    let shown = ws.view() == View::Fleet;
    let cmds = {
        let f = facts!(ws, pre, shown);
        let sheet = match &ws.sheet {
            Sheet::Fleet(sheet) => Some(sheet),
            _ => None,
        };
        ws_fleet::update(&mut ws.fleet_ui, &mut ws.workspace, &f, &ws.mesh_ui.machines, sheet, act)
    };
    carry(ws, cmds, Sheet::Fleet, carry_pressed, out);
}

/// The work for azproxy when `server` leaves the workspace. It is asked for before the server is gone from the lists.
pub(crate) fn forget_job(ws: &Ws, server: &str) -> Option<WsJob> {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, false);
    ws_fleet::forget(&ws.workspace, &f, server).map(|job| WsJob::Fleet(Box::new(job)))
}

/// The look for what a server runs already: the sign-in worked, and no program of it is known. It is a script, so a server that takes only orders from this
/// computer is not asked, and its card says that nobody looked. The button on it asks after the key opens a shell again.
pub(crate) fn find_job(ws: &Ws, server: &str) -> Option<WsJob> {
    match opens_noted(ws, server) {
        KeyOpens::OnlyOrders | KeyOpens::ShellForAScript => return None,
        KeyOpens::Shell => {}
    }
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, false);
    ws_fleet::find(&ws.workspace, &f, server).map(|job| WsJob::Fleet(Box::new(job)))
}

/// Puts an answer into the window.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let pre = Pre::of(ws);
    let cmds = {
        let f = facts!(ws, pre, ws.view() == View::Fleet);
        ws_fleet::apply(&mut ws.fleet_ui, &mut ws.workspace, &f, answer)
    };
    let mut out = Vec::new();
    carry(ws, cmds, Sheet::Fleet, carry_answered, &mut out);
    let mut next = next_of(out);
    next.jobs.extend(crate::ws_host_connect::servers_moved(ws).jobs);
    next
}

/// A machine of azci was updated, or was not: the next one of "Update all" follows.
pub(crate) fn machine_done(ws: &mut Ws, worked: bool, out: &mut Vec<Effect>) {
    if let Some(cmd) = ws_fleet::machine_done(&mut ws.fleet_ui, worked) {
        carry(ws, vec![cmd], Sheet::Fleet, carry_answered, out);
    }
}

/// What the timer does by itself.
pub(crate) fn due(ws: &Ws, now: u64) -> Option<FleetAct> {
    // the timer opens no keyring: without the keys of the servers every look would only say that they do not answer
    if ws.servers_wait_for_keys() {
        return None;
    }
    let mut pre = Pre::of(ws);
    pre.now = now;
    let f = facts!(ws, pre, ws.view() == View::Fleet);
    ws_fleet::due(&ws.fleet_ui, &ws.workspace, &f).filter(|act| crate::ws_rights::by_itself(ws, &crate::ws_actions::Act::Fleet(act.clone())))
}

/// The lines of the servers that run an older program.
pub(crate) fn lines(ws: &Ws) -> Vec<Line> {
    ws_fleet::lines(&ws.fleet_ui, &ws.workspace)
}

/// The page.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, true);
    ws_fleet_ui::page(&ws.fleet_ui, &ws.mesh_ui, &ws.workspace, &f, app)
}

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &FleetSheet) -> (&'static str, Dom) {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Fleet);
    ws_fleet_ui::sheet(&ws.workspace, &f, app, sheet)
}

/// The answer of the folder dialog.
pub(crate) extern "C" fn on_folder(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let picked = azul::dialog::FileOpenResult::downcast(result).into_option().and_then(|picked| picked.path.into_option());
    match picked {
        Some(path) => crate::ws_actions::run(&mut data, &mut info, crate::ws_actions::Act::Fleet(FleetAct::Import(path.inner.as_str().to_string()))),
        None => Update::DoNothing,
    }
}

#[cfg(test)]
#[path = "ws_host_fleet_test.rs"]
mod ws_host_fleet_test;

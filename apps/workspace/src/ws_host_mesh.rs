//! The window as the host of the mesh screen (`ws_mesh`, `ws_mesh_ui`): what it hands the screen, and what it does with what
//! the screen asks. A call to the mesh goes to a worker; its answer comes back through [`apply`].

use azul::prelude::*;
use azworkspace_core::words::Words;

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Effect},
    ws_host::{carry, facts, next_of, Pre},
    ws_jobs::{Next, WsJob},
    ws_lines::Line,
    ws_mesh::{self, Answer, MeshAct, MeshSheet, Out},
    ws_mesh_ui,
    ws_nav::View,
};

/// What the window does with what the screen asks only for itself: a call goes to a worker.
fn carry_out(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { busy, job } => work(ws, busy, WsJob::Mesh(Box::new(job)), out),
    }
}

/// The pages that show what each machine of the network follows.
fn on_show(ws: &Ws) -> bool {
    matches!(ws.view(), View::Runners | View::Agents)
}

/// The look that runs by itself, every quarter of a minute while the window runs. A sample run never looks by itself, nor
/// while a job runs or the first setup is open; the mesh does not wait for the keys of the servers.
pub(crate) fn due(ws: &Ws, now: u64) -> Option<MeshAct> {
    let mut pre = Pre::of(ws);
    pre.now = now;
    pre.calm = ws.services.sample_dns.is_none() && ws.running == 0 && ws.flows.shown().is_none() && !ws.login.shown();
    let f = facts!(ws, pre, on_show(ws));
    ws_mesh::due(&ws.mesh_ui, &ws.workspace, &f)
}

/// The lines of the mesh: a request that waits, a machine that does not answer.
pub(crate) fn lines(ws: &Ws) -> Vec<Line> {
    ws_mesh::lines(&ws.mesh_ui)
}

/// Puts a server that answered on the local network into the form that adds one. The name of the person stays when there is one.
fn take_found(ws: &mut Ws, index: usize) {
    let Some(found) = ws.mesh_ui.found.as_ref().and_then(|list| list.get(index)).cloned() else { return };
    let typed = ws.drafts.server_name.trim();
    if typed.is_empty() || ws.mesh_ui.taken_name.as_deref() == Some(typed) {
        ws.mesh_ui.taken_name = Some(found.name.clone());
        ws.drafts.server_name = found.name;
    }
    ws.drafts.server_host = found.address;
    ws.drafts.server_port = found.ssh_port.to_string();
}

/// What the buttons of the mesh do.
pub(crate) fn reduce(ws: &mut Ws, act: MeshAct, out: &mut Vec<Effect>) {
    if let MeshAct::Take(index) = act {
        take_found(ws, index);
        return;
    }
    let pre = Pre::of(ws);
    let shown = on_show(ws);
    let cmds = {
        let f = facts!(ws, pre, shown);
        ws_mesh::update(&mut ws.mesh_ui, &mut ws.workspace, &f, act)
    };
    carry(ws, cmds, Sheet::Mesh, carry_out, out);
}

/// Puts an answer into the window: the words for the person, the lists, the notices for the system.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let pre = Pre::of(ws);
    let shown = on_show(ws);
    let updated = matches!(answer.what, ws_mesh::What::Updated(_)).then_some(answer.result.is_ok());
    let saved = match (&answer.what, &answer.result) {
        (ws_mesh::What::RulesSaved(_, draft), Ok(())) => Some(draft.clone()),
        _ => None,
    };
    let cmds = {
        let f = facts!(ws, pre, shown);
        let sheet = match &ws.sheet {
            Sheet::Mesh(sheet) => Some(sheet),
            _ => None,
        };
        ws_mesh::apply(&mut ws.mesh_ui, &ws.workspace, &f, sheet, answer)
    };
    let mut out = Vec::new();
    carry(ws, cmds, Sheet::Mesh, carry_out, &mut out);
    if let Some(name) = ws.mesh_ui.rules.as_ref().and_then(|held| crate::ws_runners::settle(&mut ws.runners_ui, held, saved.as_deref())) {
        ws.notice = Some(Words::new("azworkspace-runner-overtaken").arg("name", name));
    }
    if let Some(worked) = updated {
        crate::ws_host_fleet::machine_done(ws, worked, &mut out);
    }
    next_of(out)
}

/// The switch that says whether a request to join is told as a notification of the system.
pub(crate) fn notify_switch(ws: &Ws, app: &RefAny) -> Dom {
    ws_mesh_ui::notify_switch(&ws.workspace, app)
}

/// The title (a key) and the content of a sheet of the mesh.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &MeshSheet) -> (&'static str, Dom) {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Runners);
    ws_mesh_ui::sheet(&ws.mesh_ui, &ws.workspace, &f, app, sheet)
}

#[cfg(test)]
#[path = "ws_host_mesh_test.rs"]
mod ws_host_mesh_test;

#[cfg(test)]
#[path = "ws_host_mesh_ui_test.rs"]
mod ws_host_mesh_ui_test;

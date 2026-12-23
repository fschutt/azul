//! The window as the host of "Connect" (`ws_connect`, `ws_connect_ui`): it gives each step its world (the web, DNS, the
//! keychain of jobs, port 80 of the servers, azproxy) and starts it on a worker; an answer comes back through [`apply`].

use std::sync::Arc;

use azul::prelude::*;
use azworkspace_core::{connect::ConnectBackend, words::Words};

use crate::{
    ws_connect_real::AzproxyConnect,
    ws::{Sheet, Ws},
    ws_actions::{work, Effect},
    ws_connect::{self, Answer, ConnectAct, ConnectSheet, Doing, Job, Out, World},
    ws_connect_ui,
    ws_fleet::FleetAct,
    ws_host::{carry, facts, next_of, Pre},
    ws_jobs::{Next, WsJob},
    ws_nav::View,
};

/// The world of a step, from the services of the window. The keychain is the one of jobs: none in a sample run. The real
/// azproxy gets the keyring of its own keys (`io.azlin.azproxy`, shared with its command line); it is only read when the job
/// runs.
fn world(ws: &Ws) -> World {
    let keyring = ws.services.keyring_for_jobs();
    let held = ws.services.backends.connect.clone();
    let backend: Arc<dyn ConnectBackend> = if held.is_sample() {
        held
    } else {
        let ssh = Arc::new(crate::ws_keyssh::KeySsh::new(keyring.clone()));
        Arc::new(AzproxyConnect::of_this_computer().with_keyring(ws.services.owner_keyring_for_jobs()).with_ssh(ssh))
    };
    World { http: ws.services.http.clone(), dns: ws.services.connect_dns.clone(), keyring, reach: ws.services.reach.clone(), backend, fleet: ws.services.backends.fleet.clone(), signer: ws.services.signer.clone(), limits: ws.limits.clone() }
}

/// A sheet of "Connect" was closed: the token and the flow are forgotten.
pub(crate) fn closed(ws: &mut Ws) {
    ws.connect_ui.forget();
}

fn carry_out(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { busy, work: what } => {
            let job = Job { work: what, world: world(ws), flow: ws.connect_ui.flow };
            work(ws, busy, WsJob::PageConnect(Box::new(job)), out);
        }
        Out::OpenUrl(url) => out.push(Effect::OpenUrl(url)),
        // the updates of the servers are the ones of the page Updates: one at a time, with their way back, wherever they were started
        Out::Update { group, proxies } => {
            crate::ws_host_fleet::reduce(ws, FleetAct::UpdateThese { group: group.clone(), proxies: proxies.clone() }, out);
            // when nothing runs now, it said itself why not
            if let Some(run) = ws.fleet_ui.run.as_ref().filter(|run| run.running) {
                // one that another button started may be about other servers
                if run.updates(&proxies) {
                    ws.connect_ui.doing = Doing::Updating { group, steps: run.steps.clone() };
                } else {
                    ws.notice = Some(Words::new("azworkspace-busy"));
                }
            }
        }
        Out::OpenUpdates => crate::ws_host_fleet::open(ws),
    }
}

/// The updates of the servers moved on: an open sheet of "Connect" that waits for one shows its steps, and goes on after it.
pub(crate) fn servers_moved(ws: &mut Ws) -> Next {
    let cmds = ws_connect::servers_moved(&mut ws.connect_ui, &ws.workspace, ws.fleet_ui.run.as_ref());
    let mut out = Vec::new();
    carry(ws, cmds, Sheet::PageConnect, carry_out, &mut out);
    next_of(out)
}

/// What the buttons of "Connect" do.
pub(crate) fn reduce(ws: &mut Ws, act: ConnectAct, out: &mut Vec<Effect>) {
    let pre = Pre::of(ws);
    let shown = ws.view() == View::Pages;
    let cmds = {
        let f = facts!(ws, pre, shown);
        let sheet = match &ws.sheet {
            Sheet::PageConnect(sheet) => Some(sheet),
            _ => None,
        };
        ws_connect::update(&mut ws.connect_ui, &ws.workspace, &f, sheet, act)
    };
    carry(ws, cmds, Sheet::PageConnect, carry_out, out);
}

/// Puts an answer into the window and starts the next step. Nothing follows the answer of a flow that was closed or started again: only
/// what was not done is told, and what a page card asked for is kept.
pub(crate) fn apply(ws: &mut Ws, flow: u64, answer: Answer) -> Next {
    if answer.touched_keychain() {
        crate::ws_cloudflare::saved_tokens_changed(ws);
    }
    if flow != ws.connect_ui.flow {
        match answer {
            Answer::Looked { page, result: Ok(kinds) } => {
                ws.connect_ui.kinds.insert(page, kinds);
            }
            other => {
                if let Some(words) = other.not_done() {
                    ws.tell_apart(words);
                }
            }
        }
        return Next::nothing();
    }
    let pre = Pre::of(ws);
    let cmds = {
        let f = facts!(ws, pre, false);
        ws_connect::apply(&mut ws.connect_ui, &mut ws.workspace, &f, answer)
    };
    let mut out = Vec::new();
    carry(ws, cmds, Sheet::PageConnect, carry_out, &mut out);
    next_of(out)
}

/// The timer: DNS is asked again when its second came.
pub(crate) fn due(ws: &Ws, now: u64) -> Option<ConnectAct> {
    let mut pre = Pre::of(ws);
    pre.now = now;
    let f = facts!(ws, pre, ws.view() == View::Pages);
    ws_connect::due(&ws.connect_ui, &f)
}

/// The title (a key) and the content of a sheet of "Connect".
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &ConnectSheet) -> (&'static str, Dom) {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Pages);
    ws_connect_ui::sheet(&ws.connect_ui, &ws.workspace, &f, app, sheet)
}

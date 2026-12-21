//! The window as the host of the screens of one site (`ws_site`) and of the advanced part of the databases (`ws_advdb`).

use azul::prelude::*;

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Effect},
    ws_host::{carry, facts, next_of, Pre},
    ws_jobs::{Next, WsJob},
    ws_nav::View,
    ws_site::{self, Answer, Out, SiteAct},
    Manager,
};

const VIEWS: [View; 3] = [View::SiteMonitor, View::SiteVersions, View::SiteHealth];

fn carry_out(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { busy, job } => work(ws, busy, WsJob::Site(Box::new(job)), out),
    }
}

pub(crate) fn reduce(ws: &mut Ws, act: SiteAct, out: &mut Vec<Effect>) {
    let pre = Pre::of(ws);
    let cmds = {
        let f = facts!(ws, pre, true);
        ws_site::update(&mut ws.site_ui, &ws.workspace, &f, act)
    };
    carry(ws, cmds, |()| Sheet::None, carry_out, out);
}

pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let cmds = ws_site::apply(&mut ws.site_ui, &ws.workspace, answer);
    let mut out = Vec::new();
    carry(ws, cmds, |()| Sheet::None, carry_out, &mut out);
    next_of(out)
}

/// The look that runs by itself while one of the screens is open.
pub(crate) fn due(ws: &Ws, now: u64) -> bool {
    let mut pre = Pre::of(ws);
    pre.now = now;
    let shown = VIEWS.contains(&ws.view());
    let f = facts!(ws, pre, shown);
    shown && ws_site::due(&ws.site_ui, &ws.workspace, &f)
}

pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, true);
    crate::ws_site_ui::page(&ws.site_ui, &ws.workspace, &f, app, ws.view(), ws.width)
}

/// The advanced part of the Databases page.
pub(crate) fn advanced(ws: &Ws, app: &RefAny) -> Option<Dom> {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, true);
    crate::ws_advdb_ui::part(&ws.site_ui, &ws.workspace, &f, app)
}

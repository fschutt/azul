//! The window as the host of "New site" (`ws_newsite`, `ws_newsite_ui`).

use azul::prelude::*;

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Effect},
    ws_host::{carry, facts, next_of, Pre},
    ws_jobs::{Next, WsJob},
    ws_nav::View,
    ws_newsite::{self, Answer, NewAct, NewSheet, Out, Work},
    ws_newsite_ui,
};

fn from_here(ws: &Ws, job: ws_newsite::Job) -> WsJob {
    WsJob::NewSite(Box::new(Work { home: ws.home.clone(), job }))
}

fn carry_pressed(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { busy, job } => {
            let job = from_here(ws, job);
            work(ws, busy, job, out);
        },
        Out::Connect(page) => crate::ws_host_connect::reduce(ws, crate::ws_connect::ConnectAct::Open { page }, out),
        other @ (Out::Look | Out::Show(_) | Out::From { .. }) => carry_answered(ws, other, out),
    }
}

/// The same when an answer came back: the work that follows is counted by the one that handles the answer.
fn carry_answered(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { job, .. } => out.push(Effect::Job(Box::new(from_here(ws, job)))),
        Out::Show(id) => ws.pages_ui.page = Some(id),
        // only a button opens that sheet
        Out::Connect(_) => {}
        Out::From { page, folder } => crate::ws_host_deploy::made_from(ws, page, folder),
        Out::Look => {
            if let Some(job) = crate::ws_deploy::look_job(&ws.workspace, &ws.services.backends) {
                out.push(Effect::Job(Box::new(WsJob::Pages(Box::new(job)))));
            }
        }
    }
}

/// What the buttons do.
pub(crate) fn reduce(ws: &mut Ws, act: NewAct, out: &mut Vec<Effect>) {
    let pre = Pre::of(ws);
    let open = match &ws.sheet {
        Sheet::NewSite(sheet) => Some(sheet.clone()),
        _ => None,
    };
    let cmds = {
        let f = facts!(ws, pre, ws.view() == View::Pages);
        ws_newsite::update(&mut ws.newsite_ui, &ws.workspace, &f, open.as_ref(), act)
    };
    carry(ws, cmds, Sheet::NewSite, carry_pressed, out);
}

/// Puts an answer into the window.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    ws.look_keys();
    let pre = Pre::of(ws);
    let cmds = {
        let f = facts!(ws, pre, ws.view() == View::Pages);
        ws_newsite::apply(&mut ws.newsite_ui, &mut ws.workspace, &f, answer)
    };
    let mut out = Vec::new();
    carry(ws, cmds, Sheet::NewSite, carry_answered, &mut out);
    next_of(out)
}

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &NewSheet) -> (&'static str, Dom) {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Pages);
    ws_newsite_ui::sheet(&ws.newsite_ui, &ws.workspace, &f, app, sheet)
}

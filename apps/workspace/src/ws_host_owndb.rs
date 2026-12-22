//! The window as the host of "On my servers" (`ws_owndb`, `ws_owndb_ui`).

use azul::prelude::*;

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Effect},
    ws_host::{carry, facts, next_of, Pre},
    ws_jobs::{Next, WsJob},
    ws_nav::View,
    ws_owndb::{self, Answer, Out, OwnDbAct, OwnDbSheet},
    ws_owndb_ui,
};

fn carry_pressed(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { busy, job } => work(ws, busy, WsJob::OwnDb(job), out),
    }
}

/// The work that follows an answer is counted by the one that handles the answer.
fn carry_answered(_ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { job, .. } => out.push(Effect::Job(Box::new(WsJob::OwnDb(job)))),
    }
}

pub(crate) fn reduce(ws: &mut Ws, act: OwnDbAct, out: &mut Vec<Effect>) {
    let pre = Pre::of(ws);
    let cmds = {
        let f = facts!(ws, pre, ws.view() == View::Databases);
        let sheet = match &ws.sheet {
            Sheet::OwnDb(sheet) => Some(sheet),
            _ => None,
        };
        ws_owndb::update(&mut ws.owndb_ui, &ws.workspace, &f, sheet, act)
    };
    carry(ws, cmds, Sheet::OwnDb, carry_pressed, out);
}

pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let pre = Pre::of(ws);
    // An end does not push away a sheet of another screen: its row on the page says it.
    let open = !matches!(ws.sheet, Sheet::None);
    let cmds = {
        let f = facts!(ws, pre, ws.view() == View::Databases);
        ws_owndb::apply(&mut ws.owndb_ui, &f, open, answer)
    };
    let mut out = Vec::new();
    carry(ws, cmds, Sheet::OwnDb, carry_answered, &mut out);
    next_of(out)
}

/// Whether the servers are to be asked for the first time.
pub(crate) fn due(ws: &Ws) -> bool {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Databases);
    ws_owndb::due(&ws.owndb_ui, &ws.workspace, &f)
}

/// The part of the Databases page.
pub(crate) fn part(ws: &Ws, app: &RefAny) -> Option<(Dom, bool)> {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, true);
    ws_owndb_ui::part(&ws.owndb_ui, &ws.workspace, &f, app).map(|part| (part, !ws.owndb_ui.rows().is_empty()))
}

pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &OwnDbSheet) -> (&'static str, Dom) {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Databases);
    ws_owndb_ui::sheet(&ws.owndb_ui, &ws.workspace, &f, app, sheet)
}

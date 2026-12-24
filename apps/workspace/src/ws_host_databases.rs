//! The window as the host of the databases screen (`ws_databases`, `ws_databases_ui`): what it hands the screen, and
//! what it does with what the screen asks. Relay backend calls go to a worker; their answers return via [`apply`].

use azul::prelude::*;

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Effect},
    ws_databases::{self, Answer, DatabaseSheet, DatabasesAct, Out},
    ws_databases_ui,
    ws_host::{carry, facts, next_of, Pre},
    ws_jobs::{Next, WsJob},
    ws_nav::View,
    Manager,
};

/// Wipes any staged secret value when a databases sheet is closed by any path.
#[allow(dead_code)]
pub(crate) fn closed(ws: &mut Ws) {
    ws.databases_ui.clear_secret();
}

fn carry_out(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { busy, job } => work(ws, busy, WsJob::Databases(Box::new(job)), out),
    }
}

/// Whether the open form names a page that was not asked yet for the access it needs.
pub(crate) fn asks_the_page(ws: &Ws) -> bool {
    matches!(ws.sheet, Sheet::Databases(DatabaseSheet::Add | DatabaseSheet::Bind { .. })) && ws.databases_ui.has_question()
}

/// What the buttons of the databases do.
pub(crate) fn reduce(ws: &mut Ws, act: DatabasesAct, out: &mut Vec<Effect>) {
    let pre = Pre::of(ws);
    let shown = ws.view() == View::Databases;
    let before = ws.workspace.databases.list.len();
    let cmds = {
        let f = facts!(ws, pre, shown);
        let sheet = match &ws.sheet {
            Sheet::Databases(sheet) => Some(sheet),
            _ => None,
        };
        ws_databases::update(&mut ws.databases_ui, &mut ws.workspace, &f, sheet, act)
    };
    carry(ws, cmds, Sheet::Databases, carry_out, out);
    if ws.workspace.databases.list.len() > before {
        crate::ws_db_vendors::arrived(ws);
    }
}

/// Applies the answer of a relay backend job into the window state.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let pre = Pre::of(ws);
    let cmds = {
        let f = facts!(ws, pre, ws.view() == View::Databases);
        ws_databases::apply(&mut ws.databases_ui, &mut ws.workspace, &f, answer)
    };
    let mut out = Vec::new();
    carry(ws, cmds, Sheet::Databases, carry_out, &mut out);
    next_of(out)
}

/// The Databases page.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Databases);
    ws_databases_ui::page(&ws.databases_ui, &ws.workspace, &f, app, crate::ws_host_site::advanced(ws, app))
}

/// The title (a key) and the content of a sheet of the databases.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &DatabaseSheet) -> (&'static str, Dom) {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Databases);
    ws_databases_ui::sheet(&ws.databases_ui, &ws.workspace, &f, app, sheet)
}

#[cfg(test)]
#[path = "ws_host_databases_test.rs"]
mod ws_host_databases_test;

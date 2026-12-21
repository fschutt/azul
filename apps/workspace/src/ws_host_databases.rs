//! The window as the host of the databases screen (`ws_databases`, `ws_databases_ui`): what it hands the screen, and
//! what it does with what the screen asks.

use azul::prelude::*;

use crate::{
    ws::{Sheet, Ws},
    ws_actions::Effect,
    ws_databases::{self, DatabaseSheet, DatabasesAct},
    ws_databases_ui,
    ws_host::{carry, facts, Pre},
    ws_nav::View,
    Manager,
};

/// What the buttons of the databases do.
pub(crate) fn reduce(ws: &mut Ws, act: DatabasesAct, out: &mut Vec<Effect>) {
    let pre = Pre::of(ws);
    let shown = ws.view() == View::Databases;
    let cmds = {
        let f = facts!(ws, pre, shown);
        let sheet = match &ws.sheet {
            Sheet::Databases(sheet) => Some(sheet),
            _ => None,
        };
        ws_databases::update(&mut ws.databases_ui, &mut ws.workspace, &f, sheet, act)
    };
    carry(ws, cmds, Sheet::Databases, |_ws, never, _out| match never {}, out);
}

/// The Databases page.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Databases);
    ws_databases_ui::page(&ws.workspace, &f, app)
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

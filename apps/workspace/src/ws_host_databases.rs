//! The window as the host of the databases screen (`ws_databases`, `ws_databases_ui`): what it hands the screen, and
//! what it does with what the screen asks. Relay backend calls go to a worker; their answers return via [`apply`].

use azul::prelude::*;

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Effect},
    ws_databases::{self, Answer, DatabaseField, DatabaseSheet, DatabasesAct, Out},
    ws_databases_ui,
    ws_host::{carry, facts, next_of, Pre},
    ws_jobs::{Next, WsJob},
    ws_nav::View,
    Manager,
};

/// A sheet of the databases was closed, by whatever way: the password is wiped.
pub(crate) fn closed(ws: &mut Ws) {
    ws.databases_ui.closed();
}

fn carry_out(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { busy, job } => work(ws, busy, WsJob::Databases(Box::new(job)), out),
        Out::PickCa => out.push(Effect::PickCa),
    }
}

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
    carry(ws, cmds, Sheet::Databases, carry_out, out);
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
    ws_databases_ui::page(&ws.databases_ui, &ws.workspace, &f, app)
}

/// The answer of the file dialog: the certificate of the authority of a database.
pub(crate) extern "C" fn on_ca(mut data: RefAny, _info: CallbackInfo, result: RefAny) -> Update {
    let picked = azul::dialog::FileOpenResult::downcast(result).into_option().and_then(|picked| picked.path.into_option());
    let (Some(path), Some(mut m)) = (picked, data.downcast_mut::<Manager>()) else { return Update::DoNothing };
    m.ws.databases_ui.drafts.set(DatabaseField::CaFile, path.as_str());
    Update::RefreshDom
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

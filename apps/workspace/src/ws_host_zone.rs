//! The window as the host of "Advanced" of a domain (`ws_zone`, `ws_zone_ui`): it gives a job the web and the keychain and puts the
//! answers back.

use azul::prelude::*;

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Effect},
    ws_host::{carry, next_of},
    ws_jobs::{Next, WsJob},
    ws_zone::{self, Answer, Job, Out, World, ZoneAct, ZoneSheet},
    ws_zone_ui,
};

/// The world of a job. The keyring is the one of the window: a sample run has its own, in memory.
fn world(ws: &Ws) -> World {
    World { http: ws.services.http.clone(), keyring: ws.services.keyring.clone(), limits: ws.limits.clone() }
}

fn carry_out(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { busy, work: what } => {
            let job = Job { work: what, world: world(ws), flow: ws.zone_ui.flow };
            work(ws, busy, WsJob::Zone(Box::new(job)), out);
        }
    }
}

/// The sheet of this screen that is open.
fn sheet_of(ws: &Ws) -> Option<ZoneSheet> {
    match &ws.sheet {
        Sheet::Zone(sheet) => Some(sheet.clone()),
        _ => None,
    }
}

/// What the buttons of the part do.
pub(crate) fn reduce(ws: &mut Ws, act: ZoneAct, out: &mut Vec<Effect>) {
    let sheet = sheet_of(ws);
    let cmds = ws_zone::update(&mut ws.zone_ui, sheet.as_ref(), act);
    carry(ws, cmds, Sheet::Zone, carry_out, out);
}

/// Puts an answer into the window. The answer of a part that was closed goes nowhere: only what was not done is told.
pub(crate) fn apply(ws: &mut Ws, flow: u64, answer: Answer) -> Next {
    if answer.touched_keychain() {
        crate::ws_cloudflare::saved_tokens_changed(ws);
    }
    if flow != ws.zone_ui.flow {
        if let Some(words) = answer.not_done() {
            ws.tell_apart(words);
        }
        return Next::nothing();
    }
    let sheet = sheet_of(ws);
    let cmds = ws_zone::apply(&mut ws.zone_ui, sheet.as_ref(), answer);
    let mut out = Vec::new();
    carry(ws, cmds, Sheet::Zone, carry_out, &mut out);
    next_of(out)
}

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &ZoneSheet) -> (&'static str, Dom) {
    ws_zone_ui::sheet(&ws.zone_ui, &ws.workspace, ws.notice.as_ref(), app, sheet)
}

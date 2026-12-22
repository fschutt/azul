//! The window as the host of the Time screen of the runners ([`crate::ws_times`], [`crate::ws_times_ui`]).

use azul::prelude::*;

use crate::{
    ws::{Sheet, Ws},
    ws_actions::Effect,
    ws_host::{carry, facts, Pre},
    ws_jobs::{Next, WsJob},
    ws_nav::View,
    ws_times::{self, Answer, Out, TimesAct},
    Manager,
};

fn carry_out(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { busy, job } => crate::ws_actions::work(ws, busy, WsJob::Times(Box::new(job)), out),
    }
}

pub(crate) fn reduce(ws: &mut Ws, act: TimesAct, out: &mut Vec<Effect>) {
    match act {
        TimesAct::Export => {
            ws.monitor.export = ws.times_ui.export();
            return;
        }
        // The file that is shown is the one of the time before.
        TimesAct::Range(_) => ws.monitor.export = None,
        TimesAct::Look => {}
    }
    let pre = Pre::of(ws);
    let cmds = {
        let f = facts!(ws, pre, true);
        ws_times::update(&mut ws.times_ui, &f, act)
    };
    carry(ws, cmds, |()| Sheet::None, carry_out, out);
}

pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    ws_times::apply(&mut ws.times_ui, answer);
    Next::default()
}

/// Whether the timer asks: the screen is open and its numbers are old.
pub(crate) fn due(ws: &Ws, now: u64) -> bool {
    let mut pre = Pre::of(ws);
    pre.now = now;
    let shown = ws.view() == View::Times;
    let f = facts!(ws, pre, shown);
    ws_times::due(&ws.times_ui, &f)
}

pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, true);
    let file = ws.monitor.export.as_ref().map(|shown| crate::ws_graphs::export_card(app, shown));
    crate::ws_times_ui::page(&ws.times_ui, &f, app, ws.width, file)
}

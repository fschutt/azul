//! The window as the host of the screens of one site (`ws_site`) and of the advanced part of the databases (`ws_advdb`).

use azul::prelude::*;

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Effect},
    ws_host::{carry, facts, next_of, Pre},
    ws_jobs::{Next, WsJob},
    ws_changes::ChangesAct,
    ws_nav::View,
    ws_numbers::NumbersAct,
    ws_site::{self, Answer, Out, SiteAct},
    Manager,
};

const VIEWS: [View; 3] = [View::SiteMonitor, View::SiteVersions, View::SiteHealth];
/// The screens of the numbers of days and years.
const NUMBERS: [View; 2] = [View::SiteVisitors, View::SiteLoad];

fn carry_out(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { busy, job } => work(ws, busy, WsJob::Site(Box::new(job)), out),
    }
}

pub(crate) fn reduce(ws: &mut Ws, act: SiteAct, out: &mut Vec<Effect>) {
    let on_numbers = NUMBERS.contains(&ws.view());
    let on_changes = ws.view() == View::SiteChanges;
    let act = match act {
        SiteAct::Look if on_changes => SiteAct::Changes(ChangesAct::Look),
        SiteAct::Changes(ChangesAct::Export) => {
            ws.monitor.export = ws.site_ui.shown(&ws.workspace).and_then(|site| ws.site_ui.changes.export(&ws.site_ui.changes.scope(&site.networks, &site.host)));
            return;
        }
        // The timer and the button of the head ask for what the open screen shows.
        SiteAct::Look if on_numbers => SiteAct::Numbers(NumbersAct::Look),
        SiteAct::Numbers(NumbersAct::Export(file)) => {
            ws.monitor.export = ws.site_ui.shown(&ws.workspace).and_then(|site| ws.site_ui.numbers.export(&site.host, file));
            return;
        }
        // The file that is shown is the one of the time and the site before.
        SiteAct::Numbers(NumbersAct::Range(_)) | SiteAct::Changes(ChangesAct::All(_)) | SiteAct::Pick(_) => {
            ws.monitor.export = None;
            act
        }
        act => act,
    };
    let pre = Pre::of(ws);
    let cmds = {
        let f = facts!(ws, pre, !(on_numbers || on_changes));
        ws_site::update(&mut ws.site_ui, &ws.workspace, &f, act)
    };
    carry(ws, cmds, |()| Sheet::None, carry_out, out);
}

pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    // The minute until the next look begins with the answer: servers that need longer than that would be asked without a pause.
    let now = azul_appkit::update::unix_now();
    match &answer {
        Answer::Day { host, .. } => {
            ws.site_ui.asked.insert(host.clone(), now);
        }
        Answer::Numbers { host, days, .. } => ws.site_ui.numbers.answered(host, *days, now),
        Answer::Changes { scope, .. } => ws.site_ui.changes.ask(scope, now),
        Answer::Adv { .. } => {}
    }
    let cmds = ws_site::apply(&mut ws.site_ui, &ws.workspace, answer);
    let mut out = Vec::new();
    carry(ws, cmds, |()| Sheet::None, carry_out, &mut out);
    next_of(out)
}

/// The look that runs by itself while one of the screens is open.
pub(crate) fn due(ws: &Ws, now: u64) -> bool {
    let mut pre = Pre::of(ws);
    pre.now = now;
    let (on_day, on_numbers) = (VIEWS.contains(&ws.view()), NUMBERS.contains(&ws.view()));
    let on_changes = ws.view() == View::SiteChanges;
    let f = facts!(ws, pre, on_day || on_numbers || on_changes);
    on_day && ws_site::due(&ws.site_ui, &ws.workspace, &f) || on_numbers && ws_site::numbers_due(&ws.site_ui, &ws.workspace, &f) || on_changes && ws_site::changes_due(&ws.site_ui, &ws.workspace, &f)
}

pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, true);
    let file = ws.monitor.export.as_ref().filter(|_| NUMBERS.contains(&ws.view()) || ws.view() == View::SiteChanges).map(|shown| crate::ws_graphs::export_card(app, shown));
    crate::ws_site_ui::page(&ws.site_ui, &ws.workspace, &f, app, ws.view(), ws.width, file)
}

/// The advanced part of the Databases page.
pub(crate) fn advanced(ws: &Ws, app: &RefAny) -> Option<Dom> {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, true);
    crate::ws_advdb_ui::part(&ws.site_ui, &ws.workspace, &f, app)
}

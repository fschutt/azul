//! The window as the host of the screens of one site (`ws_site`) and of the advanced part of the databases (`ws_advdb`).

use azul::prelude::*;

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Effect},
    ws_host::{carry, facts, next_of, Pre},
    ws_jobs::{Next, WsJob},
    ws_changes::ChangesAct,
    ws_nav::{Section, View},
    ws_numbers::NumbersAct,
    ws_pages::PagesAct,
    ws_site_keys::{Done, KeysAct},
    ws_site_keys_ui,
    ws_site::{self, Answer, Out, SiteAct},
    Manager,
};

const VIEWS: [View; 3] = [View::SiteMonitor, View::SiteVersions, View::SiteHealth];
/// The screens of the numbers of days and years.
const NUMBERS: [View; 2] = [View::SiteVisitors, View::SiteLoad];
/// The screens that show something of the deploy keys.
const KEYS: [View; 2] = [View::SiteKeys, View::SiteVersions];

fn carry_out(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { busy, mut job } => {
            if job.is_change() {
                job.stores = Some(ws.services.secrets.stores.clone());
            }
            work(ws, busy, WsJob::Site(Box::new(job)), out);
        }
    }
}

/// Goes to a tab of the website `page`. A page that no server serves (any more) has the first tab only.
fn open_tab(ws: &mut Ws, page: String, view: View, out: &mut Vec<Effect>) {
    let site = ws_site::sites(&ws.workspace).into_iter().find(|site| site.page == page);
    match site.filter(|_| view.is_of_a_website()) {
        Some(site) => {
            ws.open_view(Section::Pages, view);
            reduce(ws, SiteAct::Pick(site.host), out);
        }
        None => {
            ws.open_view(Section::Pages, View::Pages);
            crate::ws_host_pages::reduce(ws, PagesAct::OpenPage(page), out);
        }
    }
}

pub(crate) fn reduce(ws: &mut Ws, act: SiteAct, out: &mut Vec<Effect>) {
    let act = match act {
        SiteAct::Open { page, view } => return open_tab(ws, page, view, out),
        act => act,
    };
    if let SiteAct::Keys(KeysAct::Enough(old)) = &act {
        ws.workspace.access.key_is_there(&old.host, &old.name);
        out.push(Effect::Save);
        return;
    }
    let on_numbers = NUMBERS.contains(&ws.view());
    let on_changes = ws.view() == View::SiteChanges;
    // The versions that wait for a yes are on top of the ones of the day.
    if act == SiteAct::Look && ws.view() == View::SiteVersions {
        reduce(ws, SiteAct::Keys(KeysAct::Look), out);
    }
    let act = match act {
        SiteAct::Look if ws.view() == View::SiteKeys => SiteAct::Keys(KeysAct::Look),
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
    carry(ws, cmds, Sheet::SiteKeys, carry_out, out);
}

pub(crate) fn apply(ws: &mut Ws, mut answer: Answer) -> Next {
    if let (true, Answer::Keys { answer, .. }) = (ws.login.shown(), &mut answer) {
        answer.drop_secret();
    }
    // Where a new key went is kept in the workspace, so that another one can take its place later.
    let mut save = false;
    if let Answer::Keys { host, answer } = &answer {
        if let Some(Ok(Done::Made { name, stored, .. })) = &answer.done {
            ws.workspace.access.key_is_there(host, name);
            if let Some(stored) = stored {
                ws.workspace.access.store_key(stored.clone());
            }
            save = true;
        }
    }
    // The minute until the next look begins with the answer: servers that need longer than that would be asked without a pause.
    let now = azul_appkit::update::unix_now();
    match &answer {
        Answer::Day { host, .. } => {
            ws.site_ui.asked.insert(host.clone(), now);
        }
        Answer::Numbers { host, days, .. } => ws.site_ui.numbers.answered(host, *days, now),
        Answer::Changes { scope, .. } => ws.site_ui.changes.ask(scope, now),
        Answer::Keys { host, .. } => ws.site_ui.keys.ask(host, now),
        // Nothing of it is looked at by itself.
        Answer::Refresh(_) | Answer::Adv { .. } | Answer::Out { .. } => {}
    }
    let mut cmds = ws_site::apply(&mut ws.site_ui, &ws.workspace, answer);
    // Only the form of a key is closed by its answer: not a key that is shown, and no other sheet that was opened meanwhile.
    if ws.sheet != Sheet::SiteKeys(crate::ws_site_keys::KeySheet::New) {
        cmds.retain(|cmd| !matches!(cmd, ws_site::Cmd::Close));
    }
    let mut out = Vec::new();
    carry(ws, cmds, Sheet::SiteKeys, carry_out, &mut out);
    let mut next = next_of(out);
    next.save |= save;
    next
}

/// The look that runs by itself while one of the screens is open.
pub(crate) fn due(ws: &Ws, now: u64) -> bool {
    let mut pre = Pre::of(ws);
    pre.now = now;
    let (on_day, on_numbers) = (VIEWS.contains(&ws.view()), NUMBERS.contains(&ws.view()));
    let on_changes = ws.view() == View::SiteChanges;
    let on_keys = KEYS.contains(&ws.view());
    let f = facts!(ws, pre, on_day || on_numbers || on_changes || on_keys);
    on_keys && ws_site::keys_due(&ws.site_ui, &ws.workspace, &f) || on_day && ws_site::due(&ws.site_ui, &ws.workspace, &f) || on_numbers && ws_site::numbers_due(&ws.site_ui, &ws.workspace, &f) || on_changes && ws_site::changes_due(&ws.site_ui, &ws.workspace, &f)
}

pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, true);
    let file = ws.monitor.export.as_ref().filter(|_| NUMBERS.contains(&ws.view()) || ws.view() == View::SiteChanges).map(|shown| crate::ws_graphs::export_card(app, shown));
    crate::ws_site_ui::page(&ws.site_ui, &ws.workspace, &f, app, ws.view(), ws.width, file)
}

/// The title (a key) and the content of a sheet of the deploy keys.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: crate::ws_site_keys::KeySheet) -> (&'static str, Dom) {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, true);
    ws_site_keys_ui::sheet(&ws.site_ui.keys, &f, app, sheet)
}

/// The advanced part of the Databases page.
pub(crate) fn advanced(ws: &Ws, app: &RefAny) -> Option<Dom> {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, true);
    crate::ws_advdb_ui::part(&ws.site_ui, &ws.workspace, &f, app)
}

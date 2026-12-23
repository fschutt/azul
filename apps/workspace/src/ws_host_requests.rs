//! The window as the host of the requests (`ws_requests`, `ws_requests_ui`): it gives the work its world (the folder of the workspace, the
//! keyring of azproxy's keys, the servers) and starts it on a worker; an answer comes back through [`apply`].

use azul::prelude::*;

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Effect},
    ws_deploy::DeployAct,
    ws_host::{carry, facts, next_of, Pre},
    ws_jobs::{Next, WsJob},
    ws_nav::View,
    ws_requests::{self, Out, RequestsAct},
    ws_requests_ui,
    ws_requests_work::{Answer, Work, World},
    ws_sign_out::Kind,
};

/// A job of the requests.
#[derive(Clone)]
pub(crate) struct Job {
    world: World,
    work: Work,
}

impl Job {
    /// What it does, as far as a sign-out goes.
    pub(crate) const fn kind(&self) -> Kind {
        match &self.work {
            Work::Look | Work::Read { .. } => Kind::Looks,
            Work::Take { .. } | Work::Stop | Work::Answer { .. } | Work::Place { .. } | Work::AskAgain { .. } => Kind::Changes,
        }
    }
}

/// Runs `job`. Blocking: a worker calls it.
pub(crate) fn run(job: Job) -> Answer {
    crate::ws_requests_work::run(&job.world, job.work)
}

/// The world of a job. A look of the timer gets the keyring that never asks the person.
fn world(ws: &Ws, by_timer: bool) -> World {
    let real = ws.services.sample_dns.is_none();
    let keyring = match (real, by_timer) {
        (false, _) => None,
        (true, true) if !ws.services.keys_ready() => None,
        (true, _) => ws.services.owner_keyring_for_jobs(),
    };
    World {
        dir: ws.dir.clone(),
        keyring,
        home: real.then(|| crate::ws_connect_real::AzproxyConnect::of_this_computer().home().map(|home| home.dir().to_path_buf())).flatten(),
        pages: ws.services.backends.pages.clone(),
        served: ws_requests::served(&ws.workspace),
        only_network: ws_requests::only_network(&ws.workspace),
        out: ws_requests::senders_out(&ws.workspace, ws.today()),
        now: azul_appkit::update::unix_now(),
    }
}

/// A sheet of the requests was closed.
pub(crate) fn closed(ws: &mut Ws) {
    ws_requests::closed(&mut ws.requests_ui);
}

fn carry_out(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { busy, work: what, by_timer } => {
            let job = Job { world: world(ws, by_timer), work: what };
            work(ws, busy, WsJob::Requests(Box::new(job)), out);
        }
        Out::LookAtServers => {
            let notice = ws.notice.clone();
            crate::ws_host_deploy::reduce(ws, DeployAct::Look, out);
            ws.notice = notice;
        }
    }
}

/// What the buttons do.
pub(crate) fn reduce(ws: &mut Ws, act: RequestsAct, out: &mut Vec<Effect>) {
    if act == RequestsAct::Close {
        ws.close_sheet();
        return;
    }
    // a folder that the workspace knows already is offered
    if ws.requests_ui.drafts.folder.is_empty() {
        ws.requests_ui.drafts.folder.clone_from(&ws.workspace.drive.folder);
    }
    let pre = Pre::of(ws);
    let shown = ws.view() == View::Requests;
    let cmds = {
        let f = facts!(ws, pre, shown);
        ws_requests::update(&mut ws.requests_ui, &ws.workspace, &f, act)
    };
    carry(ws, cmds, Sheet::Requests, carry_out, out);
}

/// Puts an answer into the window and starts what follows from it.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let pre = Pre::of(ws);
    let cmds = {
        let f = facts!(ws, pre, false);
        ws_requests::apply(&mut ws.requests_ui, &mut ws.workspace, &f, answer)
    };
    // the person may have gone on to another sheet while the page was on its way: that one stays open
    let mine = matches!(ws.sheet, Sheet::Requests(_));
    let cmds: Vec<ws_requests::Cmd> = cmds.into_iter().filter(|cmd| mine || !matches!(cmd, ws_requests::Cmd::Close)).collect();
    let mut out = Vec::new();
    carry(ws, cmds, Sheet::Requests, carry_out, &mut out);
    next_of(out)
}

/// The timer.
pub(crate) fn due(ws: &Ws, now: u64) -> Option<RequestsAct> {
    let mut pre = Pre::of(ws);
    pre.now = now;
    let f = facts!(ws, pre, ws.view() == View::Requests);
    ws_requests::due(&ws.requests_ui, &ws.workspace, &f)
}

/// The page of the requests.
pub(crate) fn page(ws: &Ws, app: &RefAny) -> Dom {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, true);
    ws_requests_ui::page(&ws.requests_ui, &ws.workspace, &f, app)
}

/// The title (a key) and the content of the sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny) -> (&'static str, Dom) {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Requests);
    ws_requests_ui::sheet(&ws.requests_ui, &f, app)
}

/// What the state op shows of the requests.
pub(crate) fn add_state(state: &mut serde_json::Value, ws: &Ws) {
    let st = &ws.requests_ui;
    let items: Vec<serde_json::Value> = st.items.iter().map(|item| serde_json::json!({ "host": item.signed.request.host, "version": item.signed.request.version, "standing": format!("{:?}", item.standing), "who": format!("{:?}", item.who) })).collect();
    let open = st.open.as_ref().map(|open| {
        serde_json::json!({ "host": open.signed.request.host, "version": open.signed.request.version, "ready": matches!(open.check, ws_requests::Check::Ready(_)), "failed": matches!(open.check, ws_requests::Check::Failed(_)), "may": open.why_not().is_none(), "later": open.later, "compared": open.compared })
    });
    state["requests"] = serde_json::json!({ "taking": st.me.is_some(), "open": st.open_count(), "items": items, "sheet": open, "waiting": st.waiting.len(), "unreadable": st.unreadable });
}

#[cfg(test)]
#[path = "ws_host_requests_test.rs"]
mod ws_host_requests_test;

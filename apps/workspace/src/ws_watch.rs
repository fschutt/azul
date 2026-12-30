//! What the watch of the servers found, on the page of the alerts: the boards that the last look of the monitor read, as the list that azci and
//! azproxy show too. "Copy prompt" and "Seen" ask the server that has the alert.

use std::sync::{Arc, Mutex, PoisonError};

use azlin_watch::board::Board;
use azlin_watch_ui::{Click, Wish, Word};
use azul::prelude::*;
use azul_appkit::l10n::t;
use azworkspace_core::words::{Outcome, Words};

use crate::{
    ws::Ws,
    ws_actions::{Act, Effect},
    ws_jobs::{Next, WsJob},
    ws_look::{card, heading},
    ws_monitor::MonitorAct,
    ws_site_backend::SiteBackend,
};

/// Where a board was read, and where a word about its alerts goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    /// The folder of azci on this computer.
    Here,
    /// The servers of this network of pages.
    Network(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Kept {
    pub(crate) from: Origin,
    pub(crate) board: Board,
}

/// The boards of the last look: the look on a worker writes them, the page reads them.
#[derive(Clone, Debug, Default)]
pub(crate) struct Boards(Arc<Mutex<Vec<Kept>>>);

impl Boards {
    pub(crate) fn all(&self) -> Vec<Kept> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Takes what a look read. A network that did not answer keeps its last board.
    pub(crate) fn keep(&self, read: Vec<Kept>) {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        for one in read {
            match held.iter_mut().find(|had| had.from == one.from) {
                Some(had) => *had = one,
                None => held.push(one),
            }
        }
    }

    fn see(&self, id: &str) {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        for alert in held.iter_mut().flat_map(|one| &mut one.board.alerts).filter(|alert| alert.id == id) {
            (alert.is_seen, alert.rings) = (true, false);
        }
    }
}

/// What `azci alert WORDS` says on this computer.
type Own = fn([&str; 2]) -> Result<String, String>;

/// A word about an alert, for a worker.
#[derive(Clone)]
pub(crate) struct Job {
    site: Arc<dyn SiteBackend>,
    own: Own,
    from: Origin,
    wish: Wish,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Answer {
    wish: Wish,
    said: Outcome<String>,
}

fn own_words(words: [&str; 2]) -> Result<String, String> {
    let store = azci::job::Store { root: crate::ws_mesh_real::store_root().ok_or("AZCI_HOME")? };
    azci::mesh::net::alert_net::said(&store, &words.map(str::to_string)).map(|lines| lines.join("\n"))
}

pub(crate) fn run(job: Job) -> Answer {
    let words = match &job.wish {
        Wish::CopyPrompt { alert } => ["prompt", alert.as_str()],
        Wish::Seen { alert } => ["seen", alert.as_str()],
    };
    let said = match &job.from {
        Origin::Here => (job.own)(words).map_err(|why| Words::new("azworkspace-site-failed").arg("why", why)),
        Origin::Network(network) => job.site.alert_words(network, words),
    };
    Answer { wish: job.wish, said }
}

pub(crate) fn reduce(ws: &mut Ws, wish: Wish, out: &mut Vec<Effect>) {
    let id = match &wish {
        Wish::CopyPrompt { alert } | Wish::Seen { alert } => alert,
    };
    let holds = |one: &Kept| one.board.alerts.iter().any(|alert| &alert.id == id);
    // a look can have taken it away between the drawing and the press
    let Some(from) = ws.monitor.boards.all().into_iter().find(holds).map(|one| one.from) else { return };
    let job = Job { site: ws.services.backends.site.clone(), own: own_words, from, wish };
    crate::ws_actions::work(ws, "azworkspace-watch-asking", WsJob::Watch(Box::new(job)), out);
}

pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    match (answer.said, answer.wish) {
        (Ok(prompt), Wish::CopyPrompt { .. }) => return Next { copy: vec![(prompt, crate::ws_copying::Copied::Quietly)], ..Next::default() },
        (Ok(_), Wish::Seen { alert }) => ws.monitor.boards.see(&alert),
        (Err(words), Wish::CopyPrompt { .. } | Wish::Seen { .. }) => crate::ws_monitor::failed(ws, words),
    }
    Next::default()
}

const fn key(word: Word) -> &'static str {
    match word {
        Word::Watched => "azworkspace-watch-watched",
        Word::NotWatched => "azworkspace-watch-not-watched",
        Word::NeverHeard => "azworkspace-watch-never-heard",
        Word::Heard => "azworkspace-watch-heard",
        Word::Silent => "azworkspace-watch-silent",
        Word::NotKnown => "azworkspace-watch-not-known",
        Word::NotApproved => "azworkspace-watch-not-approved",
        Word::Approved => "azworkspace-watch-approved",
        Word::OtherState => "azworkspace-watch-other-state",
        Word::NoAlerts => "azworkspace-watch-no-alerts",
        Word::Critical => "azworkspace-severity-critical",
        Word::Warning => "azworkspace-severity-warning",
        Word::Note => "azworkspace-severity-note",
        Word::Seen => "azworkspace-watch-seen",
        Word::CopyPrompt => "azworkspace-watch-copy-prompt",
        Word::MoreSince => "azworkspace-watch-more-since",
        Word::NotShown => "azworkspace-watch-not-shown",
    }
}

/// What a button of the list carries.
struct Press {
    app: RefAny,
    wish: Wish,
}

extern "C" fn on_press(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let pressed = data.downcast_ref::<Press>().map(|press| (press.app.clone(), press.wish.clone()));
    match pressed {
        Some((mut app, wish)) => crate::ws_actions::run(&mut app, &mut info, Act::Monitor(MonitorAct::Watch(wish))),
        None => Update::DoNothing,
    }
}

/// The card of the page of the alerts; none while no server is watched.
pub(crate) fn part(ws: &Ws, app: &RefAny) -> Option<Dom> {
    let boards: Vec<Kept> = ws.monitor.boards.all().into_iter().filter(|one| !one.board.servers.is_empty()).collect();
    if boards.is_empty() {
        return None;
    }
    let on = |wish: Wish| -> (RefAny, Click) { (RefAny::new(Press { app: app.clone(), wish }), on_press) };
    let mut rows = vec![heading(&t("azworkspace-part-watch"))];
    rows.extend(boards.iter().map(|one| azlin_watch_ui::list(&one.board, &|word| t(key(word)), &on)));
    Some(card("workspace-watch", rows))
}

#[cfg(test)]
#[path = "ws_watch_test.rs"]
mod tests;

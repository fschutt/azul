//! What the window says about the servers of the storage: that one is silent, and that it is back.
//!
//! While AzWorkspace runs, the storage client asks each server every 45 seconds (`azlin_client::Client::watch`) and writes
//! what it finds on a board. The timer of the window takes the news from the boards ([`Boards`]) and puts them into the
//! outbox. The list of lines reads how it stands now. A server counts as silent by the rule in `azlin_contract::silent`, the
//! same for AzDrive and `azdrive storage check`: a computer without a network calls no server silent.
//!
//! How a server is, for example that one of its disks is gone, it tells only the operator of the storage. So somebody who
//! signs in with the credential of the operator reads that here too, and everybody else reads only who is silent.

use azlin_client::{Boards, Health, NodeAt, NodeId, Standing};
use azlin_contract::silent::{Miss, News, Verdict};
use azworkspace_core::{checks::Level, words::Words};

use crate::{
    ws_lines::{Line, Place},
    ws_notify::{About, Outgoing},
};

/// The notifications for what is new since the last call.
pub(crate) fn notices(boards: &Boards) -> Vec<Outgoing> {
    let news = boards.take_news().into_iter();
    news.map(|(storage, news)| notice(&storage, &news)).collect()
}

/// A notice is seen on a locked screen too, so it names a server by its id and leaves its address out.
fn notice(storage: &str, news: &News<NodeAt>) -> Outgoing {
    // "Silent" and "back" of one server have the same id, so the second replaces the first.
    let of_server = |at: &NodeAt, title: &str, body: &str| Outgoing {
        about: About::Trouble,
        id: server_id(storage, &at.id),
        title: Words::new(title),
        body: Words::new(body).arg("server", at.short_id()).arg("storage", storage),
    };
    let of_all = |title: &str, body: &str| Outgoing {
        about: About::Trouble,
        id: storage_id(storage),
        title: Words::new(title),
        body: Words::new(body).arg("storage", storage),
    };
    match news {
        News::Silent(at, Miss::NoAnswer) => of_server(at, "azworkspace-node-silent-title", "azworkspace-node-silent-body"),
        News::Silent(at, Miss::NoProof) => of_server(at, "azworkspace-node-no-proof-title", "azworkspace-node-no-proof-body"),
        News::Back(at) => of_server(at, "azworkspace-node-back-title", "azworkspace-node-back-body"),
        News::NobodyAnswers(Miss::NoAnswer) => of_all("azworkspace-node-none-title", "azworkspace-node-none-body"),
        News::NobodyAnswers(Miss::NoProof) => of_all("azworkspace-node-nobody-proves-title", "azworkspace-node-nobody-proves-body"),
        News::SomebodyAnswers => of_all("azworkspace-node-again-title", "azworkspace-node-again-body"),
    }
}

/// The lines of all storages. A storage whose servers all answer has none.
pub(crate) fn lines(boards: &Boards) -> Vec<Line> {
    let standings = boards.standings().into_iter();
    standings.flat_map(|(storage, standing)| lines_of(storage, &standing)).collect()
}

fn lines_of(storage: &str, standing: &Standing) -> Vec<Line> {
    let line = |id, level, words| Line { id, level, source: storage.to_string(), words, fix: None, place: Place::Alerts };
    let mut lines = match &standing.verdict {
        Verdict::NobodyAnswers(miss) => {
            let key = match miss {
                Miss::NoAnswer => "azworkspace-node-none",
                Miss::NoProof => "azworkspace-node-nobody-proves",
            };
            vec![line(storage_id(storage), Level::Fail, Words::new(key))]
        }
        // The others hold copies of what lies on a silent server, so the storage still works.
        Verdict::Silent(silent) => {
            let of_server = |(id, miss): &(NodeId, Miss)| {
                let at = standing.servers.get(id)?.at;
                let key = match miss {
                    Miss::NoAnswer => "azworkspace-node-silent",
                    Miss::NoProof => "azworkspace-node-no-proof",
                };
                let words = Words::new(key).arg("server", at.short_id()).arg("address", at.address);
                Some(line(server_id(storage, id), Level::Warn, words))
            };
            silent.iter().filter_map(of_server).collect()
        }
        // Without a network the window knows as little about the servers as before its first question. A server that this
        // network does not reach is no fault as long as the others answer.
        Verdict::NoNetwork | Verdict::NotYet | Verdict::NotAllAsked(_) | Verdict::AllAnswer => Vec::new(),
    };
    let told = standing.servers.values().filter_map(|sign| {
        let health = *sign.health.as_ref()?.to_show();
        health_line(storage, &sign.at, health)
    });
    lines.extend(told);
    lines
}

/// What a server tells the operator about itself.
fn health_line(storage: &str, at: &NodeAt, health: Health) -> Option<Line> {
    let (level, key) = match health {
        Health::Good => return None,
        Health::Weak => (Level::Warn, "azworkspace-node-weak"),
        // The operator has ordered it, so nothing is wrong.
        Health::Leaving => (Level::Ok, "azworkspace-node-leaving"),
    };
    Some(Line {
        id: format!("{}:health", server_id(storage, &at.id)),
        level,
        source: storage.to_string(),
        words: Words::new(key).arg("server", at.short_id()).arg("address", at.address),
        fix: None,
        place: Place::Alerts,
    })
}

fn server_id(storage: &str, server: &NodeId) -> String {
    format!("store:{storage}:{server}")
}

fn storage_id(storage: &str) -> String {
    format!("store:{storage}")
}

#[cfg(test)]
#[path = "ws_storage_watch_test.rs"]
mod tests;

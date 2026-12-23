//! The question for a page that another server may have ([`crate::kept::near`] decides what comes of it).
//!
//! `page HOST ROOT has|make plain|secure PORT computer|phone LANGUAGES`, and the address in a line of its own. The answer begins with `has`,
//! and the page follows, or with `older`, `none` or `not-allowed`.
//!
//! For each page the servers whose app is ready have an order, the same on all of them ([`crate::orderer`]). The first one makes the page and
//! gives it to the others; when it has none itself, as after a start, it asks the second. So a server that comes or goes moves the pages that
//! it was first for, and no others.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use azlin_mesh::peer::Failed;
use azlin_sdt::text::{hex, unhex};

use super::{
    health::App,
    hub::Hub,
    peer::{lock, patient, Peer},
    told::Way,
};
use crate::{
    answers::Hears,
    app,
    config::NetworkPages,
    kept::{
        ask::{languages_of, languages_text, Class, Door},
        near::{self, Asked, How, Question, Said, Wanted, HAS_WAIT, MAKE_WAIT},
    },
    orderer,
    site::Site,
};

/// The time for the way there and back beside what the other server waits for: a server far away is worth no more of a visitor's time.
const WAY: Duration = patient(250);
/// A server that did not answer is not asked for a page again for so long.
const REST: Duration = Duration::from_secs(5);

/// How a question ended by its first record.
fn read(answer: Result<(String, Vec<u8>), Failed>) -> Asked {
    let Ok((word, body)) = answer else { return Asked::NoAnswer };
    match word.as_str() {
        "has" => Asked::Said(Said::HasIt(body)),
        "older" => Asked::Said(Said::Older),
        "none" => Asked::Said(Said::None),
        "not-allowed" => Asked::Said(Said::NotAllowed),
        _ => Asked::NoAnswer,
    }
}

/// The first record of an answer and what follows it.
pub(super) fn words(said: Said) -> (&'static str, Vec<u8>) {
    match said {
        Said::HasIt(page) => ("has", page),
        Said::Older => ("older", Vec::new()),
        Said::None => ("none", Vec::new()),
        Said::NotAllowed => ("not-allowed", Vec::new()),
    }
}

fn question(host: &str, wanted: &Wanted<'_>) -> String {
    let class = &wanted.class;
    let how = match wanted.how {
        How::Has => "has",
        How::Make => "make",
    };
    let (door, holds) = (if class.door.secure { "secure" } else { "plain" }, if class.phone { "phone" } else { "computer" });
    format!("page {host} {} {how} {door} {} {holds} {}\n{}", hex(&wanted.id.root), class.door.port, languages_text(&class.language), wanted.id.text)
}

/// Reads the words after `page HOST`; `None` for a question that is none.
fn parse(words: &[&str], text: &str) -> Option<Question> {
    let [root, how, door, port, holds, languages] = words else { return None };
    let one_of = |word: &str, no: &str, yes: &str| if word == yes { Some(true) } else { (word == no).then_some(false) };
    let language = languages_of(languages);
    Some(Question {
        root: unhex::<32>(root)?,
        how: if one_of(how, "has", "make")? { How::Make } else { How::Has },
        class: Class { door: Door { secure: one_of(door, "plain", "secure")?, port: port.parse().ok()? }, phone: one_of(holds, "computer", "phone")?, language: (languages_text(&language) == *languages).then_some(language)? },
        text: text.to_string(),
    })
}

/// Whom this server asks for a page.
enum Whom {
    Peer(Arc<Peer>),
    Nobody,
}

impl Hub {
    fn whom(&self, host: &str, name: &str, site: &Site, wanted: &Wanted<'_>) -> Whom {
        // One that is silent may have written what makes the page old, and of one that goes by counts nobody can compare what it wrote.
        if self.hears(name) != Hears::All || self.partners().iter().any(|peer| self.way_to(peer) == Way::Counts) {
            return Whom::Nobody;
        }
        let has = |peer: &Arc<Peer>| peer.report().is_some_and(|report| report.site(host).is_some_and(|line| line.version == site.version && line.root == site.root[..8] && line.app == App::Ready));
        let mut able: Vec<Arc<Peer>> = self.partners();
        able.retain(has);
        let mut ids: Vec<&str> = able.iter().map(|peer| peer.id.as_str()).collect();
        if self.app(host).state().is_ready(site.version) && self.app(host).runs_here() {
            ids.push(self.own());
        }
        let order = orderer::ranked(&ids, &format!("{host} {}", wanted.id.text));
        let first = match order.as_slice() {
            // This one makes it. When it has none, the one that did so while this one was away may have it.
            [first, second, ..] if *first == self.own() && !wanted.is_here => *second,
            [first, ..] if *first != self.own() => *first,
            _ => return Whom::Nobody,
        };
        if lock(&self.gave_no_page).get(first).is_some_and(|at| at.elapsed() < REST) {
            return Whom::Nobody;
        }
        able.iter().find(|peer| peer.id == first).map_or(Whom::Nobody, |peer| Whom::Peer(Arc::clone(peer)))
    }

    /// Asks the server that comes first for a page of `host`, which the app `name` answers.
    pub(crate) fn ask_for_page(&self, host: &str, name: &str, site: &Site, wanted: &Wanted<'_>) -> Asked {
        let Whom::Peer(peer) = self.whom(host, name, site, wanted) else { return Asked::Nobody };
        let wait = WAY + match wanted.how {
            How::Has => HAS_WAIT,
            How::Make => MAKE_WAIT,
        };
        let asked = read(peer.ask(self.me(), &question(host, wanted), wanted.most, wait));
        if asked == Asked::NoAnswer {
            lock(&self.gave_no_page).insert(peer.id.clone(), Instant::now());
            peer.look_soon();
        }
        // It was taken off the list while it answered: what it says counts no more.
        if peer.is_gone() { Asked::Nobody } else { asked }
    }

    /// Answers the question of another server; `words` are the ones after `page HOST`.
    pub(super) fn page_for(self: &Arc<Hub>, host: &str, words: &[&str], text: &str) -> Said {
        let Some(question) = parse(words, text) else { return Said::NotAllowed };
        match self.network_pages() {
            NetworkPages::Own => return Said::NotAllowed,
            NetworkPages::Shared => {}
        }
        let Some(shared) = self.site(host).filter(|_| self.shares_apps()) else { return Said::NotAllowed };
        let own = app::OwnApp::alone(self, &shared);
        near::answer(&shared.kept, &own, &question, &|| self.seen(), shared.kept.times(self.now()))
    }
}

#[cfg(test)]
#[path = "neighbour_test.rs"]
mod tests;

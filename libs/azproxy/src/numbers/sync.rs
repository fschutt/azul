//! The servers of a network hand each other their numbers, so that any one of them can show all.
//!
//! Every five minutes a server asks each of the others, over the link the servers have among themselves. The questions about the numbers and
//! whose numbers are taken from whom are in [`azlin_metrics::tally::exchange`]; here are the folders of the sites, the way over the link, and
//! one more question:
//!
//! | question | answer |
//! |---|---|
//! | `numbers key` | the secret the visitors of today are counted with ([`super::key`]) |
//! | `numbers key next` | the one of tomorrow, in the last hours of the day |

use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use azlin_metrics::tally::{
    cell::{hour_of, ServerId},
    exchange::{self, Members, Other, Shelves, MOST_ANSWER},
    shelf::Shelf,
};

use super::key::{Keys, Seed};
use crate::{
    limits::spread,
    peers::{hub::Hub, peer::Peer},
    sites::Sites,
    store::valid_site_name,
};

/// The seconds between two rounds.
const EVERY_SECONDS: u64 = 300;
/// The time another server has for an answer.
const ANSWER_TIME: Duration = Duration::from_secs(30);

/// The folders of the numbers of the sites, by the name of the site.
struct Folders<'a> {
    sites: &'a Sites,
    /// Whether a site is one of the network. The numbers of any other one are neither told nor taken.
    is_shared: &'a dyn Fn(&str) -> bool,
}

impl Shelves for Folders<'_> {
    fn names(&self) -> Vec<String> {
        self.sites.hosts().into_iter().filter(|name| (self.is_shared)(name)).collect()
    }

    fn with(&self, name: &str, work: &mut dyn FnMut(&mut Shelf)) -> bool {
        let Some(shared) = Some(name).filter(|name| valid_site_name(name) && (self.is_shared)(name)).and_then(|name| self.sites.get(name)) else { return false };
        let mut place = shared.numbers.shelf();
        place.as_mut().map(work).is_some()
    }

    /// The cells of a site have no subject.
    fn fits(&self, subject: &str) -> bool {
        subject.is_empty()
    }
}

/// What this server answers to a question of another one: the words after `numbers`. `from` is the server that asks, and `is_shared` says which sites are of the network.
#[must_use]
pub fn reply(sites: &Sites, is_shared: &dyn Fn(&str) -> bool, keys: &Keys, members: &Members, from: ServerId, words: &[&str], now: u64) -> (String, Vec<u8>) {
    match words {
        ["key"] | ["key", "next"] => keys.told(now, words.len() == 2).map_or_else(none, |seed| ("ok".to_string(), seed.to_text().as_bytes().to_vec())),
        _ => exchange::reply(&Folders { sites, is_shared }, members, from, words),
    }
}

fn none() -> (String, Vec<u8>) {
    ("none".to_string(), Vec::new())
}

/// One round with one other server: its keys, then the sites that changed there since the last time. Returns how many cells are new.
///
/// # Errors
///
/// The link broke, or the answer is none of this kind. What was taken before stays.
pub fn round(sites: &Sites, is_shared: &dyn Fn(&str) -> bool, keys: &Keys, members: &Members, other: &dyn Other, now: u64) -> Result<usize, String> {
    for question in ["key", "key next"] {
        let (word, body) = other.ask(question)?;
        let body = zeroize::Zeroizing::new(body);
        if let Some(seed) = (word == "ok").then(|| Seed::parse(std::str::from_utf8(&body).ok()?)).flatten() {
            keys.take(seed, now);
        }
    }
    exchange::round(&Folders { sites, is_shared }, members, other, hour_of(now))
}

/// The servers this one shares numbers with: the others of its network.
fn members_of(hub: &Hub) -> Option<Members> {
    Some(Members { own: ServerId::parse(hub.own())?, others: hub.peers().iter().filter_map(|peer| ServerId::parse(&peer.id)).collect() })
}

/// What a question of the server `from`, a member of the network, is answered: the words after `numbers`.
pub(crate) fn answer(hub: &Hub, from: &str, words: &[&str]) -> (String, Vec<u8>) {
    let found = || {
        let (sites, members, from) = (hub.sites()?, members_of(hub)?, ServerId::parse(from)?);
        // One that was taken out a moment ago gets none.
        if !members.others.contains(&from) {
            return None;
        }
        Some(reply(sites.table(), &|name| hub.site_for_others(name).is_some(), sites.count_keys()?, &members, from, words, hub.now()))
    };
    found().unwrap_or_else(none)
}

/// Another server over the link.
struct Linked<'a> {
    peer: &'a Arc<Peer>,
    id: ServerId,
}

impl Other for Linked<'_> {
    fn id(&self) -> ServerId {
        self.id
    }

    fn ask(&self, question: &str) -> Result<(String, Vec<u8>), String> {
        self.peer.ask(&format!("numbers {question}"), MOST_ANSWER, ANSWER_TIME).map_err(|error| error.to_string())
    }
}

/// Asks the other servers for their numbers until `stop`, each every five minutes. What goes wrong with one is said once.
pub fn run(sites: &Sites, hub: &Hub, stop: &AtomicBool, log: &mut dyn FnMut(&str)) {
    // For each server when it is asked next, and what was said about it last.
    let mut known: BTreeMap<ServerId, (Instant, String)> = BTreeMap::new();
    while !stop.load(Ordering::SeqCst) {
        let (Some(members), Some(keys)) = (members_of(hub), sites.count_keys()) else {
            thread::sleep(Duration::from_millis(200));
            continue;
        };
        known.retain(|id, _| members.others.contains(id));
        for peer in hub.peers().iter().filter(|peer| peer.is_up()) {
            let Some(id) = ServerId::parse(&peer.id) else { continue };
            let (next, said) = known.entry(id).or_insert_with(|| (Instant::now(), String::new()));
            if Instant::now() < *next || stop.load(Ordering::SeqCst) {
                continue;
            }
            let why = round(sites, &|name| hub.site_for_others(name).is_some(), keys, &members, &Linked { peer, id }, hub.now()).err().unwrap_or_default();
            if why != *said {
                log(&if why.is_empty() { format!("the numbers of {} come again", peer.name) } else { format!("no numbers from {}: {why}", peer.name) });
                *said = why;
            }
            // Not all servers of a network ask in the same second.
            *next = Instant::now() + Duration::from_millis(spread(EVERY_SECONDS * 1_000, u64::from_be_bytes(id.0) ^ hub.now()));
        }
        for _ in 0..10 {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
#[path = "sync_test.rs"]
mod tests;

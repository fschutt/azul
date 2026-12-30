//! What the servers of a network tell each other about the tables that an app writes, for the answers that are kept ([`crate::answers`]): `written
//! BOOT` and a line `SITE TABLES` for each site, where `all` stands for every table and `*` for every site. It is told before the word that a site
//! changed, and once a second for what an app wrote beside that. The line `! SITES` names the sites whose app is without its database there, for the
//! servers that have their visitors answered by it ([`crate::outage`]).
//!
//! A server that could not be told hears of everything when it answers again.
//!
//! This is the way of [`crate::config::NetworkPages::Own`], and of a server that shares its pages towards each one that does not. Servers that
//! number their changes ([`super::told`]) say only the line `! SITES` in this way.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};

use super::{
    hub::{Hub, WORD_TIME},
    peer::lock,
    told::Way,
};
use crate::{answers::Answers, mayhave::OfNetwork, sqlgate::resultcache::Tables};

/// The most tables of one site in a word, and the most bytes of a name.
const MOST: usize = 64;
const MOST_BYTES: usize = 256;
/// The most sites of one line.
const MOST_SITES: usize = 4_096;

#[derive(Debug, Default)]
pub struct Told {
    /// Held while the others are told, so that a word that a site changed never comes before its tables.
    pub(super) telling: Mutex<()>,
    /// The servers that missed which tables were written. One that numbers its changes stays among them: it is told of all tables once when it is
    /// started again with a version that goes by counts.
    pub(super) missed: Mutex<BTreeSet<String>>,
    /// The servers that missed which apps are without their database here.
    missed_away: Mutex<BTreeSet<String>>,
    /// The start of each server that said such a word.
    says: Mutex<BTreeMap<String, u64>>,
    /// The sites whose app is without its database: as it was told (held while it is told, so that two lines never overtake each other), and as each
    /// server said it.
    away_here: Mutex<BTreeSet<String>>,
    away: Mutex<BTreeMap<String, BTreeSet<String>>>,
}

/// The line of one site.
fn line(name: &str, tables: &Tables) -> String {
    let plain = |table: &String| !table.is_empty() && table.len() <= MOST_BYTES && table != "all" && table.bytes().all(|byte| byte.is_ascii_graphic() && byte != b',');
    match tables {
        Tables::Known(names) if !names.is_empty() && names.len() <= MOST && names.iter().all(plain) => format!("{name} {}\n", names.join(",")),
        _ => format!("{name} all\n"),
    }
}

/// The site and its tables in a line.
fn parsed(line: &str) -> Option<(&str, Tables)> {
    let (name, tables) = line.split_once(' ')?;
    let names: Vec<String> = tables.split(',').map(str::to_string).collect();
    Some((name, if tables == "all" || names.len() > MOST { Tables::Unknown } else { Tables::Known(names) }))
}

impl Hub {
    pub(crate) fn answers_of(&self, name: &str) -> Vec<Arc<Answers>> {
        self.pages(name).iter().filter_map(|shared| shared.relay()?.answers()).collect()
    }

    /// How many questions of the pages of an app got no answer on this server.
    pub(super) fn missed(&self, name: &str) -> u64 {
        self.answers_of(name).iter().map(|answers| answers.missed()).sum()
    }

    /// Whether the app `name` is without its database on this server.
    pub(super) fn is_away_here(&self, name: &str) -> bool {
        self.answers_of(name).iter().any(|answers| answers.is_down())
    }

    /// Whether the server `id` said that the app `name` is without its database there.
    pub(crate) fn is_away_there(&self, id: &str, name: &str) -> bool {
        lock(&self.told.away).get(id).is_some_and(|names| names.contains(name))
    }

    pub(super) fn all_names(&self) -> Vec<String> {
        self.sites().map(|sites| sites.hosts()).unwrap_or_default()
    }

    /// The sites here that another server may have changed: the ones of the network, and the ones of which nobody can say it now.
    pub(super) fn shared_names(&self) -> Vec<String> {
        self.all_names().into_iter().filter(|name| self.may_be_shared(name)).collect()
    }

    fn may_be_shared(&self, name: &str) -> bool {
        match self.of_network_now(name) {
            OfNetwork::Yes | OfNetwork::NotRead => true,
            OfNetwork::No => false,
        }
    }

    /// Tells the others which tables the apps wrote since the last call, and waits until they know.
    pub fn tell_of_tables(&self) {
        let _one = lock(&self.told.telling);
        let written = self.untold();
        self.tell_tables(&written);
    }

    /// The tables that the apps wrote since the last call.
    pub(super) fn untold(&self) -> Vec<(String, Tables)> {
        let mut written = Vec::new();
        for name in self.all_names() {
            written.extend(self.answers_of(&name).iter().filter_map(|answers| answers.take_untold()).map(|tables| (name.clone(), tables)));
        }
        written
    }

    /// Tells the servers that go by counts what was written, and all of them which apps are without their database here.
    pub(super) fn tell_tables(&self, written: &[(String, Tables)]) {
        let told = |(name, tables): &(String, Tables)| match self.of_network_now(name) {
            OfNetwork::Yes => line(name, tables),
            OfNetwork::No => String::new(),
            OfNetwork::NotRead => "* all\n".to_string(),
        };
        let word: String = written.iter().map(told).collect();
        let mut away_here = lock(&self.told.away_here);
        let away: BTreeSet<String> = self.all_names().into_iter().filter(|name| self.is_away_here(name) && self.is_shared(name)).collect();
        let is_news = std::mem::replace(&mut *away_here, away.clone()) != away;
        let away = format!("! {}\n", away.into_iter().collect::<Vec<_>>().join(","));
        for peer in self.peers() {
            if !peer.is_up() || peer.is_doubtful() {
                lock(&self.told.missed).insert(peer.id.clone());
                lock(&self.told.missed_away).insert(peer.id.clone());
                continue;
            }
            let way = self.way_to(&peer);
            let is_missed = lock(&self.told.missed).contains(&peer.id);
            let lines = match way {
                Way::Counts if is_missed => "* all\n",
                Way::Counts => &word,
                // It knows by the numbers what it missed.
                Way::Numbers => "",
            };
            if lines.is_empty() && !is_news && !lock(&self.told.missed_away).contains(&peer.id) {
                continue;
            }
            let text = format!("written {}\n{away}{lines}", self.boot());
            if peer.ask(&text, 1024, WORD_TIME).is_ok() {
                lock(&self.told.missed_away).remove(&peer.id);
                match way {
                    Way::Counts => {
                        lock(&self.told.missed).remove(&peer.id);
                    }
                    // Nothing was said to it about tables.
                    Way::Numbers => {}
                }
            } else {
                lock(&self.told.missed).insert(peer.id.clone());
                lock(&self.told.missed_away).insert(peer.id.clone());
            }
        }
    }

    /// Another server says which tables were written there.
    pub fn tables_written(&self, id: &str, boot: u64, body: &str) {
        for line in body.lines() {
            if let Some(names) = line.strip_prefix("! ") {
                let names = names.split(',').filter(|name| !name.is_empty()).take(MOST_SITES).map(str::to_string).collect();
                lock(&self.told.away).insert(id.to_string(), names);
                continue;
            }
            let Some((name, tables)) = parsed(line) else { continue };
            for name in if name == "*" { self.shared_names() } else { [name.to_string()].into_iter().filter(|name| self.may_be_shared(name)).collect() } {
                self.answers_of(&name).iter().for_each(|answers| answers.heard(&tables));
            }
            // After a word that was missed: the pages that were made meanwhile are of old answers too.
            if name == "*" {
                self.shared_names().iter().for_each(|name| self.mark_old(name));
            }
        }
        lock(&self.told.says).insert(id.to_string(), boot);
    }

    /// Something was written to `name` on the server `id`, or it was away: when it does not say what, every table counts.
    pub(super) fn wrote_elsewhere(&self, id: &str, boot: Option<u64>, name: &str) {
        if boot.is_none() || lock(&self.told.says).get(id).copied() != boot {
            self.answers_of(name).iter().for_each(|answers| answers.heard(&Tables::Unknown));
        }
    }

    /// The server `id` was away, or is no server of the network any more: what it wrote last may not be known here.
    pub(super) fn may_have_missed(&self, id: &str) {
        self.all_names().iter().for_each(|name| self.wrote_elsewhere(id, None, name));
    }
}

#[cfg(test)]
#[path = "tables_test.rs"]
mod tests;

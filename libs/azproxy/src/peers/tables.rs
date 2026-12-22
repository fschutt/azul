//! What the servers of a network tell each other about the tables that an app writes, for the answers that are kept ([`crate::answers`]): `written
//! BOOT` and a line `SITE TABLES` for each site, where `all` stands for every table and `*` for every site. It is told before the word that a site
//! changed, and once a second for what an app wrote beside that.
//!
//! A server that could not be told hears of everything when it answers again. A server of an earlier version knows no such word and keeps no
//! answers; what it writes is told by its count of writes alone, and then everything counts as written here ([`Hub::wrote_elsewhere`]).

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};

use super::{
    hub::{Hub, WORD_TIME},
    peer::lock,
};
use crate::{answers::Answers, sqlgate::resultcache::Tables};

/// The most tables of one site in a word, and the most bytes of a name.
const MOST: usize = 64;
const MOST_BYTES: usize = 256;

#[derive(Debug, Default)]
pub struct Told {
    /// Held while the others are told, so that a word that a site changed never comes before its tables.
    telling: Mutex<()>,
    /// The servers that missed a word.
    missed: Mutex<BTreeSet<String>>,
    /// The start of each server that said such a word.
    says: Mutex<BTreeMap<String, u64>>,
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
    fn answers_of(&self, name: &str) -> Vec<Arc<Answers>> {
        self.pages(name).iter().filter_map(|shared| shared.relay()?.answers()).collect()
    }

    /// How many questions of the pages of an app got no answer on this server.
    pub(super) fn missed(&self, name: &str) -> u64 {
        self.answers_of(name).iter().map(|answers| answers.missed()).sum()
    }

    fn all_names(&self) -> Vec<String> {
        self.sites().map(|sites| sites.hosts()).unwrap_or_default()
    }

    /// Tells the others which tables the apps wrote since the last call, and waits until they know.
    pub fn tell_of_tables(&self) {
        let _one = lock(&self.told.telling);
        let mut word = String::new();
        for name in self.all_names() {
            for tables in self.answers_of(&name).iter().filter_map(|answers| answers.take_untold()) {
                word.push_str(&line(&name, &tables));
            }
        }
        for peer in self.partners() {
            let is_missed = lock(&self.told.missed).contains(&peer.id);
            if word.is_empty() && !is_missed {
                continue;
            }
            let is_there = peer.is_up() && !peer.is_doubtful();
            let text = format!("written {}\n{}", self.boot(), if is_missed { "* all\n" } else { &word });
            let told = is_there && peer.ask(self.key(), &text, 1024, WORD_TIME).is_ok();
            let mut missed = lock(&self.told.missed);
            if told {
                missed.remove(&peer.id);
            } else {
                missed.insert(peer.id.clone());
            }
        }
    }

    /// Another server says which tables were written there.
    pub fn tables_written(&self, id: &str, boot: u64, body: &str) {
        for (name, tables) in body.lines().filter_map(parsed) {
            let names = if name == "*" { self.all_names() } else { vec![name.to_string()] };
            for name in names {
                self.answers_of(&name).iter().for_each(|answers| drop(answers.heard(&tables)));
            }
        }
        lock(&self.told.says).insert(id.to_string(), boot);
    }

    /// Something was written to `name` on the server `id`, or it was away: when it does not say what, every table counts.
    pub(super) fn wrote_elsewhere(&self, id: &str, boot: Option<u64>, name: &str) {
        if boot.is_none() || lock(&self.told.says).get(id).copied() != boot {
            self.answers_of(name).iter().for_each(|answers| drop(answers.heard(&Tables::Unknown)));
        }
    }

    /// A server answers again after it was away.
    pub(super) fn is_back(&self, id: &str) {
        self.all_names().iter().for_each(|name| self.wrote_elsewhere(id, None, name));
    }
}

#[cfg(test)]
#[path = "tables_test.rs"]
mod tests;

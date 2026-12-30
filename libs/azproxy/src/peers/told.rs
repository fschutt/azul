//! What the servers of a network tell each other about changes ([`super::changes`]), each with a number of its own ([`super::numbers`]).
//!
//! `changed ORIGIN BOOT FIRST LAST` and a line for each number goes to every server at once: about the tables that an app wrote, for the kept
//! answers ([`crate::answers`]), once a second and after each request that changes something; and after such a request that the pages of the
//! site are old. The visitor who made it gets his answer when the others have said that they know, or after [`WORD_TIME`].
//!
//! Every report about how a server stands says its last number. Who sees there that something is missing asks for it: `missed BOOT FIRST LAST`
//! is answered with the word itself, or with `gone` when the server has the lines no more. Then, and when there is no answer, everything that
//! is kept counts as old once.
//!
//! This is the way of [`NetworkPages::Shared`]. A server whose report says no last number hears of the same changes by counts ([`super::tables`]),
//! and what it says is heard so. Every server reads the words of both ways, whatever its own is: they only ever make something old.

use std::{
    collections::{BTreeSet, HashSet},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::Instant,
};

use super::{
    changes::{Change, Changes, Heard, What},
    health::{Report, Tells},
    hub::{Hub, WORD_TIME},
    numbers::{Gap, Seen, Word, MOST_LINES, MOST_LINE_BYTES},
    pass::MOST_QUESTION,
    peer::{lock, Peer},
    seat::Place,
};
use crate::{answers::Hears, config::NetworkPages, mayhave::OfNetwork, sqlgate::resultcache::Tables};

/// The most pieces that are asked for to fill one gap: more than a server keeps.
const MOST_PIECES: usize = 8;
/// What the others hear of a change of a site that is not of the network: a line about a site that no server has.
static OF_ANOTHER_SITE: &str = "- s";
/// More than the first line of a word takes.
const MOST_HEAD: usize = 1_024;

/// The changes as this server knows them, and its own words that are on their way.
#[derive(Debug)]
pub struct ToldInNumbers {
    changes: Mutex<Changes>,
    /// The first numbers of the words that not every server has confirmed yet.
    on_the_way: Mutex<BTreeSet<u64>>,
    arrived: Condvar,
}

impl ToldInNumbers {
    pub fn new(own: &str, boot: u64) -> ToldInNumbers {
        ToldInNumbers { changes: Mutex::new(Changes::new(own, boot)), on_the_way: Mutex::default(), arrived: Condvar::new() }
    }
}

/// How this server tells another one what changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Way {
    Counts,
    Numbers,
}

/// What a request that ended did to the pages of a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pages<'a> {
    /// They are old: it changed something.
    Old(&'a str),
    AsTheyWere,
}

/// What another server said to a question about the changes.
enum Reply {
    Yes(Vec<u8>),
    /// It does not know the word, or not what was asked for.
    No,
    Silent,
}

/// What came of the question for the lines that are missing here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
enum Filled {
    All,
    /// The server has them no more, says something else, or says nothing.
    Lost,
}

/// Whether a server may have the site `name`: also one that did not say yet.
fn may_have(peer: &Peer, name: &str) -> bool {
    peer.report().is_none_or(|report| report.cut || report.site(name).is_some())
}

/// The texts of a word, each no longer than a question between servers may be.
fn pieces(word: &Word) -> Vec<String> {
    let (mut out, mut first, mut lines, mut bytes) = (Vec::new(), word.first, Vec::new(), 0);
    let mut cut = |first: &mut u64, lines: &mut Vec<String>| {
        let piece = Word { origin: Arc::clone(&word.origin), boot: word.boot, first: *first, lines: std::mem::take(lines) };
        *first += piece.lines.len() as u64;
        out.push(piece.text());
    };
    for line in &word.lines {
        if bytes + line.len() + 1 > MOST_QUESTION - MOST_HEAD {
            cut(&mut first, &mut lines);
            bytes = 0;
        }
        bytes += line.len() + 1;
        lines.push(line.clone());
    }
    cut(&mut first, &mut lines);
    out
}

/// A word that is noted here and that the others are to be told. It is on its way until this is dropped, however the telling ends.
#[must_use]
struct Outgoing<'a> {
    told: &'a ToldInNumbers,
    word: Word,
}

impl Drop for Outgoing<'_> {
    fn drop(&mut self) {
        lock(&self.told.on_the_way).remove(&self.word.first);
        self.told.arrived.notify_all();
    }
}

impl Hub {
    fn changes(&self) -> MutexGuard<'_, Changes> {
        lock(&self.numbered.changes)
    }

    /// How this server tells, for its report.
    pub(super) fn tells(&self) -> Tells {
        match self.network_pages() {
            NetworkPages::Own => Tells::Counts,
            NetworkPages::Shared => Tells::Numbers(self.changes().numbers().says().1),
        }
    }

    /// How `peer` is told: in numbers when both do so.
    pub(super) fn way_to(&self, peer: &Peer) -> Way {
        match (self.network_pages(), peer.report().map(|report| report.tells)) {
            (NetworkPages::Shared, Some(Tells::Numbers(_))) => Way::Numbers,
            (NetworkPages::Shared, Some(Tells::Counts) | None) | (NetworkPages::Own, _) => Way::Counts,
        }
    }

    /// What is known here now. A copy that is not old after this call has everything in it that this says: what a server is told is noted at
    /// its pages and answers before it counts as known.
    #[must_use]
    pub fn seen(&self) -> Seen {
        self.changes().seen()
    }

    /// Asks the changes something, with none of them coming in between.
    pub(crate) fn of_changes<T>(&self, ask: impl FnOnce(&Changes) -> T) -> T {
        ask(&self.changes())
    }

    /// Whether every server that may write to the app `name` answers. One that is silent may have written something. A server that was taken off the
    /// list is none of them, and neither is one that does not have the site.
    pub fn hears(&self, name: &str) -> Hears {
        let writes = |peer: &Arc<Peer>| match self.place(name) {
            Place::Here => false,
            Place::There(id) => peer.id == id,
            Place::Any | Place::Open | Place::Stuck(_) => may_have(peer, name),
        };
        self.hears_who(name, writes)
    }

    /// As [`Hub::hears`], for the database: the statements of a visitor go to it from the server he is at, also where the app runs on one server.
    pub fn hears_everyone(&self, name: &str) -> Hears {
        self.hears_who(name, |peer| may_have(peer, name))
    }

    /// At how many servers the app `name` may run at the same time, this one among them: they share what its database takes.
    #[must_use]
    pub fn sharers(&self, name: &str) -> usize {
        match self.place(name) {
            Place::Here | Place::There(_) => 1,
            Place::Any | Place::Open | Place::Stuck(_) => 1 + self.partners(name).iter().filter(|peer| may_have(peer, name)).count(),
        }
    }

    fn hears_who(&self, name: &str, writes: impl Fn(&Arc<Peer>) -> bool) -> Hears {
        if self.partners(name).iter().filter(|peer| writes(peer)).all(|peer| peer.is_up() && !peer.is_doubtful()) { Hears::All } else { Hears::NotAll }
    }

    /// Notes the changes that `find` finds here, and the last number that is known then. Nobody else finds nothing to tell while this one has them in
    /// his hands.
    fn noted(&self, find: impl FnOnce() -> Vec<Change>) -> (Option<Outgoing<'_>>, u64) {
        let told = &self.numbered;
        let mut on_the_way = lock(&told.on_the_way);
        let lines = find();
        let mut changes = self.changes();
        let word = changes.note(&lines);
        on_the_way.extend(word.as_ref().map(|word| word.first));
        (word.map(|word| Outgoing { told, word }), changes.numbers().says().1)
    }

    fn send(&self, outgoing: Option<Outgoing<'_>>) {
        if let Some(outgoing) = outgoing {
            pieces(&self.for_others(outgoing.word.clone())).iter().for_each(|piece| self.tell_all(piece));
        }
    }

    /// The word as the others hear it. The changes of all sites here are numbered together, and the ones of a site that is not of the network keep their numbers and say
    /// nothing else: with a number that is missing the others would ask for it.
    fn for_others(&self, word: Word) -> Word {
        let told = |line: String| match Change::read(&line).site.as_str() {
            "*" => line,
            site => match self.of_network_now(site) {
                OfNetwork::Yes => line,
                OfNetwork::No => OF_ANOTHER_SITE.to_string(),
                // The others must not keep an old page of a site of the network. Its name is not said.
                OfNetwork::NotRead => Change::all("*").line(),
            },
        };
        let lines = word.lines.into_iter().map(told).collect();
        Word { lines, ..word }
    }

    /// Waits until the others know every word up to the number `last`, whoever tells it.
    fn arrived(&self, last: u64) {
        let until = Instant::now() + WORD_TIME;
        let mut on_the_way = lock(&self.numbered.on_the_way);
        while on_the_way.first().is_some_and(|first| *first <= last) {
            let Some(left) = until.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else { return };
            on_the_way = self.numbered.arrived.wait_timeout(on_the_way, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    /// Tells the others what the apps wrote since the last call, and when all of them know it that `pages` are old: a server that makes such a page
    /// may have the app of any other one answer, and none of them may do so from an old answer of the database. What another thread took to tell is
    /// waited for as well: the visitor of this one may have written it.
    pub(super) fn tell_of_changes(&self, pages: Pages<'_>) {
        // For the servers that go by counts: whoever finds nothing to tell must not go on before them while another one has it in his hands.
        let _one = self.peers().iter().any(|peer| self.way_to(peer) == Way::Counts).then(|| lock(&self.told.telling));
        let mut written = Vec::new();
        let (tables, last) = self.noted(|| {
            written = self.untold();
            written.iter().map(|(name, tables)| Change { site: name.clone(), what: What::Tables(tables.clone()) }).collect()
        });
        self.send(tables);
        self.tell_tables(&written);
        self.arrived(last);
        match pages {
            Pages::Old(name) => self.send(self.noted(|| vec![Change { site: name.to_string(), what: What::Shown }]).0),
            Pages::AsTheyWere => {}
        }
    }

    /// Something that only this server knows made everything old that is kept of the app `name` (its owner asked for new pages, it has another
    /// database): `mark` marks it here. The number of it comes first: from then on no page is taken from a server that made it before. The others hear
    /// of it last, and make their pages again too.
    pub fn everything_changed(&self, name: &str, mark: impl FnOnce()) {
        let outgoing = match self.network_pages() {
            NetworkPages::Own => None,
            NetworkPages::Shared => self.noted(|| vec![Change::all(name)]).0,
        };
        mark();
        self.send(outgoing);
    }

    /// Asks `peer` something about the changes, and reads the first word of what it says.
    fn reply_of(&self, peer: &Arc<Peer>, question: &str, most: usize) -> Reply {
        match peer.ask(question, most, WORD_TIME) {
            Ok((said, body)) => match said.as_str() {
                "ok" => Reply::Yes(body),
                _ => Reply::No,
            },
            Err(_) => Reply::Silent,
        }
    }

    /// Tells the others that number their changes something, all of them at once, and waits until each has said that he has it. One that missed its
    /// last answer is not waited for: its next look at this server says what it missed.
    fn tell_all(&self, word: &str) {
        let told: Vec<Arc<Peer>> = self.peers().into_iter().filter(|peer| peer.is_up() && !peer.is_doubtful() && self.way_to(peer) == Way::Numbers).collect();
        // A fault of this program at one of them counts as no answer.
        let tell = |peer: &Arc<Peer>| match azlin_contain::on_this_thread(|| self.reply_of(peer, word, 1024)).unwrap_or(Reply::Silent) {
            Reply::Yes(_) => {}
            // Also one that was started again meanwhile with a version that knows no numbers: it is told by counts from now on, and first that it
            // missed something.
            Reply::No | Reply::Silent => {
                lock(&self.told.missed).insert(peer.id.clone());
                peer.look_soon();
            }
        };
        thread::scope(|scope| {
            for (at, peer) in told.iter().enumerate().skip(1) {
                let started = thread::Builder::new().name("azproxy-tell".to_string()).spawn_scoped(scope, move || tell(peer));
                if started.is_err() {
                    // No thread to be had: they are told one after the other.
                    told[at..].iter().for_each(tell);
                    break;
                }
            }
            told.first().into_iter().for_each(tell);
        });
    }

    /// Notes at the pages and answers what another server told. The answers first: a page that is made after this finds no old one.
    fn apply(&self, heard: &Heard) {
        let written = |name: &str, tables: &Tables| self.answers_of(name).iter().for_each(|answers| answers.heard(tables));
        let mut old: HashSet<String> = HashSet::new();
        if heard.judge_all {
            old.extend(self.shared_names());
        }
        for change in &heard.changes {
            let names = match change.site.as_str() {
                "*" => self.shared_names(),
                name => match self.of_network_now(name) {
                    // To make something old once too often does no harm.
                    OfNetwork::Yes | OfNetwork::NotRead => vec![name.to_string()],
                    OfNetwork::No => continue,
                },
            };
            match &change.what {
                What::Tables(tables) => names.iter().for_each(|name| written(name, tables)),
                What::Row { table, .. } => names.iter().for_each(|name| written(name, &Tables::Known(vec![table.clone()]))),
                What::All => {
                    names.iter().for_each(|name| written(name, &Tables::Unknown));
                    old.extend(names);
                }
                What::Shown => old.extend(names),
                What::Page(path) => names.iter().flat_map(|name| self.pages(name)).for_each(|shared| {
                    shared.kept.stale(std::slice::from_ref(path));
                }),
            }
        }
        if heard.judge_all {
            self.shared_names().iter().for_each(|name| written(name, &Tables::Unknown));
        }
        old.iter().for_each(|name| self.mark_old(name));
    }

    /// Another server tells what changed there. Whoever asks for [`Hub::seen`] meanwhile waits: what he is told then is noted everywhere.
    pub fn hear(&self, word: &Word) {
        let mut changes = self.changes();
        let heard = changes.hear(word);
        self.apply(&heard);
    }

    /// The report of a server that numbers its changes. Returns what is missing of them here.
    pub(super) fn heard_in_numbers(&self, id: &str, report: &Report, last: u64) -> Option<Gap> {
        self.keep_counts(id, report);
        self.hear_of(id, report.boot, last)
    }

    fn hear_of(&self, id: &str, boot: u64, last: u64) -> Option<Gap> {
        let mut changes = self.changes();
        let judge_all = changes.hear_of(&Arc::from(id), boot, last);
        self.apply(&Heard { changes: Vec::new(), judge_all });
        changes.numbers().gaps().into_iter().find(|gap| *gap.origin == *id)
    }

    /// Asks for what is missing. When it does not come, everything is old once.
    pub(super) fn close(&self, peer: &Arc<Peer>, gap: Gap) {
        match self.fill(peer, gap) {
            Filled::All => {}
            Filled::Lost => self.give_up(&peer.id),
        }
    }

    fn fill(&self, peer: &Arc<Peer>, gap: Gap) -> Filled {
        let mut gap = gap;
        for _ in 0..MOST_PIECES {
            let question = format!("missed {} {} {}", gap.boot, gap.first, gap.last);
            let Reply::Yes(body) = self.reply_of(peer, &question, MOST_LINES * MOST_LINE_BYTES) else { return Filled::Lost };
            let word = String::from_utf8(body).ok().and_then(|text| Word::parse(&text));
            let Some(word) = word.filter(|word| *word.origin == *peer.id && word.boot == gap.boot && word.first == gap.first) else { return Filled::Lost };
            self.hear(&word);
            match self.of_changes(|changes| changes.numbers().gaps().into_iter().find(|gap| *gap.origin == *peer.id)) {
                None => return Filled::All,
                Some(next) => gap = next,
            }
        }
        Filled::Lost
    }

    /// What changed on the server `id` will not be known here any more: everything is old once.
    fn give_up(&self, id: &str) {
        let mut changes = self.changes();
        while let Some(gap) = changes.numbers().gaps().into_iter().find(|gap| *gap.origin == *id) {
            changes.give_up(&gap);
        }
        self.apply(&Heard { changes: Vec::new(), judge_all: true });
    }

    /// The servers of the network are other ones now, `had` were the ones before: nothing that is missing of one that left comes any more, and the
    /// pages that came from it are made again.
    pub(super) fn forget_who_left(&self, had: &[Arc<Peer>]) {
        let ids: HashSet<String> = self.peers().iter().map(|peer| peer.id.clone()).collect();
        self.changes().keep(|id| ids.contains(id));
        if had.iter().any(|peer| !ids.contains(&peer.id)) {
            self.all_names().iter().for_each(|name| self.mark_old(name));
        }
    }

    /// The lines of this server that another one missed, as a word; `None` when they are not here any more.
    pub(super) fn missed_by(&self, boot: u64, first: u64, last: u64) -> Option<Word> {
        let word = self.changes().numbers().missed(&Gap { origin: Arc::from(self.own()), boot, first, last });
        word.map(|word| self.for_others(word))
    }
}

#[cfg(test)]
#[path = "told_test.rs"]
mod tests;

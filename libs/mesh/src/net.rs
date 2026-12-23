//! All servers of a network as its list names them now, for programs that work with threads: a [`Peer`] for each, the questions that the crate answers itself,
//! the newest list from wherever it is, and a file from all that have it.

use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use crate::{
    fault::Fault,
    files::{self, Came, Getting, NoSource, NotFetched, Shelf, Source, Step, Unfinished},
    kept::{Kept, NotCompared, Trouble},
    link::Link,
    list::{News, Refused, Signed, MOST_BYTES},
    me::Me,
    peer::{lock, Peer, Question},
    Digest, Id,
};

/// How long another server has to answer a short question of the crate, and one for a piece of a file.
const SHORT: Duration = Duration::from_secs(10);
const LONG: Duration = Duration::from_secs(60);
/// The links on which one server is asked for pieces at the same moment.
const SOURCES: usize = 2;

#[derive(Debug, Default)]
struct Roster {
    /// The list from which `peers` was made.
    of: Option<Arc<Signed>>,
    peers: BTreeMap<Id, Arc<Peer>>,
}

/// Whether the servers that were asked have the list that is here. The owner must hear the last two: his change may be lost.
#[must_use]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Agreement {
    /// None has answered yet.
    #[default]
    NotCompared,
    Agree,
    /// Two changes were made at the same time, and one of them is lost: he looks at his servers and makes it again. It stays until the next change.
    LostChange,
    /// Another server has another list with the number of this one. It stays until the next change.
    Conflict { serial: u64 },
}

/// A network with this server in it.
#[derive(Debug)]
pub struct Net {
    me: Arc<Me>,
    kept: Arc<Kept>,
    network: String,
    /// The files that this server gives to the others.
    pub shelf: Shelf,
    roster: Mutex<Roster>,
    agreement: Mutex<Agreement>,
}

impl Net {
    #[must_use]
    pub fn new(me: Arc<Me>, kept: Arc<Kept>, network: &str) -> Net {
        Net { me, kept, network: network.to_string(), shelf: Shelf::default(), roster: Mutex::default(), agreement: Mutex::default() }
    }

    #[must_use]
    pub fn me(&self) -> &Arc<Me> {
        &self.me
    }

    #[must_use]
    pub fn kept(&self) -> &Arc<Kept> {
        &self.kept
    }

    #[must_use]
    pub fn network(&self) -> &str {
        &self.network
    }

    /// The other servers, in the order of their ids. One that the list names no more has no links from this moment on, one with other addresses is a new one.
    #[must_use]
    pub fn peers(&self) -> Vec<Arc<Peer>> {
        let held = self.kept.held().list().cloned();
        let mut roster = lock(&self.roster);
        let is_same = match (&roster.of, &held) {
            (Some(of), Some(held)) => Arc::ptr_eq(of, held),
            (None, None) => true,
            _ => false,
        };
        if !is_same {
            let mut before = std::mem::take(&mut roster.peers);
            for server in held.iter().flat_map(|held| &held.list().servers).filter(|server| server.id != *self.me.id()) {
                let peer = match before.remove(&server.id) {
                    Some(peer) if peer.name == server.name && peer.addresses == server.addresses => peer,
                    changed => {
                        changed.iter().for_each(|peer| peer.dismiss());
                        Arc::new(Peer::new(&self.network, server))
                    }
                };
                roster.peers.insert(server.id, peer);
            }
            before.values().for_each(|peer| peer.dismiss());
            roster.of = held;
        }
        roster.peers.values().cloned().collect()
    }

    #[must_use]
    pub fn peer(&self, id: &Id) -> Option<Arc<Peer>> {
        self.peers().into_iter().find(|peer| peer.id == *id)
    }

    pub fn agreement(&self) -> Agreement {
        *lock(&self.agreement)
    }

    /// Answers the questions of another server until the link ends. The ones of the crate (the list, files) are answered here, every other goes to `program`.
    pub fn serve(&self, link: &mut Link, wait: Duration, program: &mut dyn FnMut(&mut Link, Vec<u8>) -> Result<(), Fault>) -> Fault {
        if link.network() != self.network {
            return Fault::OtherNetwork;
        }
        link.serve(wait, &mut |link, question| match self.answer(&question) {
            Some((first, body)) => link.reply(first.as_bytes(), &body, b"", Instant::now() + LONG),
            None => program(link, question),
        })
    }

    /// The answer to a question of the crate: its first record and the body. `None` for a question of the program.
    #[must_use]
    pub fn answer(&self, question: &[u8]) -> Option<(&'static str, Vec<u8>)> {
        self.kept.answer(question).or_else(|| self.shelf.answer(&self.network, question))
    }

    /// Asks another server for a newer list and takes it. The program does it with every server now and then, and with the one that calls for the first time.
    ///
    /// # Errors
    ///
    /// [`NotCompared`].
    pub fn compare(&self, peer: &Arc<Peer>) -> Result<News, NotCompared> {
        let question = Question { words: &self.kept.question(), most: MOST_BYTES, wait: SHORT, may_repeat: true };
        let answer = peer.ask(&self.me, &question).map_err(NotCompared::Failed)?;
        let taken = self.kept.take(&answer);
        let mut agreement = lock(&self.agreement);
        *agreement = match (&taken, *agreement) {
            (Ok(News::Same), Agreement::NotCompared) | (Ok(News::Newer), _) => Agreement::Agree,
            (Ok(News::LostChange), _) => Agreement::LostChange,
            (Err(NotCompared::Trouble(Trouble::Refused(Refused::Conflict { serial }))), _) => Agreement::Conflict { serial: *serial },
            (Ok(News::Same) | Err(_), before) => before,
        };
        taken
    }

    /// Fetches the file `id` to the place `to`, from every server of `from` at the same time, until `deadline` at the latest. The servers that fetch it as well
    /// get the pieces that are here meanwhile. Stopped or failed, it goes on from where it was with the next call.
    ///
    /// # Errors
    ///
    /// Why it is not there: a reason of each server, or the disk.
    pub fn fetch(&self, id: &Digest, to: &Path, from: &[Arc<Peer>], deadline: Instant) -> Result<(), NotFetched> {
        let mut reasons = Reasons::default();
        let sheet = from.iter().find_map(|peer| {
            let question = Question { words: &files::ask_sheet(id), most: files::MOST_SHEET, wait: SHORT, may_repeat: true };
            let sheet = peer.ask(&self.me, &question).map_err(NoSource::Failed).and_then(|answer| files::sheet_in(id, &answer));
            sheet.map_err(|why| reasons.note(&peer.name, why)).ok()
        });
        let Some(sheet) = sheet else { return Err(NotFetched::From(reasons.0)) };
        let getting = Arc::new(Getting::new(sheet, to, self.me.id()).map_err(|error| NotFetched::Disk(to.to_path_buf(), error))?);
        self.shelf.put_coming(&self.network, &getting);
        let ends: Vec<Result<(), NotFetched>> = thread::scope(|threads| {
            let sources: Vec<_> = from.iter().flat_map(|peer| std::iter::repeat_n(peer, SOURCES)).map(|peer| (peer, threads.spawn(|| self.source(peer, &getting, deadline)))).collect();
            sources.into_iter().map(|(peer, source)| source.join().unwrap_or_else(|_| Err(NotFetched::From(vec![(peer.name.clone(), NoSource::Ended)])))).collect()
        });
        match getting.finish() {
            Ok(()) => {
                self.shelf.put_whole(&self.network, &getting);
                return Ok(());
            }
            Err(Unfinished::Disk(path, error)) => {
                self.shelf.take_off(&self.network, id);
                return Err(NotFetched::Disk(path, error));
            }
            Err(Unfinished::Missing { .. }) => self.shelf.take_off(&self.network, id),
        }
        for end in ends {
            match end {
                Ok(()) => {}
                Err(disk @ NotFetched::Disk(..)) => return Err(disk),
                Err(NotFetched::From(more)) => more.into_iter().for_each(|(name, why)| reasons.note(&name, why)),
            }
        }
        Err(NotFetched::From(reasons.0))
    }

    fn source(&self, peer: &Arc<Peer>, getting: &Arc<Getting>, deadline: Instant) -> Result<(), NotFetched> {
        let leave = |why| NotFetched::From(vec![(peer.name.clone(), why)]);
        let mut source = Source::new(Arc::clone(getting));
        let mut came = Came::Nothing;
        loop {
            let step = source.next(came).map_err(|error| getting.disk(error))?;
            let left = deadline.checked_duration_since(Instant::now()).ok_or_else(|| leave(NoSource::Late))?;
            came = match step {
                Step::Ask(words) => {
                    let question = Question { words: &words, most: Step::MOST, wait: LONG.min(left), may_repeat: true };
                    match peer.ask(&self.me, &question) {
                        Ok(reply) => Came::Reply(reply),
                        Err(failed) => Came::Failed(failed),
                    }
                }
                Step::Wait(rest) => {
                    thread::sleep(rest.min(left));
                    Came::Nothing
                }
                Step::Whole => return Ok(()),
                Step::Leave(why) => return Err(leave(why)),
            };
        }
    }
}

/// The last reason of each server, by name.
#[derive(Default)]
struct Reasons(Vec<(String, NoSource)>);

impl Reasons {
    fn note(&mut self, name: &str, why: NoSource) {
        match self.0.iter_mut().find(|(have, _)| have == name) {
            Some(held) => held.1 = why,
            None => self.0.push((name.to_string(), why)),
        }
    }
}

#[cfg(test)]
#[path = "net_test.rs"]
mod tests;

//! All servers of a network as its list names them now, for programs that work with threads: a [`Peer`] for each, the questions that the crate answers itself,
//! the newest list from wherever it is, and a file from all that have it.

use std::{
    collections::BTreeMap,
    io,
    path::Path,
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use crate::{
    files::{self, Getting, Shelf, Source, Step},
    kept::{Kept, Trouble},
    link::Link,
    list::{News, Refused, Signed, MOST_BYTES},
    me::Me,
    peer::{lock, Failed, Peer, Question},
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

/// A network with this server in it.
#[derive(Debug)]
pub struct Net {
    me: Arc<Me>,
    kept: Arc<Kept>,
    network: String,
    /// The files that this server gives to the others.
    pub shelf: Shelf,
    roster: Mutex<Roster>,
    warning: Mutex<Option<String>>,
}

impl Net {
    #[must_use]
    pub fn new(me: Arc<Me>, kept: Arc<Kept>, network: &str) -> Net {
        Net { me, kept, network: network.to_string(), shelf: Shelf::default(), roster: Mutex::default(), warning: Mutex::default() }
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
        let held = self.kept.held();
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

    /// What the owner must hear about his list: two changes at once. It stays until a newer list comes without one.
    #[must_use]
    pub fn warning(&self) -> Option<String> {
        self.warning.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Answers the questions of another server until the link ends. The ones of the crate (the list, files) are answered here, every other goes to `program`.
    pub fn serve(&self, link: &mut Link, wait: Duration, program: &mut dyn FnMut(&mut Link, Vec<u8>) -> io::Result<()>) -> io::Error {
        if link.network() != self.network {
            return io::Error::new(io::ErrorKind::InvalidInput, "the link is one of another network");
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
    /// No answer, or [`Trouble`] with what it gave.
    pub fn compare(&self, peer: &Arc<Peer>) -> Result<News, String> {
        let question = Question { words: &self.kept.question(), most: MOST_BYTES, wait: SHORT, may_repeat: true };
        let answer = peer.ask(&self.me, &question).map_err(|failed| failed.to_string())?;
        let taken = self.kept.take(&answer);
        let warning = match &taken {
            Ok(News::Same) => return Ok(News::Same),
            Ok(News::Newer) => None,
            Ok(News::LostChange) => Some(format!("two changes of the network {} were made at the same time, and one of them is lost: look at its servers and make the change again", self.network)),
            Err(Trouble::Refused(refused @ Refused::Conflict { .. })) => Some(refused.to_string()),
            Err(trouble) => return Err(trouble.to_string()),
        };
        *lock(&self.warning) = warning;
        taken.map_err(|trouble| trouble.to_string())
    }

    /// Fetches the file `id` to the place `to`, from every server of `from` at the same time, until `deadline` at the latest. The servers that fetch it as well
    /// get the pieces that are here meanwhile. Stopped or failed, it goes on from where it was with the next call.
    ///
    /// # Errors
    ///
    /// Why it is not there: the last reason of a server, or the disk.
    pub fn fetch(&self, id: &Digest, to: &Path, from: &[Arc<Peer>], deadline: Instant) -> Result<(), String> {
        let sheet = from.iter().find_map(|peer| {
            let question = Question { words: &files::ask_sheet(id), most: files::MOST_SHEET, wait: SHORT, may_repeat: true };
            peer.ask(&self.me, &question).ok().and_then(|answer| files::sheet_in(id, &answer))
        });
        let sheet = sheet.ok_or("no server has the file")?;
        let getting = Arc::new(Getting::new(sheet, to, self.me.id()).map_err(|error| format!("{}: {error}", to.display()))?);
        self.shelf.put_coming(&self.network, &getting);
        let why = thread::scope(|threads| {
            let sources: Vec<_> = from.iter().flat_map(|peer| std::iter::repeat_n(peer, SOURCES)).map(|peer| threads.spawn(|| self.source(peer, &getting, deadline))).collect();
            sources.into_iter().filter_map(|source| source.join().unwrap_or_else(|_| Err("a thread ended".to_string())).err()).last()
        });
        match getting.finish() {
            Ok(()) => {
                self.shelf.put_whole(&self.network, &getting);
                Ok(())
            }
            Err(error) => {
                self.shelf.take_off(&self.network, id);
                Err(why.unwrap_or_else(|| error.to_string()))
            }
        }
    }

    fn source(&self, peer: &Arc<Peer>, getting: &Arc<Getting>, deadline: Instant) -> Result<(), String> {
        let mut source = Source::new(Arc::clone(getting));
        let mut answer = None;
        loop {
            let left = deadline.checked_duration_since(Instant::now()).ok_or("the file did not come in time")?;
            match source.next(answer.take()).map_err(|error| error.to_string())? {
                Step::Ask(words) => {
                    let question = Question { words: &words, most: Step::MOST, wait: LONG.min(left), may_repeat: true };
                    answer = Some(peer.ask(&self.me, &question).map_err(|failed: Failed| failed.to_string()));
                }
                Step::Wait(rest) => thread::sleep(rest.min(left)),
                Step::Whole => return Ok(()),
                Step::Leave(why) => return Err(format!("{}: {why}", peer.name)),
            }
        }
    }
}

#[cfg(test)]
#[path = "net_test.rs"]
mod tests;

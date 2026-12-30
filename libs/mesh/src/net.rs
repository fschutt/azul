//! All servers of a network as its list names them now, for programs that work with threads: a [`Peer`] for each, the questions that the crate answers itself,
//! the newest list from wherever it is, and a file from all that have it.
//!
//! A program makes one with [`Net::new`] and then asks the others for a newer list with [`Net::begin`]. What comes of that opens the [`Door`](crate::door::Door),
//! without which no link is answered. Which list each server has say [`Kept::rows`] and [`Kept::agreement`], with [`Me::id`].

use std::{
    collections::BTreeMap,
    path::Path,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use azul_crypto::sig::SigningKeys;
use rustls::crypto::CryptoProvider;

use crate::{
    door::{Begun, BEGIN_TIME},
    fault::Fault,
    files::{self, Came, Finished, Getting, NoSource, NotFetched, Rule, Shelf, Source, Step, Unfinished},
    kept::{news_of_both, Kept, Next, NotCompared, Theirs, MOST_ANSWER},
    link::Link,
    list::{Known, News},
    me::{Me, NoMe},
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
    of: Option<Arc<Known>>,
    peers: BTreeMap<Id, Arc<Peer>>,
}

/// Asks another server which list it has, takes a newer one, and gives it the one that is here when it is behind.
fn compare(me: &Me, kept: &Kept, peer: &Arc<Peer>) -> Result<News, Arc<NotCompared>> {
    let ask = |words: &[u8]| kept.take(&peer.id, peer.ask(me, &Question { words, most: MOST_ANSWER, wait: SHORT, may_repeat: true }));
    let first = ask(&kept.question())?;
    match &first.next {
        Next::Nothing => Ok(first.news),
        Next::Ask(more) => news_of_both(first.news, ask(more)),
    }
}

/// A network with this server in it.
#[derive(Debug)]
pub struct Net {
    me: Arc<Me>,
    kept: Arc<Kept>,
    /// The files that this server gives to the others.
    pub shelf: Shelf,
    roster: Mutex<Roster>,
}

impl Net {
    /// The network of the list `kept`, in which this server has the signing keys `keys`; `provider` does the TLS. The links are of the kind of that list and let
    /// in whom it names. `rule` says who may have which file of the [`Net::shelf`]. Nobody is asked and nobody is answered yet.
    ///
    /// # Errors
    ///
    /// [`NoMe`].
    pub fn new(keys: SigningKeys, provider: Arc<CryptoProvider>, kept: Arc<Kept>, rule: Rule) -> Result<Net, NoMe> {
        let me = Arc::new(Me::new(keys, provider, kept.members())?);
        Ok(Net { me, kept, shelf: Shelf::new(rule), roster: Mutex::default() })
    }

    /// Asks every other server for a newer list, for at most [`BEGIN_TIME`]: this one may have missed that somebody was taken out. When nobody answers it goes on
    /// with its own list, and [`Kept::agreement`] says so until the first contact. So servers that all start at the same moment do not wait for each other.
    pub fn begin(&self) -> Begun {
        let (peers, end) = (self.peers(), Instant::now() + BEGIN_TIME);
        let (says, said) = mpsc::channel();
        for peer in &peers {
            let (me, kept, peer, says) = (Arc::clone(&self.me), Arc::clone(&self.kept), Arc::clone(peer), says.clone());
            // drop: without a thread that server is one that was not asked, and its row says so
            drop(thread::Builder::new().spawn(move || {
                // drop: nobody listens any more when the time was over
                drop(says.send(compare(&me, &kept, &peer)));
            }));
        }
        drop(says);
        let mut answered = 0;
        while let Ok(compared) = said.recv_timeout(end.saturating_duration_since(Instant::now())) {
            answered += usize::from(compared.is_ok());
        }
        Begun::with(&self.kept, peers.len(), answered)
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
        self.kept.network()
    }

    /// The other servers, in the order of their ids. One that the list names no more has no links from this moment on, one with other addresses is a new one.
    #[must_use]
    pub fn peers(&self) -> Vec<Arc<Peer>> {
        let held = self.kept.held().known().cloned();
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
                        Arc::new(Peer::new(self.network(), server))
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

    /// Answers the questions of another server until the link ends. The ones of the crate (the list, files) are answered here, every other goes to `program`.
    pub fn serve(&self, link: &mut Link, wait: Duration, program: &mut dyn FnMut(&mut Link, Vec<u8>) -> Result<(), Fault>) -> Fault {
        if link.network() != self.network() {
            return Fault::OtherNetwork;
        }
        let from = *link.peer();
        link.serve(wait, &mut |link, question| match self.answer(&from, &question) {
            Some((first, body)) => link.reply(first.as_bytes(), &body, b"", Instant::now() + LONG),
            None => program(link, question),
        })
    }

    /// The answer to a question of the crate that came over the link of the server `from`: its first record and the body. `None` for a question of the program.
    /// A server that says it has a newer list wants a look ([`Peer::takes_look`]).
    #[must_use]
    pub fn answer(&self, from: &Id, question: &[u8]) -> Option<(&'static str, Vec<u8>)> {
        if let Some(answer) = self.kept.answer(from, question) {
            if self.kept.rows(self.me.id()).iter().any(|row| row.id == *from && matches!(row.theirs, Theirs::Newer { .. })) {
                self.peer(from).iter().for_each(|peer| peer.look_soon());
            }
            return Some(answer);
        }
        self.shelf.answer(self.network(), from, question)
    }

    /// Asks another server which list it has, takes a newer one, and gives it the one that is here when it is behind. The program does it with every server now
    /// and then, and with one that wants a look ([`Peer::takes_look`]).
    ///
    /// # Errors
    ///
    /// Why this server does not know which list the other one has.
    pub fn compare(&self, peer: &Arc<Peer>) -> Result<News, Arc<NotCompared>> {
        compare(&self.me, &self.kept, peer)
    }

    /// Fetches the file `id` of at most `most` bytes to the place `to`, from every server of `from` at the same time, until `deadline` at the latest. The servers that fetch it as well
    /// get the pieces that are here meanwhile. Stopped or failed, it goes on from where it was with the next call.
    ///
    /// # Errors
    ///
    /// Why it is not there: a reason of each server, its size, or the disk.
    pub fn fetch(&self, id: &Digest, to: &Path, most: u64, from: &[Arc<Peer>], deadline: Instant) -> Result<Finished, NotFetched> {
        let mut reasons = Reasons::default();
        let sheet = from.iter().find_map(|peer| {
            let question = Question { words: &files::ask_sheet(id), most: files::MOST_SHEET, wait: SHORT, may_repeat: true };
            let sheet = peer.ask(&self.me, &question).map_err(NoSource::Failed).and_then(|answer| files::sheet_in(id, &answer));
            sheet.map_err(|why| reasons.note(&peer.name, why)).ok()
        });
        let Some(sheet) = sheet else { return Err(NotFetched::From(reasons.0)) };
        if sheet.size() > most {
            return Err(NotFetched::TooLarge { size: sheet.size(), most });
        }
        let getting = Arc::new(Getting::new(sheet, to, self.me.id()).map_err(|error| NotFetched::Disk(to.to_path_buf(), error))?);
        self.shelf.put_coming(self.network(), &getting);
        let ends: Vec<Result<(), NotFetched>> = thread::scope(|threads| {
            let sources: Vec<_> = from.iter().flat_map(|peer| std::iter::repeat_n(peer, SOURCES)).map(|peer| (peer, threads.spawn(|| self.source(peer, &getting, deadline)))).collect();
            sources.into_iter().map(|(peer, source)| source.join().unwrap_or_else(|_| Err(NotFetched::From(vec![(peer.name.clone(), NoSource::Ended)])))).collect()
        });
        match getting.finish() {
            Ok(finished) => {
                self.shelf.put_whole(self.network(), &getting);
                return Ok(finished);
            }
            Err(Unfinished::Disk(path, error)) => {
                self.shelf.take_off(self.network(), id);
                return Err(NotFetched::Disk(path, error));
            }
            Err(Unfinished::Missing { .. }) => self.shelf.take_off(self.network(), id),
        }
        for end in ends {
            match end {
                Ok(()) => {}
                Err(own @ (NotFetched::Disk(..) | NotFetched::TooLarge { .. })) => return Err(own),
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

/// The links end with the network, also under a question to a server that says nothing: whoever waits there would keep it for as long as the question may take.
impl Drop for Net {
    fn drop(&mut self) {
        lock(&self.roster).peers.values().for_each(|peer| peer.dismiss());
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

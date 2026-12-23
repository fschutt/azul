//! Another server of the network as this one sees it: whether it is up, and the links to it. A question gets a link that waits, or a new one.

use std::{
    collections::HashMap,
    fmt, io,
    net::{Shutdown, SocketAddr, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
    },
    time::{Duration, Instant},
};

use crate::{
    answer::{Answer, Sent, Why},
    link::{call, Link},
    list::Server,
    me::Me,
    record::{Reply, MOST_RECORD},
    standing::Standing,
    Id,
};

/// The links to one server that wait for the next question at most; more are closed after their question.
pub const MOST_IDLE: usize = 64;
/// How long a link waits for the next question. The other side waits longer ([`ANSWERER_WAITS`]), so it is not the one that ends it.
pub const CALLER_WAITS: Duration = Duration::from_secs(45);
pub const ANSWERER_WAITS: Duration = Duration::from_secs(60);
/// The links that are opened to one server at the same moment. More questions wait for one of them, or for a link that comes back: who brings
/// questions about (a visitor of a site) must not choose how many handshakes a server has to do.
pub const MOST_OPENING: usize = 8;
/// The time a server has to take a connection, and to end the handshake; ten times as long in the tests of the crate, whose arithmetic is not optimized.
pub const CONNECT_TIME: Duration = Duration::from_millis(if cfg!(test) { 15_000 } else { 1_500 });
pub const HANDSHAKE_TIME: Duration = Duration::from_millis(if cfg!(test) { 30_000 } else { 3_000 });

/// Why a question has no answer.
#[derive(Debug)]
pub enum Failed {
    /// Nobody listens at its addresses, or no way leads there: this counts against the server. It has not got the question.
    Unreachable(String),
    /// There is no link for another reason: its places are taken, the time was too short, this server has no socket left. It has not got the question.
    NoLink(String),
    /// The question went out and no whole answer came back: the server may have done what it was asked for.
    NoAnswer(io::Error),
}

impl Failed {
    /// Whether the server has certainly not got the question, so that it can be put again, here or to another one.
    #[must_use]
    pub const fn was_not_asked(&self) -> bool {
        matches!(self, Failed::Unreachable(_) | Failed::NoLink(_))
    }
}

impl fmt::Display for Failed {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failed::Unreachable(why) | Failed::NoLink(why) => out.write_str(why),
            Failed::NoAnswer(error) => write!(out, "no answer: {error}"),
        }
    }
}

impl std::error::Error for Failed {}

impl<T> From<Failed> for Answer<T> {
    fn from(failed: Failed) -> Answer<T> {
        let (sent, code) = match &failed {
            Failed::Unreachable(_) => (Sent::No, "unreachable"),
            Failed::NoLink(_) => (Sent::No, "no-link"),
            Failed::NoAnswer(error) if error.kind() == io::ErrorKind::TimedOut => (Sent::Maybe, "timeout"),
            Failed::NoAnswer(_) => (Sent::Maybe, "link-lost"),
        };
        Answer::NoAnswer { sent, why: Why::new(code, failed.to_string()) }
    }
}

/// The failure of a question that was put a second time, after the first try ended with `first`: what went out then stays sent, also when there is no link now.
fn after(first: &io::Error, second: Failed) -> Failed {
    Failed::NoAnswer(match second {
        Failed::Unreachable(why) | Failed::NoLink(why) => io::Error::new(first.kind(), format!("{first}, and then no link: {why}")),
        Failed::NoAnswer(error) => error,
    })
}

/// A question.
#[derive(Clone, Copy, Debug)]
pub struct Question<'a> {
    pub words: &'a [u8],
    /// The most bytes of the body of the answer, and how long all of it may take.
    pub most: usize,
    pub wait: Duration,
    /// Whether it does no harm when the server gets it twice. Only then it is put again on a new link after one that had waited broke under it.
    pub may_repeat: bool,
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether the error of a connection says that nobody is there.
fn nobody_there(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::ConnectionRefused | io::ErrorKind::HostUnreachable | io::ErrorKind::NetworkUnreachable | io::ErrorKind::TimedOut | io::ErrorKind::AddrNotAvailable)
}

fn gone() -> Failed {
    Failed::NoLink("it is no server of the network any more".to_string())
}

/// A place among the links that are being opened; free again when this is dropped.
struct Opening<'a>(&'a Peer);

impl Drop for Opening<'_> {
    fn drop(&mut self) {
        *lock(&self.0.opening) -= 1;
        self.0.bell.notify_one();
    }
}

/// Another server of a network.
#[derive(Debug)]
pub struct Peer {
    pub name: String,
    pub id: Id,
    pub network: String,
    pub addresses: Vec<SocketAddr>,
    standing: Mutex<Standing>,
    /// Why the last question about its health failed.
    problem: Mutex<Option<String>>,
    /// The links that wait: number, link, since when.
    idle: Mutex<Vec<(u64, Link, Instant)>>,
    /// The link of the health question.
    health: Mutex<Option<Lease>>,
    /// How many links are being opened, and the bell for the questions that wait for one of them or for one that comes back.
    opening: Mutex<usize>,
    bell: Condvar,
    /// The signed list names it no more: no link is opened to it again.
    gone: AtomicBool,
    /// Something on a link to it went wrong: it is asked how it stands at once, not at the next turn.
    soon: AtomicBool,
    /// The sockets of all links, to end them when the server is down or no member any more.
    open: Mutex<HashMap<u64, TcpStream>>,
    /// How many links were opened so far; each has its number.
    links: AtomicU64,
}

/// A link in use. It goes back to the ones that wait with [`Lease::done`]; dropped, it is closed.
#[derive(Debug)]
pub struct Lease {
    peer: Arc<Peer>,
    number: u64,
    link: Option<Link>,
    /// Whether it waited in the pool: the other side may have gone since.
    pub reused: bool,
}

impl Lease {
    /// # Errors
    ///
    /// A closed link.
    pub fn link(&mut self) -> io::Result<&mut Link> {
        self.link.as_mut().ok_or_else(|| io::ErrorKind::NotConnected.into())
    }

    /// The question was answered to its end: the link can carry the next one.
    pub fn done(mut self) {
        let Some(link) = self.link.take() else { return };
        let mut idle = lock(&self.peer.idle);
        if !link.is_due() && idle.len() < MOST_IDLE && lock(&self.peer.open).contains_key(&self.number) {
            idle.push((self.number, link, Instant::now()));
            drop(idle);
            self.peer.ring();
        } else {
            drop(idle);
            lock(&self.peer.open).remove(&self.number);
        }
    }

    fn exchange(&mut self, question: &Question<'_>) -> io::Result<Reply> {
        self.link()?.ask(question.words, question.most, Instant::now() + question.wait)
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if self.link.is_some() {
            lock(&self.peer.open).remove(&self.number);
        }
    }
}

impl Peer {
    #[must_use]
    pub fn new(network: &str, server: &Server) -> Peer {
        Peer {
            name: server.name.clone(),
            id: server.id,
            network: network.to_string(),
            addresses: server.addresses.clone(),
            standing: Mutex::default(),
            problem: Mutex::default(),
            idle: Mutex::default(),
            health: Mutex::default(),
            opening: Mutex::default(),
            bell: Condvar::new(),
            gone: AtomicBool::new(false),
            soon: AtomicBool::new(false),
            open: Mutex::default(),
            links: AtomicU64::new(0),
        }
    }

    #[must_use]
    pub fn standing(&self) -> Standing {
        lock(&self.standing).clone()
    }

    /// Why it did not answer the last question about its health; `None` when it did, or was not asked yet.
    #[must_use]
    pub fn problem(&self) -> Option<String> {
        lock(&self.problem).clone()
    }

    /// Notes whether the server answered the question about its health; returns the new state when it changed. A server that went down loses its links, so
    /// a question that waits on one ends now and can be put elsewhere.
    pub fn note(&self, result: Result<(), String>, now: u64) -> Option<bool> {
        let changed = lock(&self.standing).note(result.is_ok(), now);
        *lock(&self.problem) = result.err();
        if changed == Some(false) {
            self.cut();
        }
        changed
    }

    /// It is no server of the network any more: its links end, and none is opened again, also by a question that is on its way.
    pub fn dismiss(&self) {
        self.gone.store(true, Ordering::SeqCst);
        self.cut();
        // The kept link holds this server itself: it is let go, or neither would ever end. A question that runs lets it go itself.
        if let Ok(mut kept) = self.health.try_lock() {
            let link = kept.take();
            drop(kept);
            drop(link);
        }
    }

    #[must_use]
    pub fn is_gone(&self) -> bool {
        self.gone.load(Ordering::SeqCst)
    }

    /// Has it asked how it stands at once. What happens to one question never counts against a server by itself: whoever brings questions about would
    /// take servers out of the network with ones that fail.
    pub fn look_soon(&self) {
        self.soon.store(true, Ordering::SeqCst);
    }

    /// Whether it is to be asked now; asking takes the wish away.
    #[must_use]
    pub fn takes_look(&self) -> bool {
        self.soon.swap(false, Ordering::SeqCst)
    }

    /// Ends all links.
    pub fn cut(&self) {
        lock(&self.idle).clear();
        for (_, socket) in lock(&self.open).drain() {
            // drop: it fails when the other side has closed the link already, and closed is what it shall be
            let _ = socket.shutdown(Shutdown::Both);
        }
    }

    /// Closes the links that waited longer than [`CALLER_WAITS`]: the other side has let them go or will do so.
    pub fn drop_old_links(&self) {
        let mut idle = lock(&self.idle);
        let (stay, old): (Vec<_>, Vec<_>) = std::mem::take(&mut *idle).into_iter().partition(|(_, _, since)| since.elapsed() < CALLER_WAITS);
        *idle = stay;
        drop(idle);
        let mut open = lock(&self.open);
        for (number, _, _) in &old {
            open.remove(number);
        }
    }

    /// The links that are open, those of them that wait, and all that were opened since the start.
    #[must_use]
    pub fn link_counts(&self) -> (usize, usize, u64) {
        let idle = lock(&self.idle).len();
        (lock(&self.open).len(), idle, self.links.load(Ordering::Relaxed))
    }

    /// Wakes one question that waits for a link. The lock is taken so that none is woken between its look and its wait.
    fn ring(&self) {
        drop(lock(&self.opening));
        self.bell.notify_one();
    }

    /// A link that waits (unless `fresh`), or a new one; when [`MOST_OPENING`] are being opened, the first that is to be had.
    ///
    /// # Errors
    ///
    /// [`Failed::Unreachable`] or [`Failed::NoLink`].
    pub fn lease(self: &Arc<Peer>, me: &Me, fresh: bool) -> Result<Lease, Failed> {
        let deadline = Instant::now() + CONNECT_TIME + HANDSHAKE_TIME;
        loop {
            if self.is_gone() {
                return Err(gone());
            }
            // The one that waited the shortest is taken, so that the others run out of their time when there is little to do.
            while let Some((number, mut link, since)) = if fresh { None } else { let next = lock(&self.idle).pop(); next } {
                if since.elapsed() < CALLER_WAITS && !link.is_due() && !link.is_stale() {
                    return Ok(Lease { peer: Arc::clone(self), number, link: Some(link), reused: true });
                }
                lock(&self.open).remove(&number);
            }
            let mut opening = lock(&self.opening);
            if *opening < MOST_OPENING {
                *opening += 1;
                break;
            }
            // A link that came back since the look above rang before this lock was taken: it is looked for again without a wait.
            if !fresh && !lock(&self.idle).is_empty() {
                continue;
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else {
                return Err(Failed::NoLink("too many questions wait for a link to it".to_string()));
            };
            drop(self.bell.wait_timeout(opening, left).unwrap_or_else(PoisonError::into_inner));
        }
        let _place = Opening(self);
        self.connect(me)
    }

    /// A new link, over the first of its addresses that takes one.
    fn connect(self: &Arc<Peer>, me: &Me) -> Result<Lease, Failed> {
        let mut last = Failed::Unreachable("the signed list names no address of this server".to_string());
        for address in &self.addresses {
            match self.connect_to(address, me) {
                Ok(lease) => return Ok(lease),
                Err(why) => last = why,
            }
        }
        Err(last)
    }

    fn connect_to(self: &Arc<Peer>, address: &SocketAddr, me: &Me) -> Result<Lease, Failed> {
        let stream = TcpStream::connect_timeout(address, CONNECT_TIME).map_err(|error| if nobody_there(&error) { Failed::Unreachable(error.to_string()) } else { Failed::NoLink(error.to_string()) })?;
        let no_link = |error: io::Error| Failed::NoLink(error.to_string());
        stream.set_nodelay(true).map_err(no_link)?;
        let number = self.links.fetch_add(1, Ordering::Relaxed);
        lock(&self.open).insert(number, stream.try_clone().map_err(no_link)?);
        let opened = call(me, stream, &self.network, &self.id, Instant::now() + HANDSHAKE_TIME);
        // Taken off the list while the link was opened: `cut` may have run before this socket was there.
        let link = opened.map_err(no_link).and_then(|link| if self.is_gone() { Err(gone()) } else { Ok(link) });
        if link.is_err() {
            lock(&self.open).remove(&number);
        }
        link.map(|link| Lease { peer: Arc::clone(self), number, link: Some(link), reused: false })
    }

    /// Asks how the server stands, on a link that is kept for this question alone, so that no number of other questions can make it late.
    ///
    /// # Errors
    ///
    /// As [`Peer::ask`].
    pub fn ask_health(self: &Arc<Peer>, me: &Me, question: &Question<'_>) -> Result<Reply, Failed> {
        let mut kept = lock(&self.health);
        if self.is_gone() {
            *kept = None;
            return Err(gone());
        }
        let mut first = None;
        if let Some(mut lease) = kept.take().filter(|lease| lease.link.as_ref().is_some_and(|link| !link.is_due())) {
            match lease.exchange(question) {
                Ok(answer) => {
                    *kept = Some(lease);
                    return Ok(answer);
                }
                Err(error) => first = Some(error),
            }
        }
        // There was no link, or the server on the other side is a new one.
        let mut lease = self.connect(me).map_err(|why| match &first {
            Some(first) => after(first, why),
            None => why,
        })?;
        let answer = lease.exchange(question).map_err(Failed::NoAnswer)?;
        *kept = Some(lease);
        Ok(answer)
    }

    /// Puts a question and reads the whole answer.
    ///
    /// # Errors
    ///
    /// [`Failed`], which says whether the server may have got the question.
    pub fn ask(self: &Arc<Peer>, me: &Me, question: &Question<'_>) -> Result<Reply, Failed> {
        if question.words.len() > MOST_RECORD {
            return Err(Failed::NoLink("the question is too long".to_string()));
        }
        let mut lease = self.lease(me, false)?;
        let answer = match lease.exchange(question) {
            // A link that waited may have ended with the server on the other side; the server that is there now gets the question.
            Err(first) if question.may_repeat && lease.reused && first.kind() != io::ErrorKind::TimedOut => {
                drop(lease);
                lease = self.lease(me, true).map_err(|why| after(&first, why))?;
                lease.exchange(question)
            }
            answer => answer,
        };
        let answer = answer.map_err(Failed::NoAnswer)?;
        lease.done();
        Ok(answer)
    }
}

#[cfg(test)]
#[path = "peer_test.rs"]
mod tests;

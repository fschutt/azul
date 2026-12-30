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
    answer::{Answer, Cause, Net, Reason, Sent},
    fault::Fault,
    link::{call, Link},
    list::Server,
    me::Me,
    record::{Reply, MOST_RECORD},
    standing::{Change, Standing, Watch},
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
///
/// [`Failed::sent`] says whether the server may have got it.
#[must_use]
#[derive(Debug)]
pub enum Failed {
    /// The signed list names no address of this server.
    NoAddress,
    /// Nobody listens at its addresses, or no way leads there.
    Unreachable(io::Error),
    /// The signed list names it no more.
    Removed,
    /// Too many questions waited for a link to it.
    Busy,
    /// The question is longer than one may be.
    LongQuestion,
    /// This server has no socket for it.
    NoSocket(io::Error),
    /// Somebody took the connection, and it became no link.
    NoLink(Fault),
    /// The question went out and no whole answer came back: the server may have done what it was asked for.
    NoAnswer(Fault),
    /// The question went out on a link that waited and broke under it (`first`), and then there was no new link for it (`then`).
    Cut { first: Fault, then: Box<Failed> },
}

impl Failed {
    /// [`Sent::No`]: the server has certainly not got the question, so it can be put again, here or to another one.
    #[must_use]
    pub const fn sent(&self) -> Sent {
        match self {
            Failed::NoAddress | Failed::Unreachable(_) | Failed::Removed | Failed::Busy | Failed::LongQuestion | Failed::NoSocket(_) | Failed::NoLink(_) => Sent::No,
            Failed::NoAnswer(_) | Failed::Cut { .. } => Sent::Maybe,
        }
    }
}

impl fmt::Display for Failed {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failed::NoAddress => out.write_str("the signed list names no address of this server"),
            Failed::Unreachable(error) => write!(out, "nobody answers there: {error}"),
            Failed::Removed => out.write_str("it is no server of the network any more"),
            Failed::Busy => out.write_str("too many questions wait for a link to it"),
            Failed::LongQuestion => out.write_str("the question is too long"),
            Failed::NoSocket(error) => write!(out, "this server has no connection for it: {error}"),
            Failed::NoLink(fault) => write!(out, "no link: {fault}"),
            Failed::NoAnswer(fault) => write!(out, "no answer: {fault}"),
            Failed::Cut { first, then } => write!(out, "no answer: {first}, and then {then}"),
        }
    }
}

impl std::error::Error for Failed {}

impl<T, W: Cause> From<Failed> for Answer<T, W> {
    fn from(failed: Failed) -> Answer<T, W> {
        let text = failed.to_string();
        let why = match &failed {
            Failed::NoAddress | Failed::Unreachable(_) => Net::Unreachable,
            Failed::Removed | Failed::Busy | Failed::LongQuestion | Failed::NoSocket(_) | Failed::NoLink(_) => Net::NoLink,
            // An answer came: nobody has to ask whether the question arrived.
            Failed::NoAnswer(Fault::Odd(_)) => return Answer::NotKnown(Reason::new(Net::Unreadable.into(), text)),
            Failed::NoAnswer(Fault::Late) | Failed::Cut { first: Fault::Late, .. } => Net::TimedOut,
            Failed::NoAnswer(_) | Failed::Cut { .. } => Net::LinkLost,
        };
        Answer::NoAnswer { sent: failed.sent(), reason: Reason::new(why.into(), text) }
    }
}

/// The failure of a question that was put a second time, after the first try ended with `first`: what went out then stays sent, also when there is no link now.
fn after(first: Fault, second: Failed) -> Failed {
    match second.sent() {
        Sent::No => Failed::Cut { first, then: Box::new(second) },
        Sent::Maybe => second,
    }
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
    watch: Mutex<Watch>,
    /// The links that wait: number, link, since when.
    idle: Mutex<Vec<(u64, Link, Instant)>>,
    /// The link of the health question, with its number.
    health: Mutex<Option<(u64, Link)>>,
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
    /// [`Fault::Broken`].
    pub fn link(&mut self) -> Result<&mut Link, Fault> {
        self.link.as_mut().ok_or(Fault::Broken)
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

    /// The link itself, for the one place that keeps it. Not the lease: that one holds the server, and the two would keep each other for ever.
    fn into_kept(mut self) -> Option<(u64, Link)> {
        self.link.take().map(|link| (self.number, link))
    }

    fn exchange(&mut self, question: &Question<'_>) -> Result<Reply, Fault> {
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
            watch: Mutex::default(),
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

    pub fn standing(&self) -> Standing {
        if self.is_gone() { Standing::Removed } else { lock(&self.watch).standing().clone() }
    }

    /// Whether the next answers decide something ([`Watch::is_turning`]): it is asked again soon, not at the next turn.
    #[must_use]
    pub fn is_turning(&self, now: u64) -> bool {
        !self.is_gone() && lock(&self.watch).is_turning(now)
    }

    /// Notes what came of the question about its health; an answer that is not good is a failure ([`Fault::Odd`] when it cannot be read). A server that went down
    /// loses its links, so a question that waits on one ends now and can be put elsewhere.
    pub fn note(&self, result: Result<(), Failed>, now: u64) -> Change {
        let change = lock(&self.watch).note(result, now);
        match change {
            Change::Down => self.cut(),
            Change::Same | Change::Up => {}
        }
        change
    }

    /// It is no server of the network any more: its links end, and none is opened again, also by a question that is on its way.
    pub fn dismiss(&self) {
        self.gone.store(true, Ordering::SeqCst);
        self.cut();
        // A question that runs lets its link go itself, or the link goes with this server.
        if let Ok(mut kept) = self.health.try_lock() {
            *kept = None;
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
    /// [`Failed`]; the server has not got anything then.
    pub fn lease(self: &Arc<Peer>, me: &Me, fresh: bool) -> Result<Lease, Failed> {
        let deadline = Instant::now() + CONNECT_TIME + HANDSHAKE_TIME;
        loop {
            if self.is_gone() {
                return Err(Failed::Removed);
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
                return Err(Failed::Busy);
            };
            drop(self.bell.wait_timeout(opening, left).unwrap_or_else(PoisonError::into_inner));
        }
        let _place = Opening(self);
        self.connect(me)
    }

    /// A new link, over the first of its addresses that takes one.
    fn connect(self: &Arc<Peer>, me: &Me) -> Result<Lease, Failed> {
        let mut last = Failed::NoAddress;
        for address in &self.addresses {
            match self.connect_to(address, me) {
                Ok(lease) => return Ok(lease),
                Err(why) => last = why,
            }
        }
        Err(last)
    }

    fn connect_to(self: &Arc<Peer>, address: &SocketAddr, me: &Me) -> Result<Lease, Failed> {
        let stream = TcpStream::connect_timeout(address, CONNECT_TIME).map_err(|error| if nobody_there(&error) { Failed::Unreachable(error) } else { Failed::NoSocket(error) })?;
        stream.set_nodelay(true).map_err(Failed::NoSocket)?;
        let number = self.links.fetch_add(1, Ordering::Relaxed);
        lock(&self.open).insert(number, stream.try_clone().map_err(Failed::NoSocket)?);
        // Taken off the list while the socket was made: `dismiss` found no socket to end, and a silent server would keep this thread for the whole handshake.
        if self.is_gone() {
            lock(&self.open).remove(&number);
            return Err(Failed::Removed);
        }
        let opened = call(me, stream, &self.network, &self.id, Instant::now() + HANDSHAKE_TIME);
        // Taken off the list while the link was opened: `cut` may have run before this socket was there.
        let link = opened.map_err(Failed::NoLink).and_then(|link| if self.is_gone() { Err(Failed::Removed) } else { Ok(link) });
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
            return Err(Failed::Removed);
        }
        let mut first = None;
        if let Some((number, link)) = kept.take() {
            let is_due = link.is_due();
            // One that is due ends with its lease.
            let mut lease = Lease { peer: Arc::clone(self), number, link: Some(link), reused: true };
            if !is_due {
                match lease.exchange(question) {
                    Ok(answer) => {
                        *kept = lease.into_kept();
                        return Ok(answer);
                    }
                    Err(fault) => first = Some(fault),
                }
            }
        }
        // There was no link, or the server on the other side is a new one.
        let mut lease = self.connect(me).map_err(|why| match first {
            Some(first) => after(first, why),
            None => why,
        })?;
        let answer = lease.exchange(question).map_err(Failed::NoAnswer)?;
        *kept = lease.into_kept();
        Ok(answer)
    }

    /// Puts a question and reads the whole answer.
    ///
    /// # Errors
    ///
    /// [`Failed`], which says whether the server may have got the question.
    pub fn ask(self: &Arc<Peer>, me: &Me, question: &Question<'_>) -> Result<Reply, Failed> {
        if question.words.len() > MOST_RECORD {
            return Err(Failed::LongQuestion);
        }
        let mut lease = self.lease(me, false)?;
        let answer = match lease.exchange(question) {
            // A link that waited may have ended with the server on the other side; the server that is there now gets the question.
            Err(first) if question.may_repeat && lease.reused && !matches!(first, Fault::Late) => {
                drop(lease);
                lease = self.lease(me, true).map_err(|why| after(first, why))?;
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

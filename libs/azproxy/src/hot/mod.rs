//! The short way of a request: a few threads, one for each core, hold all connections that wait, and answer from memory whatever is there
//! ([`crate::kept`]). A request that needs more (a file from the disk, the app, a body) goes to a thread of its own, the way every request
//! went before, and its connection comes back here when it is answered.
//!
//! - [`poll`]: what a thread waits with. [`worker`]: the threads that hold the connections. [`shake`]: the threads that do the handshakes.
//!
//! **What a connection costs.** One that waits costs its buffers and no thread, so a visitor may keep it open for a minute. One that sends
//! its head byte by byte waits here too: a thread is taken for a head that is whole.
//!
//! **What a flood of handshakes can take.** A handshake costs a hundred times as much as an answer. There are as many threads for them as
//! cores, below the others in the order of the system, so the connections that are open go on being answered.
//!
//! Only Linux has it; elsewhere every connection has its thread, as before.

use std::{
    os::fd::OwnedFd,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex, PoisonError,
    },
    thread,
    time::Instant,
};

use crate::server::{Lane, Line};

pub mod poll;
mod shake;
mod worker;

/// The most threads of each kind.
const MOST_THREADS: usize = 64;

/// The place where a thread finds what others hand it.
struct Desk<T> {
    inbox: Mutex<Vec<T>>,
    /// The connections for which another thread has done something, with their serial number.
    pokes: Mutex<Vec<(u64, u64)>>,
    bell: OwnedFd,
    /// The connections that the thread holds, with the ones in the inbox.
    held: AtomicUsize,
}

impl<T> Desk<T> {
    fn new(bell: OwnedFd) -> Desk<T> {
        Desk { inbox: Mutex::new(Vec::new()), pokes: Mutex::default(), bell, held: AtomicUsize::new(0) }
    }

    fn put(&self, one: T) {
        self.held.fetch_add(1, Ordering::Relaxed);
        let mut inbox = self.inbox.lock().unwrap_or_else(PoisonError::into_inner);
        let first = inbox.is_empty();
        inbox.push(one);
        drop(inbox);
        if first {
            poll::ring(&self.bell);
        }
    }

    fn take(&self) -> Vec<T> {
        std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Something is there for the connection `key`, when it still is the one with this number.
    fn poke(&self, key: u64, serial: u64) {
        let mut pokes = self.pokes.lock().unwrap_or_else(PoisonError::into_inner);
        let first = pokes.is_empty();
        pokes.push((key, serial));
        drop(pokes);
        if first {
            poll::ring(&self.bell);
        }
    }

    fn take_pokes(&self) -> Vec<(u64, u64)> {
        std::mem::take(&mut *self.pokes.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn gone(&self) {
        self.held.fetch_sub(1, Ordering::Relaxed);
    }
}

/// A connection whose handshake has not been done.
pub(crate) struct Fresh {
    pub shake: crate::tls::Shake,
    pub until: Instant,
    pub rest: crate::server::Origin,
}

/// The threads of one listener.
pub(crate) struct Hot {
    workers: Vec<Arc<Desk<Line>>>,
    shakers: Vec<Arc<Desk<Fresh>>>,
    turn: AtomicUsize,
    stop: AtomicBool,
}

impl Hot {
    /// Starts the threads of a listener; `None` when the system gives none, and then every connection has a thread of its own.
    pub fn start(lane: &Arc<Lane>) -> Option<Arc<Hot>> {
        let cores = thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get).min(MOST_THREADS);
        let secure = lane.is_tls();
        let polls = |count: usize| (0..count).map(|_| poll::Poll::new().and_then(|poll| Ok((poll.bell()?, poll)))).collect::<std::io::Result<Vec<_>>>().ok();
        let (workers, shakers) = (polls(cores)?, polls(if secure { cores } else { 0 })?);
        let mut hot = Hot { workers: Vec::new(), shakers: Vec::new(), turn: AtomicUsize::new(0), stop: AtomicBool::new(false) };
        let (mut worker_polls, mut shaker_polls) = (Vec::new(), Vec::new());
        for (bell, poll) in workers {
            hot.workers.push(Arc::new(Desk::new(bell)));
            worker_polls.push(poll);
        }
        for (bell, poll) in shakers {
            hot.shakers.push(Arc::new(Desk::new(bell)));
            shaker_polls.push(poll);
        }
        let hot = Arc::new(hot);
        for (number, (desk, poll)) in hot.workers.iter().zip(worker_polls).enumerate() {
            let (own, desk, lane) = (Arc::clone(&hot), Arc::clone(desk), Arc::clone(lane));
            let started = thread::Builder::new().name("azproxy-hot".to_string()).spawn(move || {
                // The connections that it holds stay with it over a fault.
                let mut worker = worker::Worker::new(poll, desk, lane, number);
                crate::fault::again("the pages in memory of one thread", &|| own.stop.load(Ordering::SeqCst), &mut || worker.run(&own.stop));
            });
            if started.is_err() {
                hot.stop();
                return None;
            }
        }
        for (desk, poll) in hot.shakers.iter().zip(shaker_polls) {
            let (own, desk, lane) = (Arc::clone(&hot), Arc::clone(desk), Arc::clone(lane));
            let started = thread::Builder::new().name("azproxy-shake".to_string()).spawn(move || {
                let mut shaker = shake::Shaker::new(poll, desk, lane, Arc::clone(&own));
                crate::fault::again("the handshakes of one thread", &|| own.stop.load(Ordering::SeqCst), &mut || shaker.run(&own.stop));
            });
            if started.is_err() {
                hot.stop();
                return None;
            }
        }
        Some(hot)
    }

    /// The desk with the fewest connections of two: the next in turn, and the one after it.
    fn pick<'a, T>(&self, desks: &'a [Arc<Desk<T>>]) -> &'a Desk<T> {
        let turn = self.turn.fetch_add(1, Ordering::Relaxed);
        let (one, two) = (&desks[turn % desks.len()], &desks[(turn + 1) % desks.len()]);
        if two.held.load(Ordering::Relaxed) < one.held.load(Ordering::Relaxed) { two } else { one }
    }

    /// Hands over a connection that waits for its next request.
    pub fn park(&self, line: Line) {
        self.pick(&self.workers).put(line);
    }

    /// Hands over a connection whose handshake has not been done.
    pub fn shake(&self, fresh: Fresh) {
        self.pick(&self.shakers).put(fresh);
    }

    /// Ends the threads; the connections they hold are closed.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.workers.iter().for_each(|desk| poll::ring(&desk.bell));
        self.shakers.iter().for_each(|desk| poll::ring(&desk.bell));
    }
}

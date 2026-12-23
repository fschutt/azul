//! The gate of a site: the places at which requests, jobs and backups of one site take turns.
//!
//! A SQLite file is safe when one process touches it at a time (the guest has no file locks, so the file system cannot say no). The
//! gate has as many places as the site allows requests at the same moment (`concurrency`, 1 by default). A request takes one
//! place; a job or a backup on a folder that is `exclusive` takes all of them, so no other job touches the folder while it runs.
//! Callers go through in the order they came (a request that waits holds its turn), but somebody who writes or is signed in goes before a
//! reader who came up to a few seconds earlier, and a reader before a page that nobody waits for ([`Rank`]): nobody waits for ever. A caller
//! that waits too long or finds the queue full is turned away with the reason. The gate gets a place for each worker that an app has beside
//! its first process, and loses it with the worker ([`crate::workers`]).

use std::{
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

/// Who waits. The time is what a caller of a lower rank is set back by in the queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rank {
    /// Somebody who writes or is signed in; a job; the runner itself.
    First,
    /// Somebody who reads a page.
    Reader,
    /// A page that is made ahead, while its last copy answers.
    Ahead,
}

impl Rank {
    fn set_back(self) -> Duration {
        Duration::from_secs(match self {
            Rank::First => 0,
            Rank::Reader => 4,
            Rank::Ahead => 8,
        })
    }
}

/// The places of one site.
#[derive(Debug)]
pub struct Gate {
    state: Mutex<State>,
    wake: Condvar,
}

#[derive(Debug)]
struct State {
    /// The places from the start, and the ones of the workers.
    base: usize,
    more: usize,
    held: usize,
    /// Who waits, in the order of the turns: the moment that counts for the caller, and its ticket.
    queue: Vec<(Instant, u64)>,
    next_ticket: u64,
}

impl State {
    fn total(&self) -> usize {
        self.base + self.more
    }

    fn free(&self) -> usize {
        self.total().saturating_sub(self.held)
    }
}

/// Places held by one caller; they are free again when this is dropped.
#[derive(Debug)]
pub struct Permit {
    gate: Arc<Gate>,
    places: usize,
}

impl Permit {
    #[must_use]
    pub fn places(&self) -> usize {
        self.places
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut state = self.gate.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        state.held = state.held.saturating_sub(self.places);
        drop(state);
        self.gate.wake.notify_all();
    }
}

/// Why a caller did not get through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Denied {
    /// The queue already holds as many callers as it may.
    QueueFull,
    /// The caller waited its time and it was not its turn yet.
    Waited,
}

impl Gate {
    /// A gate with `total` places (at least 1).
    #[must_use]
    pub fn new(total: usize) -> Arc<Gate> {
        Arc::new(Gate { state: Mutex::new(State { base: total.max(1), more: 0, held: 0, queue: Vec::new(), next_ticket: 0 }), wake: Condvar::new() })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The places the gate was made with.
    #[must_use]
    pub fn base(&self) -> usize {
        self.lock().base
    }

    /// One place more, for a worker that is ready.
    pub fn add_place(&self) {
        self.lock().more += 1;
        self.wake.notify_all();
    }

    /// One of the places that were added goes. A caller that holds a place keeps it.
    pub fn take_place(&self) {
        let mut state = self.lock();
        state.more = state.more.saturating_sub(1);
        drop(state);
        self.wake.notify_all();
    }

    /// The places of the gate.
    #[must_use]
    pub fn total(&self) -> usize {
        self.lock().total()
    }

    /// The places that are free now.
    #[must_use]
    pub fn free(&self) -> usize {
        self.lock().free()
    }

    /// The callers that wait now.
    #[must_use]
    pub fn waiting(&self) -> usize {
        self.lock().queue.len()
    }

    /// Takes `places` places (at most all of them), waiting at most `wait`, behind at most `queue_max` other callers.
    ///
    /// # Errors
    ///
    /// [`Denied::QueueFull`] at once when `queue_max` callers wait already, [`Denied::Waited`] when the time ran out.
    pub fn acquire(self: &Arc<Gate>, places: usize, queue_max: usize, wait: Duration) -> Result<Permit, Denied> {
        self.acquire_as(Rank::First, places, queue_max, wait)
    }

    /// [`Gate::acquire`] for a caller of this rank.
    ///
    /// # Errors
    ///
    /// As [`Gate::acquire`].
    pub fn acquire_as(self: &Arc<Gate>, rank: Rank, places: usize, queue_max: usize, wait: Duration) -> Result<Permit, Denied> {
        let came = Instant::now();
        let deadline = came + wait;
        let mut state = self.lock();
        // The gate may get or lose places while a caller waits: "all of them" is what it has when the turn comes.
        let wanted = |state: &State| places.clamp(1, state.total());
        if state.queue.is_empty() && state.free() >= wanted(&state) {
            let places = wanted(&state);
            state.held += places;
            return Ok(Permit { gate: Arc::clone(self), places });
        }
        if state.queue.len() >= queue_max {
            return Err(Denied::QueueFull);
        }
        let turn = (came + rank.set_back(), state.next_ticket);
        state.next_ticket += 1;
        let at = state.queue.partition_point(|other| *other < turn);
        state.queue.insert(at, turn);
        loop {
            if state.queue.first() == Some(&turn) && state.free() >= wanted(&state) {
                let places = wanted(&state);
                state.queue.remove(0);
                state.held += places;
                drop(state);
                // The caller behind this one may fit in what is left.
                self.wake.notify_all();
                return Ok(Permit { gate: Arc::clone(self), places });
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else {
                state.queue.retain(|queued| *queued != turn);
                drop(state);
                self.wake.notify_all();
                return Err(Denied::Waited);
            };
            state = self.wake.wait_timeout(state, left).unwrap_or_else(std::sync::PoisonError::into_inner).0;
        }
    }
}

#[cfg(test)]
#[path = "gate_test.rs"]
mod tests;

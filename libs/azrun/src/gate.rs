//! The gate of a site: the places at which requests, jobs and backups of one site take turns.
//!
//! A SQLite file is safe when one process touches it at a time (the guest has no file locks, so the file system cannot say no). The
//! gate has as many places as the site allows requests at the same moment (`concurrency`, 1 by default). A request takes one
//! place; a job or a backup on a folder that is `exclusive` takes all of them, so no other job touches the folder while it runs.
//! Callers go through in the order they came (a request that waits holds its turn), but somebody who writes or is signed in goes before the
//! readers. Whoever says so gets in, so the readers keep a share: while both wait, every third place is a reader's, and the queue is full for
//! each kind on its own ([`Rank`]). A caller that waits too long or finds the queue full is turned away with the reason. The gate gets a place
//! for each worker that an app has beside its first process, and loses it with the worker ([`crate::workers`]).

use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

/// Who waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rank {
    /// Somebody who writes or is signed in; a job; the runner itself.
    First,
    /// Somebody who reads a page.
    Reader,
}

/// How many of [`Rank::First`] go one after the other while a reader waits.
const IN_A_ROW: usize = 2;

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
    /// The tickets of who waits, in the order they came.
    first: VecDeque<u64>,
    readers: VecDeque<u64>,
    /// How many of `first` went in a row while a reader waited.
    in_a_row: usize,
    next_ticket: u64,
}

impl State {
    fn total(&self) -> usize {
        self.base + self.more
    }

    fn free(&self) -> usize {
        self.total().saturating_sub(self.held)
    }

    fn queue(&mut self, rank: Rank) -> &mut VecDeque<u64> {
        match rank {
            Rank::First => &mut self.first,
            Rank::Reader => &mut self.readers,
        }
    }

    /// The ticket whose turn it is.
    fn next(&self) -> Option<u64> {
        match (self.first.front(), self.readers.front()) {
            (Some(_), Some(reader)) if self.in_a_row >= IN_A_ROW => Some(*reader),
            (Some(first), _) => Some(*first),
            (None, reader) => reader.copied(),
        }
    }

    /// The caller whose turn it was goes through.
    fn goes(&mut self, rank: Rank) {
        self.queue(rank).pop_front();
        self.in_a_row = if rank == Rank::First && !self.readers.is_empty() { self.in_a_row + 1 } else { 0 };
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
        Arc::new(Gate { state: Mutex::new(State { base: total.max(1), more: 0, held: 0, first: VecDeque::new(), readers: VecDeque::new(), in_a_row: 0, next_ticket: 0 }), wake: Condvar::new() })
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
        let state = self.lock();
        state.first.len() + state.readers.len()
    }

    /// Takes `places` places (at most all of them), waiting at most `wait`, behind at most `queue_max` other callers of its rank.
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
        let deadline = Instant::now() + wait;
        let mut state = self.lock();
        // The gate may get or lose places while a caller waits: "all of them" is what it has when the turn comes.
        let wanted = |state: &State| places.clamp(1, state.total());
        if state.next().is_none() && state.free() >= wanted(&state) {
            let places = wanted(&state);
            state.held += places;
            return Ok(Permit { gate: Arc::clone(self), places });
        }
        if state.queue(rank).len() >= queue_max {
            return Err(Denied::QueueFull);
        }
        let turn = state.next_ticket;
        state.next_ticket += 1;
        state.queue(rank).push_back(turn);
        loop {
            if state.next() == Some(turn) && state.free() >= wanted(&state) {
                let places = wanted(&state);
                state.goes(rank);
                state.held += places;
                drop(state);
                // The caller behind this one may fit in what is left.
                self.wake.notify_all();
                return Ok(Permit { gate: Arc::clone(self), places });
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else {
                state.queue(rank).retain(|queued| *queued != turn);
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

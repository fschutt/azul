//! The gate of a site: the places at which requests, jobs and backups of one site take turns.
//!
//! A SQLite file is safe when one process touches it at a time (the guest has no file locks, so the file system cannot say no). The
//! gate has as many places as the site allows requests at the same moment (`concurrency`, 1 by default). A request takes one
//! place; a job or a backup on a folder that is `exclusive` takes all of them, so no other job touches the folder while it runs.
//! Callers go through in the order they came (a request that waits holds its turn), and a caller that waits too long or finds the
//! queue full is turned away with the reason.

use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

/// The places of one site.
#[derive(Debug)]
pub struct Gate {
    total: usize,
    state: Mutex<State>,
    wake: Condvar,
}

#[derive(Debug)]
struct State {
    free: usize,
    queue: VecDeque<u64>,
    next_ticket: u64,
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
        state.free += self.places;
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
        let total = total.max(1);
        Arc::new(Gate { total, state: Mutex::new(State { free: total, queue: VecDeque::new(), next_ticket: 0 }), wake: Condvar::new() })
    }

    /// The places of the gate.
    #[must_use]
    pub fn total(&self) -> usize {
        self.total
    }

    /// The places that are free now.
    #[must_use]
    pub fn free(&self) -> usize {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).free
    }

    /// The callers that wait now.
    #[must_use]
    pub fn waiting(&self) -> usize {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).queue.len()
    }

    /// Takes `places` places (at most all of them), waiting at most `wait`, behind at most `queue_max` other callers.
    ///
    /// # Errors
    ///
    /// [`Denied::QueueFull`] at once when `queue_max` callers wait already, [`Denied::Waited`] when the time ran out.
    pub fn acquire(self: &Arc<Gate>, places: usize, queue_max: usize, wait: Duration) -> Result<Permit, Denied> {
        let places = places.clamp(1, self.total);
        let deadline = Instant::now() + wait;
        let mut state = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.queue.is_empty() && state.free >= places {
            state.free -= places;
            return Ok(Permit { gate: Arc::clone(self), places });
        }
        if state.queue.len() >= queue_max {
            return Err(Denied::QueueFull);
        }
        let ticket = state.next_ticket;
        state.next_ticket += 1;
        state.queue.push_back(ticket);
        loop {
            if state.queue.front() == Some(&ticket) && state.free >= places {
                state.queue.pop_front();
                state.free -= places;
                drop(state);
                // The caller behind this one may fit in what is left.
                self.wake.notify_all();
                return Ok(Permit { gate: Arc::clone(self), places });
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else {
                state.queue.retain(|queued| *queued != ticket);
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

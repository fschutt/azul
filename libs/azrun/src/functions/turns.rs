//! Whose program is compiled now.
//!
//! A site that brings its program makes the server compile it, which may take a processor for a minute. Only a few are compiled at the same moment, in the
//! order in which they came, and one site has one turn at a time: a site that brings a new version every minute makes the others wait for one of them, and
//! not for all.

use std::{
    collections::VecDeque,
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
};

#[derive(Debug, Default)]
struct State {
    /// The ones that wait, by number and site, the first one first.
    waiting: VecDeque<(u64, String)>,
    /// The sites that have a turn.
    running: Vec<String>,
    next: u64,
}

impl State {
    /// Where in the list the next turn is; `None` while all are given.
    fn next_turn(&self, most: usize) -> Option<usize> {
        if self.running.len() >= most { None } else { self.waiting.iter().position(|(_, site)| !self.running.contains(site)) }
    }
}

/// The turns of a server.
#[derive(Debug)]
pub struct Turns {
    most: usize,
    state: Mutex<State>,
    changed: Condvar,
}

/// The turn of a site, until it is dropped.
#[derive(Debug)]
#[must_use]
pub struct Turn<'a> {
    turns: &'a Turns,
    site: String,
}

impl Turns {
    /// `most` programs are compiled at the same moment.
    #[must_use]
    pub fn new(most: usize) -> Turns {
        Turns { most: most.max(1), state: Mutex::default(), changed: Condvar::new() }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for a turn of `site`.
    pub fn wait(&self, site: &str) -> Turn<'_> {
        let mut state = self.lock();
        let own = state.next;
        state.next += 1;
        state.waiting.push_back((own, site.to_string()));
        loop {
            if let Some(at) = state.next_turn(self.most).filter(|at| state.waiting[*at].0 == own) {
                state.waiting.remove(at);
                state.running.push(site.to_string());
                drop(state);
                // Another turn may be free: whoever is the next one looks again.
                self.changed.notify_all();
                return Turn { turns: self, site: site.to_string() };
            }
            state = self.changed.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// How many wait.
    #[cfg(test)]
    fn waiting(&self) -> usize {
        self.lock().waiting.len()
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut state = self.turns.lock();
        if let Some(at) = state.running.iter().position(|site| *site == self.site) {
            state.running.swap_remove(at);
        }
        drop(state);
        self.turns.changed.notify_all();
    }
}

#[cfg(test)]
#[path = "turns_test.rs"]
mod tests;

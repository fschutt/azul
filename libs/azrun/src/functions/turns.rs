//! Whose program is compiled now.
//!
//! A site that brings its program makes the server compile it, which may take a processor for a minute. Only a few are compiled at the same moment, and one
//! site has one turn at a time. The next turn goes to the site that had none for the longest time, and among those to the one that came first. Example: a
//! site brings eight versions, and after them another site brings one. The other one waits for the version that is compiled now, and not for all eight.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        atomic::{AtomicBool, Ordering},
        Condvar, Mutex, MutexGuard, PoisonError,
    },
    time::Duration,
};

/// How often whoever stands in the line looks whether its version is over.
const LOOK_EVERY: Duration = Duration::from_millis(250);

#[derive(Debug, Default)]
struct State {
    /// The ones that wait, by number and site, the first one first.
    waiting: VecDeque<(u64, String)>,
    /// The sites that have a turn.
    running: Vec<String>,
    next: u64,
    /// When each site got its last turn, as the number of that turn. It is forgotten when nobody waits and nothing is compiled.
    last: BTreeMap<String, u64>,
    given: u64,
}

impl State {
    /// Where in the list the next turn is; `None` while all are given.
    fn next_turn(&self, most: usize) -> Option<usize> {
        if self.running.len() >= most {
            return None;
        }
        // Of two sites that had no turn yet the first one in the line is taken.
        let may = self.waiting.iter().enumerate().filter(|(_, (_, site))| !self.running.contains(site));
        may.min_by_key(|(_, (_, site))| self.last.get(site).copied().unwrap_or(0)).map(|(at, _)| at)
    }

    fn begins(&mut self, at: usize) {
        if let Some((_, site)) = self.waiting.remove(at) {
            self.given += 1;
            self.last.insert(site.clone(), self.given);
            self.running.push(site);
        }
    }

    fn ends(&mut self, site: &str) {
        if let Some(at) = self.running.iter().position(|have| have == site) {
            self.running.swap_remove(at);
        }
        self.forgets();
    }

    /// The one with this number waits no more.
    fn leaves(&mut self, own: u64) {
        self.waiting.retain(|(number, _)| *number != own);
        self.forgets();
    }

    fn forgets(&mut self) {
        if self.running.is_empty() && self.waiting.is_empty() {
            self.last.clear();
        }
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

/// How the wait for a turn ended.
#[derive(Debug)]
#[must_use]
pub enum Waited<'a> {
    Turn(Turn<'a>),
    /// The version ended meanwhile.
    Over,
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

    /// Waits for a turn of `site`, and leaves the line when `over` is set: a turn may last for minutes.
    pub fn wait(&self, site: &str, over: &AtomicBool) -> Waited<'_> {
        let mut state = self.lock();
        let own = state.next;
        state.next += 1;
        state.waiting.push_back((own, site.to_string()));
        loop {
            if over.load(Ordering::SeqCst) {
                state.leaves(own);
                drop(state);
                self.changed.notify_all();
                return Waited::Over;
            }
            if let Some(at) = state.next_turn(self.most).filter(|at| state.waiting[*at].0 == own) {
                state.begins(at);
                drop(state);
                // Another turn may be free: whoever is the next one looks again.
                self.changed.notify_all();
                return Waited::Turn(Turn { turns: self, site: site.to_string() });
            }
            state = self.changed.wait_timeout(state, LOOK_EVERY).unwrap_or_else(PoisonError::into_inner).0;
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
        state.ends(&self.site);
        drop(state);
        self.turns.changed.notify_all();
    }
}

#[cfg(test)]
#[path = "turns_test.rs"]
mod tests;

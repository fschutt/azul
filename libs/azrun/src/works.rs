//! What works on the folders of a site beside its app: the jobs and the setup steps of all its versions.
//!
//! Whoever copies the folders ([`crate::bring`]) ends the apps and these, and waits for the last one. Example: a job on a clock writes to the database of the site
//! while the file is copied. The copy then has some pages from before a change and some from after it, and no engine can open it.

use std::{
    collections::BTreeMap,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

/// What is done with one that runs when the folders are to be copied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// It is ended. Its next run does what this one left: a cron job, a backup.
    MayBeCut,
    /// The copy is not made now. A job that changes the tables for a new version stands for this: half of its changes would stay.
    RunsThrough,
}

#[derive(Debug, Default)]
struct State {
    /// The folders are copied, or were: none begins.
    closed: bool,
    next: u64,
    running: BTreeMap<u64, (String, Kind)>,
}

/// The ones of a site that run now, and whether another one may begin.
#[derive(Debug, Default)]
pub struct Works {
    state: Mutex<State>,
    ended: Condvar,
}

/// One that runs, until this is dropped.
#[derive(Debug)]
pub struct Work {
    works: Arc<Works>,
    number: u64,
}

impl Works {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `name` begins. `None` when the folders of the site are being copied, or were: then it does not begin.
    #[must_use]
    pub fn begin(self: &Arc<Works>, name: &str, kind: Kind) -> Option<Work> {
        let mut state = self.lock();
        if state.closed {
            return None;
        }
        state.next += 1;
        let number = state.next;
        state.running.insert(number, (name.to_string(), kind));
        Some(Work { works: Arc::clone(self), number })
    }

    /// From now on none begins, and the ones that run are to end ([`Work::is_to_end`]).
    ///
    /// # Errors
    ///
    /// The name of one that runs through. Then nothing has changed.
    pub fn close(&self) -> Result<(), String> {
        let mut state = self.lock();
        if let Some((name, _)) = state.running.values().find(|(_, kind)| *kind == Kind::RunsThrough) {
            return Err(name.clone());
        }
        state.closed = true;
        Ok(())
    }

    /// The same when none runs. False, and nothing has changed, when one does.
    pub fn close_at_rest(&self) -> bool {
        let mut state = self.lock();
        let is_at_rest = state.running.is_empty();
        state.closed |= is_at_rest;
        is_at_rest
    }

    /// They may begin again.
    pub fn open(&self) {
        self.lock().closed = false;
    }

    /// Waits until none runs, for `wait` at most, and says whether that is so.
    #[must_use]
    pub fn wait_ended(&self, wait: Duration) -> bool {
        let until = Instant::now() + wait;
        let mut state = self.lock();
        while !state.running.is_empty() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            state = self.ended.wait_timeout(state, left).unwrap_or_else(PoisonError::into_inner).0;
        }
        true
    }
}

impl Work {
    /// Whether somebody waits for its end to copy the folders.
    #[must_use]
    pub fn is_to_end(&self) -> bool {
        self.works.lock().closed
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        self.works.lock().running.remove(&self.number);
        self.works.ended.notify_all();
    }
}

#[cfg(test)]
#[path = "works_test.rs"]
mod tests;

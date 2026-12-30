//! The programs of the node that init runs, and which of them there are.
//!
//! The log shipper starts first, so that the log of everything else leaves the server. The store starts when its gate is open ([`super::start`]). The
//! programs beside it ([`Beside`]) follow the store that runs: node.toml says which lines a store gets, and at the other end of each line stands one
//! program. They start and end with a new start of the store, and go on when the store ends and comes back.
//!
//! On the way down those that the store asks end after it. The door and the store hear it at the same time. The program with the keys has no end of
//! its own: it writes a number before it says that it did, so it can be ended at any moment.

use std::sync::Arc;
use std::time::Duration;

use super::between_programs::Between;
use super::health::Door;
use super::supervisor::{Beside, Supervisor};
use crate::contract::exit::CrashWindow;

/// How long the store has to bring its work to an end.
const STORE_ENDS: Duration = Duration::from_secs(40);
/// The same for the door: the answers that are on their way. Its own limit is shorter ([`super::door`]).
const DOOR_ENDS: Duration = Duration::from_secs(10);
/// The same for `rows`, `copy` and `keys`. The store and the door have ended, so nobody asks them anything.
const OTHERS_END: Duration = Duration::from_secs(2);

/// The programs that init runs.
pub struct Children {
    node_toml: String,
    between: Arc<Between>,
    store: Option<Supervisor>,
    logs: Option<Supervisor>,
    beside: Vec<Supervisor>,
}

impl Children {
    /// None yet. `node_toml`: init's copy, out of which each gets its part.
    #[must_use]
    pub fn new(node_toml: &str) -> Children {
        Children {
            node_toml: node_toml.to_string(),
            between: Arc::default(),
            store: None,
            logs: None,
            beside: Vec::new(),
        }
    }

    pub fn start_logs(&mut self) {
        let mut logs = Supervisor::logship(&self.node_toml);
        logs.start();
        self.logs = Some(logs);
    }

    /// Starts the store with these data disks, and the programs beside it.
    pub fn start_store(&mut self, data_dirs: &[String]) -> &Supervisor {
        let mut store = Supervisor::s3d(&self.node_toml, data_dirs, &self.between);
        store.start();
        let store = self.store.insert(store);
        follow(store, &mut self.beside, &self.node_toml, &self.between);
        store
    }

    pub fn store(&self) -> Option<&Supervisor> {
        self.store.as_ref()
    }

    pub fn store_mut(&mut self) -> Option<&mut Supervisor> {
        self.store.as_mut()
    }

    pub fn logs(&self) -> Option<&Supervisor> {
        self.logs.as_ref()
    }

    pub fn all(&self) -> impl Iterator<Item = &Supervisor> {
        let two = [&self.store, &self.logs].into_iter().flatten();
        two.chain(&self.beside)
    }

    pub fn all_mut(&mut self) -> impl Iterator<Item = &mut Supervisor> {
        let two = [&mut self.store, &mut self.logs].into_iter().flatten();
        two.chain(&mut self.beside)
    }

    /// Starts each program whose time has come, and lets those beside the store follow it.
    pub fn start_due(&mut self) {
        for child in self.all_mut() {
            if child.due() {
                child.start();
            }
        }
        if let Some(store) = &self.store {
            follow(store, &mut self.beside, &self.node_toml, &self.between);
        }
    }

    /// The failed starts by which a release is rolled back. Those of the door do not count: a stranger who finds a way to end it could otherwise
    /// bring the servers back to an older release.
    pub fn crashes(&self) -> Option<&CrashWindow> {
        self.store.as_ref().map(|store| &store.crashes)
    }

    /// How the door is now ([`super::health::healthy_for`]).
    pub fn door(&self) -> Door {
        let mut beside = self.beside.iter().filter(|child| !child.is_retired());
        match beside.find(|child| child.is_beside() == Some(Beside::Door)) {
            None => Door::NotAskedFor,
            Some(door) => door.serves_since().map_or(Door::Down, Door::ServesSince),
        }
    }

    /// Ends all but the log shipper. Every wait has a limit.
    pub fn stop_work(&mut self) {
        // Both hear it at the same time. A device that watches for news keeps its question open for days, and only the store can end that one.
        for child in &self.beside {
            if child.is_beside() == Some(Beside::Door) {
                child.ask_to_end();
            }
        }
        if let Some(store) = &mut self.store {
            store.stop(STORE_ENDS);
        }
        self.stop_beside(&[Beside::Door], DOOR_ENDS);
        self.stop_beside(&[Beside::Rows, Beside::Copy, Beside::Keys], OTHERS_END);
    }

    fn stop_beside(&mut self, which: &[Beside], within: Duration) {
        for child in &mut self.beside {
            if child.is_beside().is_some_and(|is| which.contains(&is)) {
                child.stop(within);
            }
        }
    }

    pub fn stop_logs(&mut self, within: Duration) {
        if let Some(logs) = &mut self.logs {
            logs.stop(within);
        }
    }
}

/// Brings the programs beside `store` in line with the lines that it has.
fn follow(
    store: &Supervisor,
    beside: &mut Vec<Supervisor>,
    node_toml: &str,
    between: &Arc<Between>,
) {
    follow_with(store, beside, node_toml, between, |child| child);
}

/// [`follow`] with `made` over each new supervisor, for a test.
fn follow_with(
    store: &Supervisor,
    beside: &mut Vec<Supervisor>,
    node_toml: &str,
    between: &Arc<Between>,
    made: impl Fn(Supervisor) -> Supervisor,
) {
    for child in beside.iter_mut() {
        child.set_data_dirs(store.data_dirs());
    }
    if store.child.is_none() {
        // whatever the next one gets, those that are there wait for it
        return;
    }
    let mut wanted: Vec<Beside> = store.lines().iter().map(|line| Beside::at(*line)).collect();
    wanted.dedup();
    beside.retain(|child| !child.is_gone());
    for child in beside.iter_mut() {
        let is_wanted = child.is_beside().is_some_and(|is| wanted.contains(&is));
        if !is_wanted && !child.is_retired() {
            child.retire();
        }
    }
    for which in wanted {
        // one that is on its way out is still there, and the next pass of the main loop starts the new one
        if !beside.iter().any(|child| child.is_beside() == Some(which)) {
            let mut child = made(Supervisor::beside(which, node_toml, between));
            child.set_data_dirs(store.data_dirs());
            child.start();
            beside.push(child);
        }
    }
}

#[cfg(test)]
#[path = "children_test.rs"]
mod tests;

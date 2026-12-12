//! The loop of `azproxy serve`: look at the place, switch to a newer verified version, wait, again. The
//! place file, the key and the drive link are read again on every look, so `azproxy connect` takes effect
//! without a restart. Whatever goes wrong becomes a line in `state/status.txt`; the live version keeps
//! answering.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};

use azdrive_cli::upload::Opener;

use crate::{
    certs::Keeper,
    drive,
    limits::Limits,
    server::{Clock, Shared},
    status::{State, Status},
    store::Store,
    sync::{Pass, Syncer},
};

/// What a look needs besides the store.
pub struct Runner<'a> {
    pub store: &'a Store,
    pub limits: &'a Limits,
    pub opener: &'a dyn Opener,
    pub shared: &'a Shared,
    /// The certificate to look at again with each look at the place; `None` when HTTPS is not set up.
    pub keeper: Option<&'a Keeper>,
}

impl Runner<'_> {
    fn idle(&self, now: u64, state: State, note: String) -> Pass {
        let live = self.shared.get();
        let status = Status { checked: now, state, version: live.as_ref().map_or(0, |site| site.version), root: live.as_ref().map(|site| site.root), note };
        let _ = status.save(self.store);
        Pass { status, switched: None }
    }

    /// One look. A version that went live is handed to the listener.
    #[must_use]
    pub fn step(&self, now: u64) -> Pass {
        let current = self.shared.get();
        let place = match self.store.place() {
            Ok(place) => place,
            Err(failure) => return self.idle(now, State::Waiting, failure.message),
        };
        let bridge = match self.store.bridge_key() {
            Ok(bridge) => bridge,
            Err(failure) => return self.idle(now, State::Down, failure.message),
        };
        let opened = match drive::open(&place, self.store, now, self.opener) {
            Ok(opened) => opened,
            Err(failure) => return self.idle(now, State::Down, failure.message),
        };
        let syncer = Syncer { store: self.store, place: &place, drive: opened.drive(), bridge: &bridge, limits: self.limits };
        let pass = syncer.pass(now, current.as_deref());
        if let Some(site) = pass.switched.clone() {
            self.shared.set(site);
        }
        pass
    }

    /// Looks until `stop` is set, `poll-seconds` apart, and says on `log` when what a look found changes.
    pub fn run(&self, clock: &Clock, stop: &AtomicBool, log: &mut dyn FnMut(&str)) {
        let mut last: Option<(State, u64, String)> = None;
        while !stop.load(Ordering::SeqCst) {
            let pass = self.step(clock());
            if let Some(keeper) = self.keeper {
                if let (_, Some(line)) = keeper.look(self.store, self.limits, clock()) {
                    log(&line);
                }
            }
            let now = (pass.status.state, pass.status.version, pass.status.note.clone());
            if last.as_ref() != Some(&now) {
                log(&format!("{}: version {}: {}", pass.status.state.word(), pass.status.version, pass.status.note));
                last = Some(now);
            }
            for _ in 0..self.limits.poll_seconds.saturating_mul(10) {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

/// A stop flag for a run in a thread.
#[must_use]
pub fn stop_flag() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

#[cfg(test)]
#[path = "runner_test.rs"]
mod tests;

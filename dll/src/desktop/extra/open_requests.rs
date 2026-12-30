//! The requests that a Java helper is working on, and for each the window that waits for its answer.
//!
//! The helper calls back into a plain function with the number of the request only. This table leads
//! from the number to the queue of the window that asked. Several requests can be open at once: the
//! sheet for a protected password is on the screen, and the app stores another value meanwhile.

use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

use azul_layout::managers::shared_queue::SharedQueue;

struct Open<T> {
    /// The number of the newest request; the first one is 1.
    newest: u64,
    /// Where the answer to each request goes that has none yet.
    results: BTreeMap<u64, SharedQueue<T>>,
}

/// See the module.
pub(super) struct OpenRequests<T>(Mutex<Open<T>>);

impl<T> OpenRequests<T> {
    pub(super) const fn new() -> Self {
        Self(Mutex::new(Open { newest: 0, results: BTreeMap::new() }))
    }

    fn lock(&self) -> MutexGuard<'_, Open<T>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A request starts whose answer goes to `results`. Returns its number.
    pub(super) fn start(&self, results: &SharedQueue<T>) -> u64 {
        let mut open = self.lock();
        open.newest += 1;
        let number = open.newest;
        open.results.insert(number, results.clone());
        number
    }

    /// Passes the answer to request `number` on. Returns false when that request has its answer
    /// already: a sheet can report the pressed button and then that it closed.
    pub(super) fn answer(&self, number: u64, result: T) -> bool {
        let results = self.lock().results.remove(&number);
        results.map(|results| results.push(result)).is_some()
    }
}

#[cfg(test)]
#[path = "open_requests_test.rs"]
mod tests;

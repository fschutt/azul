//! The one request a Java helper is working on, and the window that waits for its answer.
//!
//! The helper calls back into a plain function with the number of the request only. This table leads
//! from the number to the queue of the window that asked. A new request takes the place of the one
//! before it: a person taps "Unlock" twice, and the late answer to the first tap has an old number
//! and is dropped.

use std::sync::{Mutex, MutexGuard, PoisonError};

use azul_layout::managers::shared_queue::SharedQueue;

struct Live<T> {
    /// The number of the newest request; the first one is 1.
    number: u64,
    /// Where the answer to it goes, until it comes.
    results: Option<SharedQueue<T>>,
}

/// See the module.
pub(super) struct LiveRequest<T>(Mutex<Live<T>>);

impl<T> LiveRequest<T> {
    pub(super) const fn new() -> Self {
        Self(Mutex::new(Live { number: 0, results: None }))
    }

    fn lock(&self) -> MutexGuard<'_, Live<T>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A request starts whose answer goes to `results`. Returns its number.
    pub(super) fn start(&self, results: &SharedQueue<T>) -> u64 {
        let mut live = self.lock();
        live.number += 1;
        live.results = Some(results.clone());
        live.number
    }

    /// Passes the answer to request `number` on. Returns false for a request that was answered
    /// before or that a newer one replaced.
    pub(super) fn answer(&self, number: u64, result: T) -> bool {
        let mut live = self.lock();
        if live.number != number {
            return false;
        }
        let results = live.results.take();
        drop(live);
        results.map(|results| results.push(result)).is_some()
    }
}

#[cfg(test)]
#[path = "live_request_test.rs"]
mod tests;

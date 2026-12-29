//! So many at the same time for each one, and no more: the connections of a device, or its open uploads.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex, MutexGuard};

/// Counts what each `K` has now.
#[derive(Debug)]
pub struct Counts<K> {
    most: u64,
    now: Arc<Mutex<HashMap<K, u64>>>,
}

/// One that is counted. Dropping it takes it off again, however it ended.
#[derive(Debug)]
pub struct Counted<K: Eq + Hash> {
    who: K,
    now: Arc<Mutex<HashMap<K, u64>>>,
}

impl<K: Eq + Hash + Clone> Counts<K> {
    #[must_use]
    pub fn new(most: u64) -> Counts<K> {
        Counts {
            most,
            now: Arc::default(),
        }
    }

    /// `None`: `who` has as many as he may.
    #[must_use]
    pub fn one_more(&self, who: &K) -> Option<Counted<K>> {
        let mut now = held(&self.now);
        let number = now.get(who).copied().unwrap_or(0);
        if number >= self.most {
            return None;
        }
        now.insert(who.clone(), number.saturating_add(1));
        drop(now);
        Some(Counted {
            who: who.clone(),
            now: Arc::clone(&self.now),
        })
    }
}

impl<K: Eq + Hash> Drop for Counted<K> {
    fn drop(&mut self) {
        let mut now = held(&self.now);
        if let Some(number) = now.get_mut(&self.who) {
            *number = number.saturating_sub(1);
            if *number == 0 {
                // whoever has none takes no memory
                now.remove(&self.who);
            }
        }
    }
}

/// The numbers are whole after every step, so they still hold when somebody panicked beside them.
fn held<K>(now: &Mutex<HashMap<K, u64>>) -> MutexGuard<'_, HashMap<K, u64>> {
    now.lock().unwrap_or_else(|broken| broken.into_inner())
}

#[cfg(test)]
#[path = "counts_test.rs"]
mod tests;

//! One after the other for each key.
//!
//! Example: two parts of an app store the same pack at the same moment. The second waits until the
//! first is through, finds its note in the journal and has nothing left to send.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use tokio::sync::OwnedMutexGuard;

/// A lock that a panic does not close for ever: what lies in it here is whole at every moment.
pub(crate) fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug)]
pub(crate) struct Turns<K>(Mutex<BTreeMap<K, Arc<tokio::sync::Mutex<()>>>>);

impl<K: Ord + Copy> Turns<K> {
    pub(crate) const fn new() -> Turns<K> {
        Turns(Mutex::new(BTreeMap::new()))
    }

    /// Waits until nobody else has this key. The turn ends when the guard is dropped.
    pub(crate) async fn take(&self, key: K) -> OwnedMutexGuard<()> {
        let lock = {
            let mut locks = held(&self.0);
            // Whoever has a turn, or waits for one, holds a second handle. The rest is left over.
            locks.retain(|_, lock| Arc::strong_count(lock) > 1);
            Arc::clone(locks.entry(key).or_default())
        };
        lock.lock_owned().await
    }
}

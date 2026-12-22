//! One render of a page at a time: whoever wants the same page meanwhile waits for the one that is on.

use std::{
    collections::HashMap,
    hash::Hash,
    sync::{Arc, Condvar, Mutex, PoisonError},
    time::{Duration, Instant},
};

/// How a render that somebody waited for ended; `None` when it ended without an answer.
#[derive(Debug)]
struct Flight<T> {
    end: Mutex<Option<Option<T>>>,
    done: Condvar,
}

/// The renders that are on.
#[derive(Debug)]
pub struct Flights<K, T> {
    on: Mutex<HashMap<K, Arc<Flight<T>>>>,
}

impl<K, T> Default for Flights<K, T> {
    fn default() -> Flights<K, T> {
        Flights { on: Mutex::default() }
    }
}

/// A render that is on. When it is dropped without [`Lead::end`] (a panic of the thread), those who wait are told that there is no answer.
pub struct Lead<'a, K: Eq + Hash, T> {
    flights: &'a Flights<K, T>,
    key: K,
    flight: Arc<Flight<T>>,
}

/// What [`Flights::join`] found.
pub enum Join<'a, K: Eq + Hash, T> {
    /// Nobody makes it: this caller does.
    Lead(Lead<'a, K, T>),
    /// Somebody made it meanwhile, and this is what came out; `None` for no answer in time.
    Followed(Option<T>),
}

impl<K: Eq + Hash + Clone, T: Clone> Flights<K, T> {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<K, Arc<Flight<T>>>> {
        self.on.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Begins the render of `key`; `None` while one is on.
    pub fn begin(&self, key: &K) -> Option<Lead<'_, K, T>> {
        let mut on = self.lock();
        if on.contains_key(key) {
            return None;
        }
        let flight = Arc::new(Flight { end: Mutex::new(None), done: Condvar::new() });
        on.insert(key.clone(), Arc::clone(&flight));
        Some(Lead { flights: self, key: key.clone(), flight })
    }

    /// Begins the render of `key`, or waits at most `wait` for the one that is on.
    pub fn join(&self, key: &K, wait: Duration) -> Join<'_, K, T> {
        let flight = loop {
            if let Some(flight) = self.lock().get(key) {
                break Arc::clone(flight);
            }
            if let Some(lead) = self.begin(key) {
                return Join::Lead(lead);
            }
        };
        let until = Instant::now() + wait;
        let mut end = flight.end.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(end) = end.as_ref() {
                return Join::Followed(end.clone());
            }
            let Some(left) = until.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else { return Join::Followed(None) };
            end = flight.done.wait_timeout(end, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    /// Whether a render of `key` is on.
    #[must_use]
    pub fn is_on(&self, key: &K) -> bool {
        self.lock().contains_key(key)
    }

    /// How many renders are on.
    #[must_use]
    pub fn count(&self) -> usize {
        self.lock().len()
    }
}

impl<K: Eq + Hash, T> Lead<'_, K, T> {
    /// The render ended with `end`, for everybody who waits.
    pub fn end(self, end: T) {
        *self.flight.end.lock().unwrap_or_else(PoisonError::into_inner) = Some(Some(end));
    }
}

impl<K: Eq + Hash, T> Drop for Lead<'_, K, T> {
    fn drop(&mut self) {
        self.flights.on.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.key);
        self.flight.end.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(None);
        self.flight.done.notify_all();
    }
}

#[cfg(test)]
#[path = "flight_test.rs"]
mod tests;

//! One model that an app keeps between two pieces of work: loaded for the first, used again by the next, let go after the idle time of
//! the settings ([`crate::page::Settings::idle_minutes`]). The work runs on a thread, the look at the clock on a timer of the window.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, MutexGuard, PoisonError, TryLockError,
};

use crate::ask::Resident;

/// The clock both sides read, ms since 1970.
#[must_use]
pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The place of the model; every clone is the same place. `T` is a [`crate::local::LocalKev`] or a [`crate::local::LocalWriter`].
#[derive(Debug)]
pub struct Kept<T>(Arc<Mutex<Resident<T>>>, Arc<AtomicBool>);

impl<T> Clone for Kept<T> {
    fn clone(&self) -> Self {
        Kept(Arc::clone(&self.0), Arc::clone(&self.1))
    }
}

impl<T> Default for Kept<T> {
    fn default() -> Self {
        Kept(Arc::new(Mutex::new(Resident::default())), Arc::default())
    }
}

impl<T> Kept<T> {
    /// The place, after a thread that panicked with the model in its hands: that model is not used again.
    fn lock(&self) -> MutexGuard<'_, Resident<T>> {
        self.0.lock().unwrap_or_else(|broken: PoisonError<_>| {
            let mut place = broken.into_inner();
            place.unload();
            self.0.clear_poison();
            place
        })
    }

    /// Runs `work` with the model that is kept, when `fits` says it is still the right one, else with the one `make` gives (`None`: none
    /// is installed). One piece of work at a time: a second one waits, so there are never two models in memory. Afterwards the model stays
    /// when `keep` says so, and the idle time runs from the end of the work (`now`, ms).
    pub fn with<R>(
        &self,
        now: &dyn Fn() -> u64,
        fits: impl FnOnce(&T) -> bool,
        make: impl FnOnce() -> Option<T>,
        work: impl FnOnce(Option<&mut T>) -> R,
        keep: impl FnOnce(&T) -> bool,
    ) -> R {
        let mut place = self.lock();
        self.1.store(false, Ordering::Relaxed);
        let model = place.take().filter(fits).or_else(make);
        let Some(mut model) = model else {
            return work(None);
        };
        let result = work(Some(&mut model));
        if keep(&model) && !self.1.load(Ordering::Relaxed) {
            place.put(now(), model);
        }
        result
    }

    /// Whether a piece of work has the model now: another one would wait for its end.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        matches!(self.0.try_lock(), Err(TryLockError::WouldBlock))
    }

    /// Lets the model go when nothing used it for `minutes`; whether it did. Never waits: a model that works is not idle.
    pub fn let_go_if_idle(&self, now_ms: u64, minutes: u32) -> bool {
        match self.0.try_lock() {
            Ok(mut place) => place.unload_if_idle(now_ms, u64::from(minutes) * 60_000),
            Err(TryLockError::WouldBlock) => false,
            Err(TryLockError::Poisoned(_)) => {
                drop(self.lock());
                true
            }
        }
    }

    /// Lets the model go now (its files are deleted, a call begins, the system wants the memory). One that works goes when its work ends.
    pub fn let_go(&self) {
        self.1.store(true, Ordering::Relaxed);
        self.let_go_if_idle(u64::MAX, 0);
    }
}

#[cfg(test)]
#[path = "keep_test.rs"]
mod keep_test;

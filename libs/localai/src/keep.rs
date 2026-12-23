//! One model that an app keeps between two pieces of work: loaded for the first, used again by the next, let go after the idle time of
//! the settings ([`crate::page::Settings::idle_minutes`]). The work runs on a thread, the look at the clock on a timer of the window.

use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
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
pub struct Kept<T>(Arc<Mutex<Resident<T>>>, Arc<Wishes>);

/// What was asked of the place while a piece of work held it.
#[derive(Debug, Default)]
struct Wishes {
    /// How often the model was to go at once ([`Kept::let_go`]).
    gone: AtomicU64,
    /// The app is not on the screen ([`Kept::away`]).
    away: AtomicBool,
}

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
        // read before the lock: a wish that comes while this waits, works or puts the model back counts
        let gone = self.1.gone.load(Ordering::SeqCst);
        let mut place = self.lock();
        let model = place.take().filter(fits).or_else(make);
        let Some(mut model) = model else {
            return work(None);
        };
        let result = work(Some(&mut model));
        if keep(&model) && !self.is_unwanted(gone) {
            place.put(now(), model);
            drop(place);
            // a wish between the question and the end of the lock found the place taken
            if self.is_unwanted(gone) {
                self.let_go_if_idle(u64::MAX, 0);
            }
        }
        result
    }

    /// Whether the model is not to stay: it was let go after the count `gone` was read, or the app is not on the screen.
    fn is_unwanted(&self, gone: u64) -> bool {
        self.1.away.load(Ordering::SeqCst) || self.1.gone.load(Ordering::SeqCst) != gone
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
            Err(TryLockError::Poisoned(broken)) => {
                // (the error holds the lock: `self.lock()` here would wait for this thread itself)
                broken.into_inner().unload();
                self.0.clear_poison();
                true
            }
        }
    }

    /// Lets the model go now (its files are deleted, a call begins, the system wants the memory). One that works goes when its work ends.
    pub fn let_go(&self) {
        self.1.gone.fetch_add(1, Ordering::SeqCst);
        self.let_go_if_idle(u64::MAX, 0);
    }

    /// The app left the screen (`true`) or is on it again. A phone's clock stands still meanwhile, so no idle time would end: until the
    /// app is back every piece of work, also one in the background, loads the model for itself and keeps none.
    pub fn away(&self, away: bool) {
        self.1.away.store(away, Ordering::SeqCst);
        if away {
            self.let_go();
        }
    }
}

#[cfg(test)]
#[path = "keep_test.rs"]
mod keep_test;

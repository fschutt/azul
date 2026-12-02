//! Per-instance step counters for test performance assertions.
//!
//! Each instrumented struct owns a [`WorkCount`] so tests can measure pass work
//! without thread-local cross-talk.

#[cfg(test)]
use core::sync::atomic::{AtomicU64, Ordering};

/// Counter for steps of a single pass, active only in `azul-core` test builds.
///
/// Compiles to a zero-sized no-op returning `0` in non-test builds to avoid atomic overhead in
/// production. Equality always returns `true` so counters do not affect structural equality, and
/// cloning copies the current count.
// Outside the test build it has no field and could be `Copy`; with the atomic it cannot, and a
// `Copy` count would silently fork.
#[allow(missing_copy_implementations)]
#[derive(Default)]
pub struct WorkCount {
    #[cfg(test)]
    count: AtomicU64,
}

// Outside test builds `self` and `steps` are unused and every method is a no-op.
#[allow(clippy::unused_self, clippy::missing_const_for_fn)]
impl WorkCount {
    /// Creates a zeroed counter.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            #[cfg(test)]
            count: AtomicU64::new(0),
        }
    }

    /// `steps` more steps done.
    #[inline]
    pub fn add(&self, steps: u64) {
        #[cfg(test)]
        {
            let _previous = self.count.fetch_add(steps, Ordering::Relaxed);
        }
        #[cfg(not(test))]
        {
            let _ = steps;
        }
    }

    /// One more step done.
    #[inline]
    pub fn bump(&self) {
        self.add(1);
    }

    /// The steps done so far.
    #[must_use]
    pub fn get(&self) -> u64 {
        #[cfg(test)]
        {
            self.count.load(Ordering::Relaxed)
        }
        #[cfg(not(test))]
        {
            0
        }
    }

    /// Resets the counter to zero.
    pub fn reset(&self) {
        #[cfg(test)]
        self.count.store(0, Ordering::Relaxed);
    }
}

impl Clone for WorkCount {
    fn clone(&self) -> Self {
        let copy = Self::new();
        copy.add(self.get());
        copy
    }
}

impl PartialEq for WorkCount {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl Eq for WorkCount {}

impl core::fmt::Debug for WorkCount {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "WorkCount({})", self.get())
    }
}

#[cfg(test)]
#[path = "work_count_test.rs"]
mod work_count_test;

//! The clock as a seam: the program passes [`SystemClock`], a test a [`FixedClock`].

/// The time now.
pub trait Clock {
    /// Seconds since 1970.
    fn now(&self) -> u64;
}

/// The system clock.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }
}

/// A clock a test sets and moves.
#[derive(Clone, Debug, Default)]
pub struct FixedClock(std::sync::Arc<std::sync::Mutex<u64>>);

impl FixedClock {
    #[must_use]
    pub fn new(at: u64) -> FixedClock {
        FixedClock(std::sync::Arc::new(std::sync::Mutex::new(at)))
    }

    /// # Panics
    ///
    /// When another test thread panicked while it held the clock.
    pub fn advance(&self, seconds: u64) {
        let mut at = self.0.lock().unwrap();
        *at = at.saturating_add(seconds);
    }

    /// # Panics
    ///
    /// When another test thread panicked while it held the clock.
    pub fn set(&self, to: u64) {
        *self.0.lock().unwrap() = to;
    }
}

impl Clock for FixedClock {
    fn now(&self) -> u64 {
        self.0.lock().map(|at| *at).unwrap_or(0)
    }
}

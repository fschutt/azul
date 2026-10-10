//! Retry schedules: how long a retry waits. Pure (no clock, no sleep, wasm-safe): the caller
//! sleeps, so the node, `ctl` and the Workers share one schedule (REVIEW-AZCTL-2026-10 D5).

use core::time::Duration;

/// How the wait grows from one retry to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Growth {
    /// `first`, `2 x first`, `3 x first`, ...
    Linear,
    /// `first`, `2 x first`, `4 x first`, ...
    Doubling,
}

/// A bounded schedule: `tries` tries in all, the waits growing from `first` up to `max`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backoff {
    pub first: Duration,
    pub max: Duration,
    pub growth: Growth,
    /// The tries in all, the first one included.
    pub tries: u32,
}

impl Backoff {
    /// Waits of `first`, doubling, at most `max`.
    pub const fn doubling(first: Duration, max: Duration, tries: u32) -> Backoff {
        Backoff {
            first,
            max,
            growth: Growth::Doubling,
            tries,
        }
    }

    /// Waits of `step`, `2 x step`, ..., at most `max`.
    pub const fn linear(step: Duration, max: Duration, tries: u32) -> Backoff {
        Backoff {
            first: step,
            max,
            growth: Growth::Linear,
            tries,
        }
    }

    /// The wait before try `n` (0-based: the first try waits nothing); `None` once the tries are
    /// used up.
    pub fn before(&self, n: u32) -> Option<Duration> {
        if n >= self.tries {
            return None;
        }
        match n.checked_sub(1) {
            None => Some(Duration::ZERO),
            Some(failures) => Some(self.after_failures(failures)),
        }
    }

    /// The wait after `failures` failures in a row, counted from 0 (the wait after the first
    /// failure is `first`), for a loop that never gives up (a supervisor, a follow).
    pub fn after_failures(&self, failures: u32) -> Duration {
        let factor = match self.growth {
            Growth::Linear => failures.saturating_add(1),
            Growth::Doubling => 1u32.checked_shl(failures).unwrap_or(u32::MAX),
        };
        self.first.saturating_mul(factor).min(self.max)
    }
}

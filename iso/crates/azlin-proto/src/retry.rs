//! Retry schedules: how long a retry waits. Pure (no clock, no sleep, wasm-safe): the caller
//! sleeps, so the node, `ctl` and the Workers share one schedule (REVIEW-AZCTL-2026-10 D5).

use core::time::Duration;
use std::collections::VecDeque;

use crate::units::{Millis, Secs};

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

// ---- pace and caps (RF30 4d, class K27) -------------------------------------------------------------

/// A loop's pace (B2-1): after a failure the next try waits out a backoff whatever else happens
/// (a state change, a nudge from another task), and after any try there is a minimum gap, so a
/// loop that is told to run "now" over and over still cannot hammer what it talks to. Pure, like
/// [`Backoff`]: the caller passes `now` (milliseconds on one monotonic clock of its own) and
/// sleeps. The heartbeat is the first user; the next loop that needs a pace takes this type, not a
/// private copy of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pacer {
    backoff: Backoff,
    min_gap: Secs,
    failures: u32,
    not_before: Millis,
}

impl Pacer {
    /// A pacer that waits at least `min_gap` after every try and `backoff` after failures in a
    /// row (the longer of the two).
    #[must_use]
    pub const fn new(backoff: Backoff, min_gap: Secs) -> Pacer {
        Pacer {
            backoff,
            min_gap,
            failures: 0,
            not_before: Millis::ZERO,
        }
    }

    /// Whether the next try may start at `now`.
    #[must_use]
    pub fn ready(&self, now: Millis) -> bool {
        now >= self.not_before
    }

    /// How long until the next try may start (zero when it may now).
    #[must_use]
    pub fn wait(&self, now: Millis) -> Millis {
        self.not_before.saturating_sub(now)
    }

    /// A try failed at `now`: the next waits the backoff for this many failures in a row, and at
    /// least the minimum gap.
    pub fn failed(&mut self, now: Millis) {
        self.failures = self.failures.saturating_add(1);
        let backoff =
            Millis::from_duration(self.backoff.after_failures(self.failures.saturating_sub(1)));
        let wait = std::cmp::max(backoff, self.min_gap.to_millis());
        self.not_before = now.saturating_add(wait);
    }

    /// A try worked at `now`: the failures are forgotten, and the next waits the minimum gap.
    pub fn succeeded(&mut self, now: Millis) {
        self.failures = 0;
        self.not_before = now.saturating_add(self.min_gap.to_millis());
    }

    /// The failures in a row so far.
    #[must_use]
    pub const fn failures(&self) -> u32 {
        self.failures
    }

    /// The earliest moment the next try may start.
    #[must_use]
    pub const fn not_before(&self) -> Millis {
        self.not_before
    }
}

/// "At most `max` of these per `per`": the cap on an automatic destructive reaction (the liveness
/// kill, the shard take-out, a rollback), so no loop can repeat one for ever. The table of
/// reactions that carry one is the caller's; the count is [`CapWindow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cap {
    pub per: Secs,
    pub max: u32,
}

/// What a [`CapWindow`] said to an attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attempt {
    /// It may happen; it is counted.
    Go,
    /// The cap is used up; the oldest counted one leaves the window after this long.
    Capped { retry_after: Secs },
}

/// The times of the reactions a [`Cap`] counts, at most `cap.max` of them, the ones that left the
/// window dropped on each look. A time later than `now` (a clock that stepped back) counts as now:
/// the cap holds rather than lets one more through.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CapWindow {
    at: VecDeque<Millis>,
}

impl CapWindow {
    /// An empty window.
    #[must_use]
    pub const fn new() -> CapWindow {
        CapWindow {
            at: VecDeque::new(),
        }
    }

    fn expire(&mut self, cap: Cap, now: Millis) {
        let per = cap.per.to_millis();
        while self
            .at
            .front()
            .is_some_and(|t| now.saturating_sub(*t) >= per)
        {
            self.at.pop_front();
        }
    }

    /// One attempt at `now`: counted and allowed while fewer than `cap.max` are in the window,
    /// else capped (a cap of 0 never allows).
    pub fn attempt(&mut self, cap: Cap, now: Millis) -> Attempt {
        self.expire(cap, now);
        if u32::try_from(self.at.len()).unwrap_or(u32::MAX) < cap.max {
            self.at.push_back(now);
            return Attempt::Go;
        }
        let per = cap.per.to_millis();
        let left = self
            .at
            .front()
            .map_or(per, |t| per.saturating_sub(now.saturating_sub(*t)));
        // whole seconds, rounded up: waiting that long is enough
        Attempt::Capped {
            retry_after: Secs::new(left.get().div_ceil(1000)),
        }
    }

    /// How many are in the window at `now`.
    pub fn used(&mut self, cap: Cap, now: Millis) -> u32 {
        self.expire(cap, now);
        u32::try_from(self.at.len()).unwrap_or(u32::MAX)
    }
}

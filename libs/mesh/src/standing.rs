//! Whether another server is up, from its answers and failures: a standing that does not flap. No clock: the time comes in.

use std::collections::VecDeque;

/// The failures in a row after which a server is down.
pub const DOWN_AFTER: u32 = 3;
/// The good answers in a row after which a server that was down is up again.
pub const UP_AFTER: u32 = 3;
/// The same for a server that went down [`FLAPS`] times within [`FLAP_SECONDS`].
pub const UP_AFTER_FLAPS: u32 = 15;
pub const FLAPS: usize = 3;
pub const FLAP_SECONDS: u64 = 300;

/// Whether a server counts as up. One answer brings up a server that was never seen; [`DOWN_AFTER`] failures in a row take one down, and
/// [`UP_AFTER`] good answers bring it back, or [`UP_AFTER_FLAPS`] when it went down often.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Standing {
    up: bool,
    seen: bool,
    failures: u32,
    good: u32,
    /// When it went down, the last [`FLAPS`] times.
    drops: VecDeque<u64>,
}

impl Standing {
    #[must_use]
    pub fn is_up(&self) -> bool {
        self.up
    }

    /// Whether the last try failed.
    #[must_use]
    pub fn is_doubtful(&self) -> bool {
        self.failures > 0
    }

    /// Whether it has answered or failed often enough that its state is known.
    #[must_use]
    pub fn is_known(&self) -> bool {
        self.seen || self.failures >= DOWN_AFTER
    }

    fn is_flapping(&self, now: u64) -> bool {
        self.drops.len() >= FLAPS && self.drops.front().is_some_and(|first| now.saturating_sub(*first) < FLAP_SECONDS)
    }

    /// Whether the next answers decide something: a server that is up missed one, or one that was down answers again. One that goes up and
    /// down all the time is not asked faster for it.
    #[must_use]
    pub fn is_turning(&self, now: u64) -> bool {
        if self.up { self.failures > 0 } else { self.good > 0 && !self.is_flapping(now) }
    }

    /// Notes an answer or a failure at `now`; returns the new state when it changed.
    pub fn note(&mut self, answered: bool, now: u64) -> Option<bool> {
        if !answered {
            self.good = 0;
            self.failures = self.failures.saturating_add(1);
            if self.up && self.failures >= DOWN_AFTER {
                self.up = false;
                self.drops.push_back(now);
                while self.drops.len() > FLAPS {
                    self.drops.pop_front();
                }
                return Some(false);
            }
            return None;
        }
        self.failures = 0;
        if self.up {
            return None;
        }
        self.good = self.good.saturating_add(1);
        let needed = match (self.seen, self.is_flapping(now)) {
            (false, _) => 1,
            (true, true) => UP_AFTER_FLAPS,
            (true, false) => UP_AFTER,
        };
        if self.good < needed {
            return None;
        }
        (self.up, self.seen) = (true, true);
        Some(true)
    }
}

#[cfg(test)]
#[path = "standing_test.rs"]
mod tests;

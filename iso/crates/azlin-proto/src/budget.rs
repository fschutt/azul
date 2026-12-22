//! Budgets for what waits or reads (RF30 4a, class K27): how long a transfer may be silent, how
//! long it may take in all, how slowly it may go once it is under way, and how much it may carry.
//! A [`Meter`] judges one transfer against a [`Budget`].
//!
//! Pure and wasm-safe, like [`crate::retry`]: there is no clock in it. The caller passes `now`
//! (milliseconds on one monotonic clock of its own, counted from anywhere) with every look, so the
//! node's request paths, the cluster server, the iroh copy and a Worker share one rule, and a test
//! drives it without sleeping.
//!
//! This module holds the TYPES. The budgets of the node's paths are constants beside the code that
//! puts the path on a [`Meter`], each with a comment that says why it has its numbers: the admin
//! body (`s3d/status.rs` `ADMIN_BODY_MAX` within `ADMIN_BODY_SECS`), the cluster RPC body
//! (`s3d/cluster` `RPC_BODY`: an idle limit, a floor of 1 MiB/s and a total; 408 for a body that
//! stalls or trickles, 413 past `RPC_BODY_MAX`), and the S3 front's request bodies and GET streams
//! (`s3d/s3/limits.rs` `S3_BODY` and `S3_GET`: an idle limit and a rate floor, and no total on
//! purpose - a slow link is not a fault, REVIEW28 B6-1).

use crate::units::{ByteSize, Millis, Secs, Throughput};

/// How long the rate is measured over by default: a window shorter than this is not judged, so a
/// quiet moment between two frames is not "too slow". A budget names its own ([`Budget::window`]);
/// this is the cluster's, whose peers are on good links.
pub const RATE_WINDOW: Secs = Secs::new(5);

/// What one transfer may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    /// The longest nothing may move (from the start, or from the last byte).
    pub idle: Secs,
    /// The longest the whole transfer may take; none: no limit but the others.
    pub total: Option<Secs>,
    /// The slowest it may go, measured over [`Budget::window`] once the grace has passed; none: no
    /// floor (the sketch of RF30 had a bare `Throughput`, whose smallest value would still call a
    /// silent window too slow).
    pub floor: Option<Throughput>,
    /// How long the rate is measured over: a transfer is judged against its floor by the bytes it
    /// moved in a window this long, and never by a shorter stretch. Short ([`RATE_WINDOW`]) for
    /// peers on good links; a minute for the S3 front, whose clients on a bad link stall for
    /// seconds and still average well above the floor (REVIEW28 B6-1: N1's per-minute judgement,
    /// kept when its private `Pace` became this type).
    pub window: Secs,
    /// How long after the start the floor is not judged yet (a connection that is still ramping).
    pub grace: Secs,
    /// The most bytes it may carry.
    pub max: ByteSize,
}

/// Why a transfer is over budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Over {
    /// Nothing moved for longer than the budget's `idle`.
    Idle,
    /// The whole transfer took longer than the budget's `total`.
    Total,
    /// A window went slower than the budget's `floor` after the grace.
    TooSlow,
    /// More bytes than the budget's `max`.
    TooBig,
}

impl Over {
    /// The word for a log line.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Over::Idle => "idle",
            Over::Total => "total",
            Over::TooSlow => "too_slow",
            Over::TooBig => "too_big",
        }
    }
}

/// One transfer against its [`Budget`]: `took` when bytes moved, `waited` when the timer fires
/// and none did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Meter {
    budget: Budget,
    started: Millis,
    last_progress: Millis,
    window_start: Millis,
    window_bytes: ByteSize,
    carried: ByteSize,
}

impl Meter {
    /// A meter for a transfer that starts at `now`.
    #[must_use]
    pub const fn new(budget: Budget, now: Millis) -> Meter {
        Meter {
            budget,
            started: now,
            last_progress: now,
            window_start: now,
            window_bytes: ByteSize::ZERO,
            carried: ByteSize::ZERO,
        }
    }

    /// The budget it judges against.
    #[must_use]
    pub const fn budget(&self) -> &Budget {
        &self.budget
    }

    /// How many bytes moved so far.
    #[must_use]
    pub const fn carried(&self) -> ByteSize {
        self.carried
    }

    /// `n` bytes moved at `now`. `Err` as soon as the transfer is over budget: too many bytes,
    /// too long, or, once a [`Budget::window`] is full after the grace, too slow.
    ///
    /// # Errors
    ///
    /// The first [`Over`] that holds, in the order `TooBig`, `Total`, `TooSlow`.
    pub fn took(&mut self, n: ByteSize, now: Millis) -> Result<(), Over> {
        self.carried = self.carried.saturating_add(n);
        self.window_bytes = self.window_bytes.saturating_add(n);
        if !n.is_zero() {
            self.last_progress = now;
        }
        if self.carried > self.budget.max {
            return Err(Over::TooBig);
        }
        self.total_check(now)?;
        if self.window_full(now) {
            let slow = self.rate_too_slow(now);
            self.window_start = now;
            self.window_bytes = ByteSize::ZERO;
            if slow {
                return Err(Over::TooSlow);
            }
        }
        Ok(())
    }

    /// Nothing moved and the timer fired at `now`: `Err` when the silence is over the `idle`, the
    /// whole is over the `total`, or the open window is full and too slow.
    ///
    /// # Errors
    ///
    /// The first [`Over`] that holds, in the order `Total`, `Idle`, `TooSlow`.
    pub fn waited(&self, now: Millis) -> Result<(), Over> {
        self.total_check(now)?;
        if now.saturating_sub(self.last_progress) > self.budget.idle.to_millis() {
            return Err(Over::Idle);
        }
        if self.window_full(now) && self.rate_too_slow(now) {
            return Err(Over::TooSlow);
        }
        Ok(())
    }

    fn total_check(&self, now: Millis) -> Result<(), Over> {
        match self.budget.total {
            Some(total) if now.saturating_sub(self.started) > total.to_millis() => Err(Over::Total),
            _ => Ok(()),
        }
    }

    fn window_full(&self, now: Millis) -> bool {
        now.saturating_sub(self.window_start) >= self.budget.window.to_millis()
    }

    /// The open window's rate is under the floor, and the grace is over.
    fn rate_too_slow(&self, now: Millis) -> bool {
        let Some(floor) = self.budget.floor else {
            return false;
        };
        if now.saturating_sub(self.started) < self.budget.grace.to_millis() {
            return false;
        }
        let ms = now.saturating_sub(self.window_start).get().max(1);
        let per_sec = self.window_bytes.get().saturating_mul(1000) / ms;
        per_sec < floor.get()
    }
}

#[cfg(test)]
#[path = "tests/budget_tests.rs"]
mod tests;

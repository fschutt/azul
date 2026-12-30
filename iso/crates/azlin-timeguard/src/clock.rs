//! The two kinds of clock, as two types that cannot be mixed up.
//!
//! - [`WallTime`]: the time of day. It can jump, when somebody sets the clock.
//! - [`SteadyTime`]: how long this program has been counting. It never jumps and only runs forward, but it means something inside one
//!   run of one program only.
//!
//! A comparison of the two does not compile:
//!
//! ```compile_fail,E0308
//! use azlin_proto::units::Millis;
//! use azlin_timeguard::clock::{SteadyTime, WallTime};
//!
//! let wall = WallTime::from_millis(Millis::new(1));
//! let steady = SteadyTime::after_start(Millis::new(1));
//! let _ = wall == steady;
//! ```
//!
//! The same names, and a comparison that makes sense:
//!
//! ```
//! use azlin_proto::units::Millis;
//! use azlin_timeguard::clock::{SteadyTime, WallTime};
//!
//! let wall = WallTime::from_millis(Millis::new(1));
//! let steady = SteadyTime::after_start(Millis::new(1));
//! assert!(wall == wall.later(Millis::ZERO));
//! assert!(steady == steady.later(Millis::ZERO));
//! ```

use azlin_proto::units::Millis;
use azlin_regbase::LeaderTime;

/// How many milliseconds a second has.
const MILLIS: u64 = 1000;

/// A time of day: milliseconds since 1970-01-01 00:00 UTC. The stamps of the log are whole seconds ([`LeaderTime`]); this is finer,
/// so that a leader who writes 500 entries in a second does not lose a part of a second at each of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WallTime(u64);

impl WallTime {
    /// What the clock of a server shows.
    #[must_use]
    pub const fn from_millis(since_1970: Millis) -> WallTime {
        WallTime(since_1970.get())
    }

    /// The first moment of a second of the log.
    #[must_use]
    pub const fn from_leader(time: LeaderTime) -> WallTime {
        WallTime(time.as_secs().saturating_mul(MILLIS))
    }

    /// The second this moment is in: 10.999 seconds are second 10.
    #[must_use]
    pub const fn whole_secs(self) -> LeaderTime {
        LeaderTime::from_secs(self.0 / MILLIS)
    }

    /// `span` later.
    #[must_use]
    pub const fn later(self, span: Millis) -> WallTime {
        WallTime(self.0.saturating_add(span.get()))
    }

    /// `span` earlier, and 1970 when there is no such time.
    #[must_use]
    pub const fn earlier(self, span: Millis) -> WallTime {
        WallTime(self.0.saturating_sub(span.get()))
    }

    /// Where this time is, seen from `other`.
    #[must_use]
    pub const fn seen_from(self, other: WallTime) -> Offset {
        if self.0 >= other.0 {
            Offset::Ahead(Millis::new(self.0 - other.0))
        } else {
            Offset::Behind(Millis::new(other.0 - self.0))
        }
    }
}

/// How far a clock is from another one, and on which side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offset {
    /// It shows a later time, or the same.
    Ahead(Millis),
    /// It shows an earlier time.
    Behind(Millis),
}

impl Offset {
    /// The distance, whichever side it is on.
    #[must_use]
    pub const fn size(self) -> Millis {
        match self {
            Offset::Ahead(by) | Offset::Behind(by) => by,
        }
    }
}

/// How long the program has been counting. The server reads it from `CLOCK_BOOTTIME`: that one goes on while the machine sleeps, and
/// `CLOCK_MONOTONIC` does not. A virtual machine that slept for an hour would otherwise believe that no time has passed.
///
/// Two readings of two programs, or from before and after a restart, cannot be compared.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SteadyTime(Millis);

/// What a steady clock says about two of its readings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Elapsed {
    /// So much time has passed.
    Passed(Millis),
    /// The second reading is smaller than the first. They are not of the same clock, for example because the program started again.
    NotTheSameClock,
}

impl SteadyTime {
    /// The reading `since` after the start of the count.
    #[must_use]
    pub const fn after_start(since: Millis) -> SteadyTime {
        SteadyTime(since)
    }

    /// `span` later.
    #[must_use]
    pub const fn later(self, span: Millis) -> SteadyTime {
        SteadyTime(self.0.saturating_add(span))
    }

    /// How much time has passed since `earlier`.
    #[must_use]
    pub const fn since(self, earlier: SteadyTime) -> Elapsed {
        if self.0.get() >= earlier.0.get() {
            Elapsed::Passed(self.0.saturating_sub(earlier.0))
        } else {
            Elapsed::NotTheSameClock
        }
    }
}

#[cfg(test)]
#[path = "clock_test.rs"]
mod clock_test;

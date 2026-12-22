//! The time of the person's place: the offset from UTC at the time a message was written, so that a message from the other side of a
//! clock change is not an hour off.

use std::cell::Cell;

/// A clock change falls on a quarter of an hour everywhere: inside one the offset is the same.
const QUARTER_MS: u64 = 15 * 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Clock {
    /// The computer's time zone.
    Local,
    /// A fixed one, seconds east of UTC (the scenes).
    Fixed(i64),
}

impl Clock {
    /// Seconds east of UTC at `ts_ms`.
    pub(crate) fn offset(self, ts_ms: u64) -> i64 {
        use chrono::{Offset, TimeZone};
        match self {
            Clock::Fixed(offset) => offset,
            Clock::Local => i64::try_from(ts_ms)
                .ok()
                .and_then(|ms| chrono::Local.timestamp_millis_opt(ms).earliest())
                .map_or(0, |at| i64::from(at.offset().fix().local_minus_utc())),
        }
    }

    /// [`Clock::offset`] for a long list in the order of time: the time zone is asked once per quarter of an hour.
    pub(crate) fn offsets(self) -> impl Fn(u64) -> i64 {
        let last = Cell::new((u64::MAX, 0));
        move |ts_ms| {
            let quarter = ts_ms / QUARTER_MS;
            let (known, offset) = last.get();
            if known == quarter {
                return offset;
            }
            let offset = self.offset(ts_ms);
            last.set((quarter, offset));
            offset
        }
    }
}

#[cfg(test)]
#[path = "clock_test.rs"]
mod clock_test;

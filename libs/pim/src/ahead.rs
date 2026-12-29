//! Dates that another person's device wrote. That device's clock can be wrong, or its owner chose the date: one that says the year 2100
//! would be the newest for ever, and everything that others write later would give way to it. So a date that is still to come says
//! nothing about when something was written. The chats ([`dated`]) and the shared tasks ([`dated_at`]) ask here.

use chrono::{DateTime, Utc};

/// How far ahead of this device's clock a date may be (ms): five minutes, as far as two honest clocks are apart.
pub const AHEAD_MS: u64 = 5 * 60 * 1000;

/// What a date of another device says.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dated {
    /// When it was written, as far as two honest clocks agree.
    Honest,
    /// A time that is still to come: nothing.
    StillToCome,
}

/// What the date `written` says at `now`, both in ms since 1970.
pub const fn dated(written: u64, now: u64) -> Dated {
    if written <= now.saturating_add(AHEAD_MS) {
        Dated::Honest
    } else {
        Dated::StillToCome
    }
}

/// [`dated`] for moments.
pub fn dated_at(written: DateTime<Utc>, now: DateTime<Utc>) -> Dated {
    // a time before 1970 is long over
    let ms = |at: DateTime<Utc>| u64::try_from(at.timestamp_millis()).unwrap_or_default();
    dated(ms(written), ms(now))
}

#[cfg(test)]
#[path = "ahead_test.rs"]
mod ahead_test;

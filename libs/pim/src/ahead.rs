//! Dates that another person's device wrote. That device's clock can be wrong, or its owner chose the date: one that says the year 2100
//! would be the newest for ever, and everything that others write later would give way to it. So a date that is still to come says
//! nothing about when something was written. The chats ([`dated`]) and the shared tasks ([`dated_by_wall_clock`]) ask here.

use chrono::NaiveDateTime;

/// How far ahead of this device's clock a date may be (ms): five minutes, as far as two honest clocks are apart.
pub const AHEAD_MS: u64 = 5 * 60 * 1000;
/// The same for dates without a time zone: the clocks on two walls of the earth are up to 26 hours apart (UTC-12 and UTC+14).
pub const AHEAD_ON_A_WALL_MS: u64 = 26 * 60 * 60 * 1000 + AHEAD_MS;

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
    within(written, now, AHEAD_MS)
}

/// [`dated`] for dates as the clock on the wall shows them, without a time zone.
pub fn dated_by_wall_clock(written: NaiveDateTime, now: NaiveDateTime) -> Dated {
    // a time before 1970 is long over
    let ms = |at: NaiveDateTime| u64::try_from(at.and_utc().timestamp_millis()).unwrap_or_default();
    within(ms(written), ms(now), AHEAD_ON_A_WALL_MS)
}

const fn within(written: u64, now: u64, ahead: u64) -> Dated {
    if written <= now.saturating_add(ahead) {
        Dated::Honest
    } else {
        Dated::StillToCome
    }
}

#[cfg(test)]
#[path = "ahead_test.rs"]
mod ahead_test;

//! The clock, as a function: whoever needs the time is handed this (or a fixed one in a test).

use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since 1970 now; 0 when the computer's clock is set before 1970.
#[must_use]
pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

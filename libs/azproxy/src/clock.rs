//! The clock, as a function: whoever needs the time is handed this (or a fixed one in a test).

use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

/// The seconds since 1970, as a function the caller hands in.
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// Seconds since 1970 now; 0 when the computer's clock is set before 1970.
#[must_use]
pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

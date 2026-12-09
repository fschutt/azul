//! A rate limit per client: so many signatures per minute for one address. The service keeps the
//! count of each client in memory for the minute it counts, and nothing else about it. The clock
//! is a parameter, so a test moves time without waiting.

use std::{collections::HashMap, sync::Mutex};

/// The length of one counting window, in seconds.
pub const WINDOW_SECS: u64 = 60;
/// The most clients counted at one time. A flood from many addresses cannot grow the table: past
/// this number a new client is told to wait.
pub const MAX_CLIENTS: usize = 10_000;

/// The windows of the clients. Clones are not made: the service owns one.
pub struct Limiter {
    per_window: u32,
    windows: Mutex<HashMap<String, (u64, u32)>>,
}

/// The answer of [`Limiter::allow`] when the client has to wait: how many seconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wait(pub u64);

impl Limiter {
    /// A limiter that lets `per_window` calls of one client through in one window (at least 1).
    #[must_use]
    pub fn new(per_window: u32) -> Limiter {
        Limiter { per_window: per_window.max(1), windows: Mutex::new(HashMap::new()) }
    }

    /// Counts one call of `client` at `now` (seconds).
    ///
    /// # Errors
    ///
    /// The client has used its calls of this window, or the table of clients is full: the time to wait.
    pub fn allow(&self, client: &str, now: u64) -> Result<(), Wait> {
        let mut windows = self.windows.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if windows.len() >= MAX_CLIENTS && !windows.contains_key(client) {
            windows.retain(|_, (start, _)| start.saturating_add(WINDOW_SECS) > now);
            if windows.len() >= MAX_CLIENTS {
                return Err(Wait(WINDOW_SECS));
            }
        }
        let entry = windows.entry(client.to_string()).or_insert((now, 0));
        if entry.0.saturating_add(WINDOW_SECS) <= now {
            *entry = (now, 0);
        }
        if entry.1 >= self.per_window {
            return Err(Wait(entry.0.saturating_add(WINDOW_SECS).saturating_sub(now).max(1)));
        }
        entry.1 += 1;
        Ok(())
    }

    /// How many clients are counted now (for the tests and the health answer).
    #[must_use]
    pub fn clients(&self) -> usize {
        self.windows.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len()
    }
}

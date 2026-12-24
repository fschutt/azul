//! When something was changed, so that all devices agree on what came later.
//!
//! A stamp is the time of the device, but never earlier than a stamp that the device has seen. So whoever has seen a value and changes it
//! always comes after it, also when the clock of the device is wrong. The clocks decide only between people who did not see each other's change.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::ids::{BadId, DeviceTag};

/// The latest time that a stamp has (the end of the year 9999), in milliseconds since 1970. A file with a later one is damaged: nobody could
/// change anything after it.
pub const MAX_MS: u64 = 253_402_300_799_999;

/// The moment of a change. In a file: `1766534400123.0.0123456789abcdef`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Stamp {
    /// Milliseconds since 1970.
    pub ms: u64,
    /// Counts the changes of the same millisecond, or of a clock that stands behind.
    pub count: u32,
    /// The device: two devices never make the same stamp.
    pub device: DeviceTag,
}

impl fmt::Display for Stamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.ms, self.count, self.device)
    }
}

impl From<Stamp> for String {
    fn from(stamp: Stamp) -> String {
        stamp.to_string()
    }
}

impl TryFrom<String> for Stamp {
    type Error = BadId;

    fn try_from(text: String) -> Result<Stamp, BadId> {
        let mut parts = text.split('.');
        let (Some(ms), Some(count), Some(device), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
            return Err(BadId);
        };
        let ms: u64 = ms.parse().map_err(|_| BadId)?;
        if ms > MAX_MS {
            return Err(BadId);
        }
        Ok(Stamp { ms, count: count.parse().map_err(|_| BadId)?, device: DeviceTag::read(device)? })
    }
}

/// The clock of a device in one project.
#[derive(Debug, Clone)]
pub struct Clock {
    device: DeviceTag,
    last: (u64, u32),
}

impl Clock {
    /// A clock that has seen nothing. Whoever starts one shows it every stamp of the project first ([`Clock::saw`]).
    #[must_use]
    pub fn new(device: DeviceTag) -> Clock {
        Clock { device, last: (0, 0) }
    }

    /// The device.
    #[must_use]
    pub fn device(&self) -> DeviceTag {
        self.device
    }

    /// The stamp of a change that is made now; `wall`: milliseconds since 1970 by the clock of the computer.
    pub fn tick(&mut self, wall: u64) -> Stamp {
        let wall = wall.min(MAX_MS);
        self.last = match self.last {
            (ms, _) if wall > ms => (wall, 0),
            (ms, count) => match count.checked_add(1) {
                Some(count) => (ms, count),
                None => (ms.saturating_add(1).min(MAX_MS), 0),
            },
        };
        Stamp { ms: self.last.0, count: self.last.1, device: self.device }
    }

    /// The device has seen `stamp`: its next change comes after it.
    pub fn saw(&mut self, stamp: Stamp) {
        self.last = self.last.max((stamp.ms.min(MAX_MS), stamp.count));
    }
}

#[cfg(test)]
#[path = "stamp_test.rs"]
mod tests;

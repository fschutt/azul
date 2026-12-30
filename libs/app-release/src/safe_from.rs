//! The line `safe-from` of a signed list: which versions have a security hole that is known.
//!
//! ```text
//! safe-from 0.2.4      every version below 0.2.4 has one
//! safe-from none       none is known
//! safe-from not-yet    every version has one, also the one on offer, and there is no fix
//! ```
//!
//! The line stands beside every version on offer, and no list forgets a hole that the one before it named. The versions are ordered by
//! [`crate::version`]: 8.4.10 is above 8.4.9, and `1.2.0-rc.1` is below `1.2.0`. An ending such as `-p101` is refused.

use crate::{
    refusal::{refuse, Refusal, Why},
    version,
};

/// The value of the line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SafeFrom {
    /// None of them.
    NoHoleKnown,
    /// Every version below this one.
    Version(String),
    /// All of them: nobody has a fix.
    NotYet,
}

impl SafeFrom {
    /// Reads `none`, `not-yet` or a version.
    #[must_use]
    pub fn parse(value: &str) -> Option<SafeFrom> {
        match value {
            "none" => Some(SafeFrom::NoHoleKnown),
            "not-yet" => Some(SafeFrom::NotYet),
            version if version::is_version(version) => Some(SafeFrom::Version(version.to_string())),
            _ => None,
        }
    }

    /// The value of a line `safe-from` beside the version `offered`.
    ///
    /// # Errors
    ///
    /// [`Why::Unreadable`]: none of the three values, or `offered` is no version, or the value is a version above `offered`. Nobody could
    /// get that one: the line has to say `not-yet` then.
    pub fn read(value: &str, offered: &str) -> Result<SafeFrom, Refusal> {
        if !version::is_version(offered) {
            return refuse(
                Why::Unreadable,
                "a safe-from beside something that is no version",
            );
        }
        match SafeFrom::parse(value) {
            None => refuse(
                Why::Unreadable,
                "a safe-from that is no version, not none and not not-yet",
            ),
            Some(safe) if safe.is_above(offered) => {
                refuse(Why::Unreadable, "a safe-from above the version on offer")
            }
            Some(safe) => Ok(safe),
        }
    }

    /// The text of the line.
    #[must_use]
    pub fn text(&self) -> &str {
        match self {
            SafeFrom::NoHoleKnown => "none",
            SafeFrom::Version(version) => version,
            SafeFrom::NotYet => "not-yet",
        }
    }

    /// Whether `version` has a known hole. An update from a version that has one to a version that has none is a security fix.
    /// A text that is no version has one: nobody can say that it is above the hole.
    #[must_use]
    pub fn has_hole(&self, version: &str) -> bool {
        match self {
            SafeFrom::NoHoleKnown => false,
            SafeFrom::Version(safe) => {
                !version::is_version(version) || version::newer(safe, version)
            }
            SafeFrom::NotYet => true,
        }
    }

    /// Whether this names a safe version that is newer than `offered`.
    #[must_use]
    pub fn is_above(&self, offered: &str) -> bool {
        match self {
            SafeFrom::Version(safe) => version::newer(safe, offered),
            SafeFrom::NoHoleKnown | SafeFrom::NotYet => false,
        }
    }

    /// Whether this, the value beside the version `beside` of one channel, is ahead of `offered`, the newest version of another one. The fix
    /// 0.4.0-beta.2 says nothing of the version 0.3.2 of the stable channel, which may have the same fix.
    #[must_use]
    pub fn is_ahead_of(&self, beside: &str, offered: &str) -> bool {
        match self {
            SafeFrom::NoHoleKnown | SafeFrom::Version(_) => self.is_above(offered),
            SafeFrom::NotYet => version::newer(beside, offered),
        }
    }

    /// Whether this forgets a hole that `before` named, the value beside the older version `offered`.
    ///
    /// After `not-yet` beside 0.2.5 only a version above 0.2.5 can be the fix: `safe-from 0.2.5` would call the version safe that has the hole.
    #[must_use]
    pub fn forgets(&self, before: &SafeFrom, offered: &str) -> bool {
        match (self, before) {
            (_, SafeFrom::NoHoleKnown) | (SafeFrom::NotYet, _) => false,
            (SafeFrom::NoHoleKnown, SafeFrom::Version(_) | SafeFrom::NotYet) => true,
            (SafeFrom::Version(now), SafeFrom::Version(before)) => version::newer(before, now),
            (SafeFrom::Version(now), SafeFrom::NotYet) => !version::newer(now, offered),
        }
    }
}

#[cfg(test)]
#[path = "safe_from_test.rs"]
mod tests;

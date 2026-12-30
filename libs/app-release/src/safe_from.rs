//! The line `safe-from` of a signed list: which versions have a security hole that is known.
//!
//! ```text
//! safe-from 0.2.4      every version below 0.2.4 has one
//! safe-from none       none is known
//! ```
//!
//! The line stands beside every version on offer, and it never goes down from one list to the next. The versions are ordered by
//! [`crate::version`]: 8.4.10 is above 8.4.9, and `1.2.0-p1` is below `1.2.0`.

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
}

impl SafeFrom {
    /// Reads `none` or a version.
    #[must_use]
    pub fn parse(value: &str) -> Option<SafeFrom> {
        match value {
            "none" => Some(SafeFrom::NoHoleKnown),
            version if version::is_version(version) => Some(SafeFrom::Version(version.to_string())),
            _ => None,
        }
    }

    /// The value of a line `safe-from` beside the version `offered`.
    ///
    /// # Errors
    ///
    /// [`Why::Unreadable`]: neither `none` nor a version, or one above `offered`. Nobody could get a version without the hole then.
    pub fn read(value: &str, offered: &str) -> Result<SafeFrom, Refusal> {
        match SafeFrom::parse(value) {
            None => refuse(
                Why::Unreadable,
                "a safe-from that is no version and not none",
            ),
            Some(safe) if safe.has_hole(offered) => {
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
        }
    }

    /// Whether `version` has a known hole. An update of such a version is a security fix.
    #[must_use]
    pub fn has_hole(&self, version: &str) -> bool {
        match self {
            SafeFrom::NoHoleKnown => false,
            SafeFrom::Version(safe) => version::newer(safe, version),
        }
    }

    /// Whether this names fewer versions than `before`: a hole that was known would be forgotten.
    #[must_use]
    pub fn is_below(&self, before: &SafeFrom) -> bool {
        match (self, before) {
            (_, SafeFrom::NoHoleKnown) => false,
            (SafeFrom::NoHoleKnown, SafeFrom::Version(_)) => true,
            (SafeFrom::Version(now), SafeFrom::Version(before)) => version::newer(before, now),
        }
    }
}

#[cfg(test)]
#[path = "safe_from_test.rs"]
mod tests;

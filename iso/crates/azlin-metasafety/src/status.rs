//! What a stuck server says about itself (planning/architecture.md section 2.4: "names the entry in its status line and pages
//! (`service-lost`, 4.1)").
//!
//! The text comes from the number and the hash of the entry alone. It holds no part of the entry: a line of the status is read by more
//! people than the log.

use std::fmt;

use crate::crashloop::STOPS_BEFORE_GIVING_UP;
use crate::guard::LeftAlone;

/// The word of the notice's reason, for the table of notices.
pub const STUCK_REASON: &str = "stuck-entry";

/// The line of the status and the text of the notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StuckLine(pub LeftAlone);

impl fmt::Display for StuckLine {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let index = self.0.at().index;
        let entry = self.0.at().entry.short();
        match &self.0 {
            LeftAlone::Stops(_) => write!(
                out,
                "entry {index} ({entry}) stopped this server {STOPS_BEFORE_GIVING_UP} times and is not tried again; \
                 `azctl meta skip {index}` looks whether it can be passed over"
            ),
            LeftAlone::SkipDoesNotHold { why, .. } => write!(
                out,
                "entry {index} ({entry}) was to be passed over, and the word for it does not count any more: {why}; \
                 `azctl meta skip {index}` signs it again"
            ),
        }
    }
}

#[cfg(test)]
#[path = "status_test.rs"]
mod tests;

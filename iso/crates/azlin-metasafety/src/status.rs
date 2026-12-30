//! What a stuck server says about itself (planning/architecture.md section 2.4: "names the entry in its status line and pages
//! (`service-lost`, 4.1)").
//!
//! The text comes from the number and the hash of the entry alone. It holds no part of the entry: a line of the status is read by more
//! people than the log.

use std::fmt;

use crate::crashloop::{Stuck, STOPS_BEFORE_GIVING_UP};

/// The word of the notice's reason, for the table of notices.
pub const STUCK_REASON: &str = "stuck-entry";

/// The line of the status and the text of the notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StuckLine(pub Stuck);

impl fmt::Display for StuckLine {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Stuck { index, entry } = self.0;
        write!(
            out,
            "entry {index} ({}) stopped this server {STOPS_BEFORE_GIVING_UP} times and is not tried again; \
             `azctl meta skip {index}` looks whether it can be passed over",
            entry.short()
        )
    }
}

#[cfg(test)]
#[path = "status_test.rs"]
mod tests;

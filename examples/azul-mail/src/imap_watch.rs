//! Waiting for the server to say that a folder changed: IMAP IDLE (RFC 2177), so that new mail shows
//! within a second or two instead of at the next five-minute Send / Receive. No azul types: tested
//! without a window; `ui_watch.rs` runs it on an azul Thread for the folder the window shows.
//!
//! IDLE needs a connection of its own that stays open, and the window keeps one for one folder at a
//! time: the shown folder of the shown IMAP account on a desktop. A phone does not: the system
//! suspends an app in the background and closes its connections, so there is nothing to wait on
//! there. A phone gets the five-minute Send / Receive while the app is in front, and the first one
//! the moment it comes back (the clock is due by then). The wait is cut into slices so that the
//! thread sees its stop signal within one slice.

use std::time::Duration;

use crate::sync::{IdleEvent, MailSource, SyncError};

/// How long one wait is.
pub const SLICE: Duration = Duration::from_secs(30);

/// Why the watch ended without an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// `stop` said so, or nobody listens to the changes any more.
    Stopped,
    /// The server has no IDLE: the window polls instead.
    Unsupported,
}

/// Opens the folder `server_name` and waits for changes: `changed` is called for each one and
/// answers whether anybody listens still; `stop` is asked before every slice.
///
/// # Errors
///
/// The server refused the folder or the connection broke.
pub fn watch(
    source: &mut dyn MailSource,
    server_name: &str,
    slice: Duration,
    stop: &mut dyn FnMut() -> bool,
    changed: &mut dyn FnMut() -> bool,
) -> Result<Ended, SyncError> {
    source.select(server_name)?;
    loop {
        if stop() {
            return Ok(Ended::Stopped);
        }
        match source.idle_wait(slice)? {
            IdleEvent::Unsupported => return Ok(Ended::Unsupported),
            IdleEvent::Quiet => {}
            IdleEvent::Changed => {
                if !changed() {
                    return Ok(Ended::Stopped);
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "imap_watch_test.rs"]
mod imap_watch_test;

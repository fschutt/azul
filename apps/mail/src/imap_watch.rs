//! Waiting for the server to say that a folder changed: IMAP IDLE (RFC 2177) and, for a JMAP account, the server's
//! event stream ([`crate::event_stream`]), so that new mail shows
//! within a second or two instead of at the next five-minute Send / Receive. No azul types: tested
//! without a window; `ui_watch.rs` runs it on an azul Thread for the folder the window shows.
//!
//! IDLE needs a connection of its own that stays open, and the window keeps one for one folder at a
//! time: the shown folder of the shown IMAP account on a desktop, the Inbox on a phone where the app
//! runs on in the background. Else a phone has none: the system suspends an app in the background and
//! closes its connections, so there is nothing to wait on there. It gets the five-minute Send / Receive
//! while the app is in front, the first one the moment it comes back (the clock is due by then), and
//! one whenever the system wakes it for a look. The wait is cut into slices so that the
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

/// What can be waited on for the server's word: a connection that opens a folder and then waits.
pub trait Waiter {
    /// Opens the folder `server_name` (IMAP) or the stream of the account (JMAP).
    ///
    /// # Errors
    ///
    /// The server refused the folder or the connection broke.
    fn open(&mut self, server_name: &str) -> Result<(), SyncError>;

    /// Waits at most `slice` for the server to say that the folder changed.
    ///
    /// # Errors
    ///
    /// The connection broke.
    fn wait(&mut self, slice: Duration) -> Result<IdleEvent, SyncError>;
}

/// A source of mail waits with IDLE.
impl<T: MailSource + ?Sized> Waiter for T {
    fn open(&mut self, server_name: &str) -> Result<(), SyncError> {
        self.select(server_name).map(|_| ())
    }

    fn wait(&mut self, slice: Duration) -> Result<IdleEvent, SyncError> {
        self.idle_wait(slice)
    }
}

/// Opens the folder `server_name` and waits for changes: `changed` is called for each one and
/// answers whether anybody listens still; `stop` is asked before every slice.
///
/// # Errors
///
/// The server refused the folder or the connection broke.
pub fn watch(
    source: &mut dyn Waiter,
    server_name: &str,
    slice: Duration,
    stop: &mut dyn FnMut() -> bool,
    changed: &mut dyn FnMut() -> bool,
) -> Result<Ended, SyncError> {
    source.open(server_name)?;
    loop {
        if stop() {
            return Ok(Ended::Stopped);
        }
        match source.wait(slice)? {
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

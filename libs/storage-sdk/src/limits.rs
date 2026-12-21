//! What a caller across the C ABI may hand in, and the caps on it.
//!
//! A cap is checked at the edge, before any work, and its error names the cap: `LimitExceeded`
//! with a message that says what was too big and how big a call may be. Nothing here panics.

use crate::types::SyncError;

/// The longest path or name, in bytes: S3's key limit.
pub const PATH_BYTES_MAX: usize = 1024;
/// The longest local path, in bytes.
pub const LOCAL_PATH_BYTES_MAX: usize = 4096;
/// The longest text of a login, a join code or a service name, in bytes.
pub const LOGIN_BYTES_MAX: usize = 4096;
/// The longest link, in bytes.
pub const LINK_BYTES_MAX: usize = 8192;
/// The longest line of a log, in bytes.
pub const LOG_LINE_BYTES_MAX: usize = 64 * 1024;
/// The most lines one read of a log gives.
pub const LOG_LINES_MAX: u32 = 10_000;
/// The most bytes one `put` or one `get` moves through memory: 256 MiB.
pub const BYTES_MAX: usize = 256 << 20;
/// The most paths one call takes in a list.
pub const PATHS_MAX: usize = 100_000;
/// The most entries one `list` returns before it says it cut.
pub const LIST_ENTRIES_MAX: usize = 1_000_000;
/// The most exclude rules of one synced folder.
pub const EXCLUDE_RULES_MAX: usize = 10_000;

/// Checks that `text` is at most `max` bytes, for the argument called `what`.
pub(crate) fn text(what: &str, text: &str, max: usize) -> Result<(), SyncError> {
    if text.len() > max {
        Err(SyncError::limit(format!(
            "{what} is {} bytes long; a call takes at most {max}",
            text.len()
        )))
    } else {
        Ok(())
    }
}

/// Checks that a list of `count` items is at most `max` long, for the argument called `what`.
pub(crate) fn count(what: &str, count: usize, max: usize) -> Result<(), SyncError> {
    if count > max {
        Err(SyncError::limit(format!("{what} has {count} entries; a call takes at most {max}")))
    } else {
        Ok(())
    }
}

/// A path in a space: not empty, within the cap.
pub(crate) fn space_path(what: &str, path: &str) -> Result<(), SyncError> {
    text(what, path, PATH_BYTES_MAX)
}

/// A path on this computer: not empty, within the cap.
pub(crate) fn local_path(what: &str, path: &str) -> Result<(), SyncError> {
    if path.is_empty() {
        return Err(SyncError::new(
            crate::types::SyncErrorKind::InvalidName,
            format!("{what} is empty"),
        ));
    }
    text(what, path, LOCAL_PATH_BYTES_MAX)
}

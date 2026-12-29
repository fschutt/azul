//! The two ways out of a [`Foreign`], for the crates that start a program in it.
//!
//! A program that is started gets the path of its folder, and a lock of the system gets its handle. Only `libs/run-program` and `libs/walls`
//! may call these. The compiler cannot say that, so the gate of the file calls does: a call in another crate needs a line in its register.

use std::path::Path;

use crate::Foreign;

/// The path that the folder was opened by, for the command line, the environment or the profile of a program that starts.
///
/// It is a name and not the folder: who opens it again can meet something else there.
#[must_use]
pub fn path_of(folder: &Foreign) -> &Path {
    folder.opened_by()
}

/// The open folder, for a lock that is told which folder a program may use, or for the folder that a program begins in.
#[cfg(unix)]
#[must_use]
pub fn handle_of(folder: &Foreign) -> std::os::fd::BorrowedFd<'_> {
    folder.held().handle()
}

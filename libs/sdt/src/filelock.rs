//! A lock for a read-modify-write of a file: two programs (or two threads) that each read a counter or a list, change it and write
//! it back lose one of the changes unless one waits for the other.
//!
//! The lock is a file next to the one that is changed ([`beside`]), held through the operating system (`File::lock`): it is given back
//! when the file that [`hold`] returns is dropped, and also when the process ends, so a program that was killed leaves no lock behind.

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::error::{Result, SdtError};

/// The lock file of `path`: the same name with the extension `lock`.
#[must_use]
pub fn beside(path: &Path) -> PathBuf {
    path.with_extension("lock")
}

/// Makes the lock file `lock` (its folder must be there) and waits until this call holds it. The lock ends when the returned file is dropped.
///
/// # Errors
///
/// `sdt-io` when the file cannot be made or locked.
pub fn hold(lock: &Path) -> Result<fs::File> {
    let io = |error: std::io::Error| SdtError::io(format!("{}: {error}", lock.display()));
    let file = fs::OpenOptions::new().create(true).truncate(false).write(true).open(lock).map_err(io)?;
    file.lock().map_err(io)?;
    Ok(file)
}

#[cfg(test)]
#[path = "filelock_test.rs"]
mod tests;

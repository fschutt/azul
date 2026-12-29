//! Which file a path is, its rights, and the room on a disk.

#[cfg(unix)]
use std::fs::File;
use std::{
    fs::{self, Metadata},
    io,
    path::Path,
};

#[cfg(unix)]
pub use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
#[cfg(windows)]
#[path = "fs_windows.rs"]
mod system;
#[cfg(windows)]
pub use system::{closed_to_others, free, DirBuilderExt, OpenOptionsExt};

/// The disk and the number of a file: two paths with the same one are the same file.
pub type Identity = (u64, u64);

/// The one of what `path` names, not of what it leads to when it is a link.
///
/// # Errors
///
/// The one of the system.
#[cfg(unix)]
pub fn identity(path: &Path) -> io::Result<Identity> {
    fs::symlink_metadata(path).map(|meta| of_metadata(&meta))
}

/// The one of an open file.
///
/// # Errors
///
/// The one of the system.
#[cfg(unix)]
pub fn identity_of(file: &File) -> io::Result<Identity> {
    file.metadata().map(|meta| of_metadata(&meta))
}

#[cfg(unix)]
fn of_metadata(meta: &Metadata) -> Identity {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino())
}

#[cfg(windows)]
pub use system::{identity, identity_of};

/// Says who may read, write and enter `path`, as `chmod` does. On Windows the list of the folder above says it (see [`super`]).
///
/// # Errors
///
/// The one of the system.
pub fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    #[cfg(unix)]
    return fs::set_permissions(path, <fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(mode));
    #[cfg(windows)]
    {
        let _ = mode;
        fs::symlink_metadata(path).map(|_| ())
    }
}

/// Gives `path` to the group of the runner with the rights `mode`. On Windows the list of the folder above lets the runner in.
///
/// # Errors
///
/// The one of the system.
pub fn share(path: &Path, mode: u32, group: Option<u32>) -> io::Result<()> {
    #[cfg(unix)]
    if let Some(group) = group {
        std::os::unix::fs::chown(path, None, Some(group))?;
    }
    #[cfg(windows)]
    let _ = group;
    set_mode(path, mode)
}

/// Whether [`share`] would change nothing.
#[must_use]
pub fn shared_as(meta: &Metadata, mode: u32, group: u32) -> bool {
    #[cfg(unix)]
    return std::os::unix::fs::MetadataExt::gid(meta) == group && std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o777 == mode;
    #[cfg(windows)]
    {
        let _ = (meta, mode, group);
        true
    }
}

/// Whether nobody but the owner may do anything with `path` (on Windows: nobody but he, the system and the administrators).
///
/// # Errors
///
/// A sentence that says who may, or the error of the system.
pub fn closed(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        let meta = fs::symlink_metadata(path).map_err(|error| format!("{}: {error}", path.display()))?;
        if std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o077 != 0 {
            return Err(format!("{} is open to other users: chmod 700 it", path.display()));
        }
        Ok(())
    }
    #[cfg(windows)]
    system::closed_to_others(path)
}

/// Waits until the names in a folder are on the disk. Windows writes them by itself and has no call for it.
///
/// # Errors
///
/// The one of the system.
pub fn sync_folder(folder: &Path) -> io::Result<()> {
    #[cfg(unix)]
    return File::open(folder)?.sync_all();
    #[cfg(windows)]
    fs::symlink_metadata(folder).map(|_| ())
}

/// When a file was last changed or renamed, in seconds and parts of one; on Windows, when it was last written.
#[must_use]
pub fn changed(meta: &Metadata) -> (i64, i64) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        (meta.ctime(), meta.ctime_nsec())
    }
    #[cfg(windows)]
    {
        // Steps of 100 nanoseconds.
        let steps = i64::try_from(std::os::windows::fs::MetadataExt::last_write_time(meta)).unwrap_or(i64::MAX);
        (steps / 10_000_000, steps % 10_000_000 * 100)
    }
}

/// The bytes that are free on the disk of `folder`; `None` when the system does not say.
#[cfg(unix)]
#[must_use]
pub fn free(folder: &Path) -> Option<u64> {
    let disk = rustix::fs::statvfs(folder).ok()?;
    Some(disk.f_bavail.saturating_mul(disk.f_frsize))
}

/// Puts a file of code of all sites into a folder of one: a link that the site cannot write through. Windows gives links to administrators only, so there it
/// is a second name of the file, whose list stays the one of the first.
///
/// # Errors
///
/// The one of the system.
pub fn lend(file: &Path, to: &Path) -> io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(file, to);
    #[cfg(windows)]
    fs::hard_link(file, to)
}

#[cfg(test)]
#[path = "fs_test.rs"]
mod tests;

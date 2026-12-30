//! The free space of the disk a folder lies on, and a file that is there whole or not at all.

use std::{fs, io, io::Write as _, path::Path};

/// Puts `bytes` into the place of the file `path`. When the power fails in between, the file is the old one or the new one. The new bytes
/// stand beside it as `*.new` until they are on the disk.
///
/// # Errors
///
/// The old file is still there.
pub(crate) fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let new = path.with_extension("new");
    let mut file = fs::File::create(&new)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&new, path)
}

/// Bytes a program that is not the super user may still write on the disk of `path`; `None` when
/// the system does not say (then no free-space rule is applied, and the spool cap still is).
#[cfg(unix)]
#[must_use]
pub fn free_bytes(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `statvfs` is plain data that the call below fills; `c_path` is a valid C string.
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c_path` outlives the call and `stats` is a valid, writable `statvfs`.
    let status = unsafe { libc::statvfs(c_path.as_ptr(), &mut stats) };
    if status != 0 {
        return None;
    }
    #[allow(clippy::unnecessary_cast)]
    Some((stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64))
}

/// Bytes free: not known on this system.
#[cfg(not(unix))]
#[must_use]
pub fn free_bytes(_path: &Path) -> Option<u64> {
    None
}

//! Folders and files of the routing cache and the offline areas: for this user alone (`rwx------` and
//! `rw-------` on Unix, whatever the umask is). Plain `std`, so that the crate stays free of other
//! dependencies.

use std::{fs, io, path::Path};

/// Makes `dir` and the folders above it that are missing, `rwx------`.
pub(crate) fn make_dirs(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

/// Writes `bytes` to `path` (a file made here is `rw-------`), the folder made first.
pub(crate) fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        make_dirs(dir)?;
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    io::Write::write_all(&mut options.open(path)?, bytes)
}

#[cfg(test)]
#[path = "private_fs_test.rs"]
mod tests;

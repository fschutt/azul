//! The folders and files that only this user opens: the store folder, the node folder, the files of a job and the pid files of a run.
//!
//! A folder is made with mode 0700 and a file with mode 0600. [`open_root`] checks a folder that is there: it belongs to the user that
//! runs azci, and only that user writes in it. A folder that others could read is closed to them.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

/// `fs::write`, with mode 0600 for a file that is new.
pub fn write(path: &Path, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    create(path)?.write_all(bytes.as_ref())
}

/// `File::create`, with mode 0600 for a file that is new.
pub fn create(path: &Path) -> io::Result<File> {
    options().write(true).create(true).truncate(true).open(path)
}

/// A file opened for appending, made with mode 0600 when it is missing.
pub fn append(path: &Path) -> io::Result<File> {
    options().append(true).create(true).open(path)
}

fn options() -> OpenOptions {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

/// Makes a folder and the folders above it that are missing, each with mode 0700.
pub fn make_folder(folder: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(folder)
    }
}

/// The folder of a store, made with mode 0700 when it is missing, and checked when it is there: it belongs to the user that runs azci
/// (root runs in a folder of any owner), and the write bits of group and others are clear. A folder that others can read is closed to them.
/// The refusal names the folder and its mode.
pub fn open_root(root: &Path) -> Result<(), String> {
    let failed = |e: io::Error| format!("{}: {e}", root.display());
    make_folder(root).map_err(failed)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let meta = fs::metadata(root).map_err(failed)?;
        // SAFETY: geteuid reads the user id of this process and always succeeds.
        let me = unsafe { libc::geteuid() };
        if meta.uid() != me && me != 0 {
            return Err(format!("{}: the folder belongs to another account (user id {}), and AzCI keeps its files in a folder of the user that runs it", root.display(), meta.uid()));
        }
        let mode = meta.mode() & 0o7777;
        if mode & 0o022 != 0 {
            return Err(format!(
                "{}: the folder has mode {mode:04o}, and other accounts can write in it, so its files may have been changed. Look through it, then run: chmod 700 {}",
                root.display(),
                root.display()
            ));
        }
        if mode & 0o077 != 0 {
            fs::set_permissions(root, fs::Permissions::from_mode(0o700)).map_err(failed)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "private_test.rs"]
mod tests;

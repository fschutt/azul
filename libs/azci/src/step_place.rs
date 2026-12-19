//! Puts a file of a restore below the checkout through open folders, so a link made after the check cannot send it elsewhere.
//!
//! The check of `cache_step::real_folders_below` looks at the folders by name, and the move that follows looks at the names again: a
//! process that swaps a folder for a link in between sends the write outside of the checkout. [`place_below`] holds each folder open
//! (`openat` with `O_NOFOLLOW`), makes a missing one with `mkdirat` in the folder it holds, and moves the file with `renameat` into the
//! last folder it holds. A link on the way is refused with one line. The calls are direct system calls through `libc`.

use std::path::Path;

/// The most parts of the path of an output (a longer path is refused with one line).
pub const MOST_PARTS: usize = 64;

/// Moves the file `from` to `rel` below the folder `root`, making the folders of `rel` that are missing. Where `rel` names a link, the
/// link is replaced and not followed.
#[cfg(unix)]
pub fn place_below(root: &Path, rel: &str, from: &Path) -> Result<(), String> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Component;

    struct Dir(libc::c_int);
    impl Drop for Dir {
        fn drop(&mut self) {
            // SAFETY: the handle was opened by this module and is closed once.
            unsafe { libc::close(self.0) };
        }
    }
    let name_of = |bytes: &[u8]| CString::new(bytes).map_err(|_| format!("{rel}: the path of an output holds a zero byte"));
    let mut names = Vec::new();
    for part in Path::new(rel).components() {
        let Component::Normal(name) = part else {
            return Err(format!("{rel}: the path of an output holds a part that is no plain name"));
        };
        names.push(name_of(name.as_bytes())?);
    }
    let Some((last, folders)) = names.split_last() else {
        return Err(format!("{rel}: the path of an output is empty"));
    };
    if names.len() > MOST_PARTS {
        return Err(format!("{rel}: the path of an output has more than {MOST_PARTS} parts"));
    }
    let start = CString::new(root.as_os_str().as_bytes()).map_err(|_| format!("{}: the path holds a zero byte", root.display()))?;
    // SAFETY: `start` is a C string that lives through the call.
    let raw = unsafe { libc::open(start.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC) };
    if raw < 0 {
        return Err(format!("{}: {}", root.display(), std::io::Error::last_os_error()));
    }
    let mut held = Dir(raw);
    let mut shown = root.to_path_buf();
    for name in folders {
        shown.push(std::ffi::OsStr::from_bytes(name.as_bytes()));
        // SAFETY: `held.0` is an open folder and `name` a C string that lives through the call.
        let made = unsafe { libc::mkdirat(held.0, name.as_ptr(), 0o777) };
        if made < 0 {
            let why = std::io::Error::last_os_error();
            if why.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(format!("{}: {why}", shown.display()));
            }
        }
        // SAFETY: as above; O_NOFOLLOW makes a link at `name` an error.
        let next = unsafe { libc::openat(held.0, name.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
        if next < 0 {
            let why = std::io::Error::last_os_error();
            return Err(match why.raw_os_error() {
                Some(libc::ELOOP | libc::ENOTDIR) => {
                    format!("{}: a symbolic link or a file where a folder of the checkout belongs; the step cache restores into real folders only", shown.display())
                }
                _ => format!("{}: {why}", shown.display()),
            });
        }
        held = Dir(next);
    }
    let source = CString::new(from.as_os_str().as_bytes()).map_err(|_| format!("{}: the path holds a zero byte", from.display()))?;
    // SAFETY: both names are C strings that live through the call, and `held.0` is an open folder.
    let moved = unsafe { libc::renameat(libc::AT_FDCWD, source.as_ptr(), held.0, last.as_ptr()) };
    if moved < 0 {
        return Err(format!("{}: {}", root.join(rel).display(), std::io::Error::last_os_error()));
    }
    Ok(())
}

/// Moves the file `from` to `rel` below the folder `root` (a platform without `openat`: the folders are checked by name).
#[cfg(not(unix))]
pub fn place_below(root: &Path, rel: &str, from: &Path) -> Result<(), String> {
    crate::cache_step::real_folders_below(root, rel)?;
    let target = root.join(rel);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::rename(from, &target).map_err(|e| format!("{}: {e}", target.display()))
}

#[cfg(test)]
#[path = "step_place_test.rs"]
mod tests;

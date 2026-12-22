//! Puts the files of a restore below the checkout through open folders, so a link made after the check cannot send them elsewhere.
//!
//! The check of `cache_step::real_folders_below` looks at the folders by name, and the move that follows looks at the names again: a
//! process that swaps a folder for a link in between sends the write outside of the checkout. [`place_below`] holds each folder open
//! (`openat` with `O_NOFOLLOW`), makes a missing one with `mkdirat` in the folder it holds, and moves the file with `renameat` into the
//! last folder it holds. [`copy_below`] does the same for an entry that is copied (a folder, a file or a link). A link on the way is
//! refused with one line. The calls are direct system calls through `libc`.

use std::path::{Path, PathBuf};

/// Whether a name in the folder of a job is one of azci's own: the home and the temporary files of the job, the values of an action, the files
/// that a step writes for the next one. They are outside of the workspace on GitHub, so no artifact, cache or page takes them.
pub fn is_ours(name: &str) -> bool {
    name == ".azci-job" || name.starts_with(".azci-github-")
}

/// The most parts of the path of an output (a longer path is refused with one line).
pub const MOST_PARTS: usize = 64;

/// An open folder, closed when it goes.
#[cfg(unix)]
struct Dir(libc::c_int);

#[cfg(unix)]
impl Drop for Dir {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by this module and is closed once.
        unsafe { libc::close(self.0) };
    }
}

/// Holds the folders of `rel` below `root` open one by one (`mkdirat` for a folder that is missing, `openat` with `O_NOFOLLOW`), and
/// returns the last folder, the name below it and the path as shown in a message. With `whole` the last part is a folder as well.
#[cfg(unix)]
fn walk(root: &Path, rel: &str, whole: bool) -> Result<(Dir, std::ffi::CString, PathBuf), String> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Component;

    let mut names = Vec::new();
    for part in Path::new(rel).components() {
        let Component::Normal(name) = part else {
            return Err(format!("{rel}: the path of an output holds a part that is no plain name"));
        };
        names.push(CString::new(name.as_bytes()).map_err(|_| format!("{rel}: the path of an output holds a zero byte"))?);
    }
    if names.is_empty() {
        return Err(format!("{rel}: the path of an output is empty"));
    }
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
    let folders = if whole { names.len() } else { names.len() - 1 };
    for name in &names[..folders] {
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
    let last = names.pop().expect("a path with a part");
    Ok((held, last, shown))
}

/// Moves the file `from` to `rel` below the folder `root`, making the folders of `rel` that are missing. Where `rel` names a link, the
/// link is replaced and not followed.
#[cfg(unix)]
pub fn place_below(root: &Path, rel: &str, from: &Path) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    let (held, last, _) = walk(root, rel, false)?;
    let source = std::ffi::CString::new(from.as_os_str().as_bytes()).map_err(|_| format!("{}: the path holds a zero byte", from.display()))?;
    // SAFETY: both names are C strings that live through the call, and `held.0` is an open folder.
    let moved = unsafe { libc::renameat(libc::AT_FDCWD, source.as_ptr(), held.0, last.as_ptr()) };
    if moved < 0 {
        return Err(format!("{}: {}", root.join(rel).display(), std::io::Error::last_os_error()));
    }
    Ok(())
}

/// Copies the entry `from` (a folder, a file or a link, not followed) to `rel` below the folder `root` through open folders, as
/// [`place_below`] does. A file is written to a name of its own and renamed into place, so a reader never sees half of it.
#[cfg(unix)]
pub fn copy_below(root: &Path, rel: &str, from: &Path) -> Result<(), String> {
    use std::os::unix::{ffi::OsStrExt, fs::PermissionsExt};
    let failed = |e: std::io::Error| format!("{}: {e}", root.join(rel).display());
    let meta = std::fs::symlink_metadata(from).map_err(|e| format!("{}: {e}", from.display()))?;
    if meta.is_dir() {
        walk(root, rel, true).map(|_| ())
    } else if meta.file_type().is_symlink() {
        let (held, last, _) = walk(root, rel, false)?;
        let target = std::fs::read_link(from).map_err(|e| format!("{}: {e}", from.display()))?;
        let target = std::ffi::CString::new(target.as_os_str().as_bytes()).map_err(|_| format!("{}: a link target holds a zero byte", from.display()))?;
        // SAFETY: C strings that live through the calls, and an open folder; a file or link of that name goes, a folder stays.
        let (gone, linked) = unsafe { (libc::unlinkat(held.0, last.as_ptr(), 0), libc::symlinkat(target.as_ptr(), held.0, last.as_ptr())) };
        let _ = gone;
        if linked < 0 {
            return Err(failed(std::io::Error::last_os_error()));
        }
        Ok(())
    } else {
        let mut input = std::fs::File::open(from).map_err(|e| format!("{}: {e}", from.display()))?;
        stream_below(root, rel, &mut input, meta.permissions().mode() & 0o777)
    }
}

/// Writes what `input` gives to the file `rel` below the folder `root` through open folders. A link in the place of the file is replaced.
#[cfg(unix)]
pub fn stream_below(root: &Path, rel: &str, input: &mut dyn std::io::Read, mode: u32) -> Result<(), String> {
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::os::unix::fs::PermissionsExt;
    let failed = |e: std::io::Error| format!("{}: {e}", root.join(rel).display());
    {
        let (held, last, _) = walk(root, rel, false)?;
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let temp = std::ffi::CString::new(format!(".azci-copy-{}-{nanos}", std::process::id())).expect("a name without a zero byte");
        // SAFETY: an open folder and a C string; O_EXCL and O_NOFOLLOW keep the name from being a link that was there.
        let raw = unsafe { libc::openat(held.0, temp.as_ptr(), libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC, 0o600) };
        if raw < 0 {
            return Err(failed(std::io::Error::last_os_error()));
        }
        // SAFETY: `raw` is a new descriptor that nothing else owns.
        let mut out = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(raw) });
        let written = std::io::copy(input, &mut out).and_then(|_| out.set_permissions(std::fs::Permissions::from_mode(mode)));
        drop(out);
        let result = match written {
            // SAFETY: the same folder and names as above.
            Ok(()) if unsafe { libc::renameat(held.0, temp.as_ptr(), held.0, last.as_ptr()) } >= 0 => Ok(()),
            Ok(()) => Err(failed(std::io::Error::last_os_error())),
            Err(e) => Err(failed(e)),
        };
        if result.is_err() {
            // SAFETY: the same folder and name; the temporary file goes.
            unsafe { libc::unlinkat(held.0, temp.as_ptr(), 0) };
        }
        result
    }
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

/// Copies the entry `from` to `rel` below the folder `root` (a platform without `openat`: the folders are checked by name).
#[cfg(not(unix))]
pub fn copy_below(root: &Path, rel: &str, from: &Path) -> Result<(), String> {
    crate::cache_step::real_folders_below(root, rel)?;
    let target = root.join(rel);
    if from.is_dir() {
        return std::fs::create_dir_all(&target).map_err(|e| format!("{}: {e}", target.display()));
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::copy(from, &target).map(|_| ()).map_err(|e| format!("{}: {e}", target.display()))
}

/// Writes what `input` gives to the file `rel` below the folder `root` (a platform without `openat`: the folders are checked by name).
#[cfg(not(unix))]
pub fn stream_below(root: &Path, rel: &str, input: &mut dyn std::io::Read, _mode: u32) -> Result<(), String> {
    crate::cache_step::real_folders_below(root, rel)?;
    let target = root.join(rel);
    let failed = |e: std::io::Error| format!("{}: {e}", target.display());
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(failed)?;
    }
    let mut out = std::fs::File::create(&target).map_err(failed)?;
    std::io::copy(input, &mut out).map(|_| ()).map_err(failed)
}

/// `path` below `folder` as one plain path: `.` and doubled slashes go. For the calls above, which take plain names only.
pub fn joined(folder: &str, path: &str) -> String {
    folder.split('/').chain(path.split('/')).filter(|part| !part.is_empty() && *part != ".").collect::<Vec<_>>().join("/")
}

/// The first link on the way from `root` to `rel` (the path itself or a folder before it), when there is one. A step can leave a link
/// that names any place of this machine: whatever the host reads below a work folder is read after this look, while no guest runs.
pub fn link_on_the_way(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut at = root.to_path_buf();
    for part in rel.split('/').filter(|p| !p.is_empty() && *p != ".") {
        at.push(part);
        if std::fs::symlink_metadata(&at).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Some(at);
        }
    }
    None
}

#[cfg(test)]
#[path = "step_place_test.rs"]
mod tests;

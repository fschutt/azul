//! Whether a path is there, and what a stat that fails says: nothing (ARCH30-3; X-ARCH30-2,
//! X-DELTA-INTEGRITY3-12).
//!
//! `Path::exists`, `is_file` and `is_dir` answer `false` for a stat that FAILS (EIO on a failing
//! disk, EACCES, ENOTDIR, ELOOP, a stale mount), and a decision that acts on that "no" - a file made
//! over what was there, the defaults used for the settings the operator wrote, a guard that lets a
//! write through, a stack started over one that runs - acts on the disk's silence. The functions
//! here have three answers: there, not there (the file system says NotFound), and the error, with
//! the path named. A caller that cannot decide on the error refuses and says so; it never reads it
//! as "absent". The lint run (`scripts/lints.py`, `iso/lints/clippy.toml`) disallows the `Path`
//! methods (a failed stat reads as false) and counts every call; a site that stands says why in an
//! `#[expect]`.

use std::io;
use std::path::Path;

/// The error of a stat or read that failed, with the path it was about.
fn looked(path: &Path, what: &str, e: &io::Error) -> anyhow::Error {
    anyhow::anyhow!("{}: {what} ({e})", path.display())
}

/// Whether `path` is there, links followed: `Ok(false)` only when the file system says NotFound (a
/// link whose target is gone is not there either: [`entry`] asks about the link itself). A stat that
/// fails - EIO, EACCES, ENOTDIR, ELOOP, a stale mount - is the error, never `Ok(false)`.
///
/// # Errors
/// The stat failed with anything but NotFound.
pub fn present(path: &Path) -> anyhow::Result<bool> {
    azinit::util::present::present(path).map_err(|e| looked(path, "cannot be looked at", &e))
}

/// Whether `path` is a directory: `Ok(false)` when it is not there or is no directory, the error
/// when it cannot be looked at.
///
/// # Errors
/// The stat failed with anything but NotFound.
pub fn dir(path: &Path) -> anyhow::Result<bool> {
    azinit::util::present::dir(path).map_err(|e| looked(path, "cannot be looked at", &e))
}

/// Whether `path` is a regular file (links followed): `Ok(false)` when it is not there or is
/// something else, the error when it cannot be looked at.
///
/// # Errors
/// The stat failed with anything but NotFound.
pub fn file(path: &Path) -> anyhow::Result<bool> {
    match std::fs::metadata(path) {
        Ok(m) => Ok(m.is_file()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(looked(path, "cannot be looked at", &e)),
    }
}

/// Whether an entry of any kind is at `path`, a link NOT followed: a link whose target is gone is
/// there, and a write through it would make the target somewhere else. Where a guard says "never
/// written over", it asks this.
///
/// # Errors
/// The stat failed with anything but NotFound.
pub fn entry(path: &Path) -> anyhow::Result<bool> {
    azinit::util::present::lstat(path)
        .map(|m| m.is_some())
        .map_err(|e| looked(path, "cannot be looked at", &e))
}

/// The bytes of the file at `path`: `Ok(None)` only when the file system says there is no such
/// entry (NotFound of the entry itself: a link whose target is gone is there, and says so as the
/// error). A file that cannot be read, a folder and a failed stat are the error, with the path
/// named and "nothing was changed": what the caller makes of "none" - the defaults, an empty
/// store, a new file - is made only of a path that is not there.
///
/// # Errors
/// The entry is there and cannot be read, or cannot be looked at.
pub fn read_if_there(path: &Path) -> anyhow::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            // NotFound of the path, or of what a link points at?
            match std::fs::symlink_metadata(path) {
                Ok(_) => Err(anyhow::anyhow!(
                    "{}: is a link to something that is not there ({e}); nothing was changed",
                    path.display()
                )),
                Err(e2) if e2.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(e2) => Err(looked(
                    path,
                    "cannot be looked at; nothing was changed",
                    &e2,
                )),
            }
        }
        Err(e) => Err(anyhow::anyhow!(
            "{}: cannot be read ({e}); nothing was changed",
            path.display()
        )),
    }
}

/// [`read_if_there`] as text: a file that is not UTF-8 is the error too (it is there, and cannot be
/// read as what the caller expects).
///
/// # Errors
/// As [`read_if_there`], and a file that is not UTF-8.
pub fn read_to_string_if_there(path: &Path) -> anyhow::Result<Option<String>> {
    match read_if_there(path)? {
        None => Ok(None),
        Some(bytes) => String::from_utf8(bytes).map(Some).map_err(|_| {
            anyhow::anyhow!("{}: is not UTF-8 text; nothing was changed", path.display())
        }),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    /// A path whose stat fails, built so that it holds for root too: a link that points at itself
    /// (ELOOP). Returns the link.
    pub(crate) fn loop_link(dir: &Path, name: &str) -> std::path::PathBuf {
        let p = dir.join(name);
        symlink(name, &p).unwrap();
        let e = std::fs::metadata(&p).expect_err("setup: the stat of a link to itself fails");
        assert_ne!(
            e.kind(),
            io::ErrorKind::NotFound,
            "setup: and not with NotFound"
        );
        p
    }

    /// ARCH30-3: the three answers. NotFound is "not there"; ELOOP, ENOTDIR and a link whose target
    /// is gone are told apart from it, and the path is in the error.
    #[test]
    fn x_arch30_3_a_stat_that_fails_is_an_error_and_only_not_found_is_not_there() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("a-file");
        std::fs::write(&file, b"x").unwrap();
        let folder = d.path().join("a-folder");
        std::fs::create_dir(&folder).unwrap();
        let missing = d.path().join("none");
        let below = file.join("below");
        let looped = loop_link(d.path(), "loop");
        let dangling = d.path().join("dangling");
        symlink(d.path().join("gone"), &dangling).unwrap();

        // present: a file and a folder are there, a missing path is not, the rest is an error
        assert!(present(&file).unwrap() && present(&folder).unwrap());
        assert!(!present(&missing).unwrap());
        assert!(
            !present(&dangling).unwrap(),
            "followed: its target is not there"
        );
        for bad in [&below, &looped] {
            let e = present(bad).expect_err("a stat that fails is no 'not there'");
            assert!(
                format!("{e:#}").contains(&bad.display().to_string()),
                "{e:#}"
            );
        }
        // dir and file: the kind, the same three answers
        assert!(dir(&folder).unwrap() && !dir(&file).unwrap() && !dir(&missing).unwrap());
        assert!(file_is(&file) && !file_is(&folder) && !file_is(&missing));
        assert!(dir(&below).is_err() && dir(&looped).is_err());
        assert!(super::file(&below).is_err() && super::file(&looped).is_err());
        // entry: a link is an entry, followed or not, and so is a dangling one
        assert!(entry(&file).unwrap() && entry(&looped).unwrap() && entry(&dangling).unwrap());
        assert!(!entry(&missing).unwrap());
        assert!(entry(&below).is_err(), "ENOTDIR is no 'not there'");
    }

    fn file_is(p: &Path) -> bool {
        super::file(p).unwrap()
    }

    /// ARCH30-3: what a caller makes of "none" (the defaults, an empty store, a new file) is made only
    /// of a path that is not there. A file reads; a missing path is none; a link to nothing, a link
    /// that loops, a folder and a path below a file are the error, with "nothing was changed".
    #[test]
    fn x_arch30_3_read_if_there_is_none_only_for_a_path_that_is_not_there() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("a-file");
        std::fs::write(&file, b"kept").unwrap();
        assert_eq!(read_if_there(&file).unwrap().as_deref(), Some(&b"kept"[..]));
        assert_eq!(
            read_to_string_if_there(&file).unwrap().as_deref(),
            Some("kept")
        );
        assert_eq!(read_if_there(&d.path().join("none")).unwrap(), None);
        let dangling = d.path().join("dangling");
        symlink(d.path().join("gone"), &dangling).unwrap();
        let looped = loop_link(d.path(), "loop");
        let folder = d.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        let below = file.join("below");
        for bad in [&dangling, &looped, &folder, &below] {
            let e = read_if_there(bad).expect_err("a path that cannot be read is no 'none'");
            let said = format!("{e:#}");
            assert!(said.contains(&bad.display().to_string()), "{said}");
            assert!(said.contains("nothing was changed"), "{said}");
        }
        std::fs::write(d.path().join("binary"), b"\xff\xfe").unwrap();
        assert!(read_to_string_if_there(&d.path().join("binary")).is_err());
    }
}

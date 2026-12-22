//! Whether a path is there, and what a stat that fails says: nothing.
//!
//! `Path::exists` answers false for a stat that FAILS (EIO on a failing disk, EACCES, ENOTDIR), and a
//! decision that acts on "absent" - a log or an index created over what was there, a copy deleted
//! because its source "holds none", a repair skipped, a recovery not made - then acts on a disk's
//! silence (X-DELTA-INTEGRITY3-12, X-DELTA-NODE2-6: the same class). [`present`] is `Ok(false)` only
//! when the file system says the path is not there (NotFound); any other failure is the caller's to
//! refuse, to wait on or to say, never to read as "absent".

use std::io;
use std::path::Path;

/// Whether `path` is there: `Ok(false)` only for a file system that says NotFound. A path that cannot
/// be looked at - the stat fails with EIO, EACCES, ENOTDIR - is the error, never `Ok(false)`.
pub fn present(path: &Path) -> io::Result<bool> {
    #[cfg(test)]
    if let Some(e) = fault::before(path) {
        return Err(e);
    }
    path.try_exists()
}

/// Whether `path` is a directory: `Ok(false)` when it is not there or is no directory, the error when it
/// cannot be looked at (a failed stat is not "no directory here").
pub fn dir(path: &Path) -> io::Result<bool> {
    #[cfg(test)]
    if let Some(e) = fault::before(path) {
        return Err(e);
    }
    match std::fs::metadata(path) {
        Ok(m) => Ok(m.is_dir()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Whether `path` is a regular file (a final symlink is followed, as `Path::is_file` does): `Ok(false)` when it
/// is not there or is no file, the error when it cannot be looked at (a failed stat is not "no file here").
pub fn file(path: &Path) -> io::Result<bool> {
    #[cfg(test)]
    if let Some(e) = fault::before(path) {
        return Err(e);
    }
    match std::fs::metadata(path) {
        Ok(m) => Ok(m.is_file()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// The metadata of `path` itself (a final symlink is not followed): none when the file system says it is
/// not there (NotFound), the error when it cannot be looked at.
pub fn lstat(path: &Path) -> io::Result<Option<std::fs::Metadata>> {
    #[cfg(test)]
    if let Some(e) = fault::before(path) {
        return Err(e);
    }
    match std::fs::symlink_metadata(path) {
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Test-only: a stat that fails (EIO) for a path planted here ([`present`] and [`lstat`]). Every test
/// works in a directory of its own, so plans keyed by path never meet another test's.
#[cfg(test)]
pub(crate) mod fault {
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};

    static PLANS: Mutex<Vec<(PathBuf, Arc<AtomicU32>, i32)>> = Mutex::new(Vec::new());

    /// A planted fault: dropped, it is gone. [`Planted::fired`] says how many stats it failed.
    pub struct Planted {
        path: PathBuf,
        fired: Arc<AtomicU32>,
    }

    impl Planted {
        /// The stats the fault failed so far.
        pub fn fired(&self) -> u32 {
            self.fired.load(Ordering::SeqCst)
        }
    }

    impl Drop for Planted {
        fn drop(&mut self) {
            PLANS
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .retain(|(p, f, _)| !(p == &self.path && Arc::ptr_eq(f, &self.fired)));
        }
    }

    /// Fails every stat made through [`super::present`] of exactly `path` with EIO, until the guard drops.
    pub fn plant(path: &Path) -> Planted {
        plant_errno(path, 5)
    }

    /// [`plant`] with the errno the stat fails with: a shortage of the server's own (EMFILE 24, ENFILE 23,
    /// ENOMEM 12) is another answer from a disk that does not answer (EIO 5).
    pub fn plant_errno(path: &Path, errno: i32) -> Planted {
        let fired = Arc::new(AtomicU32::new(0));
        PLANS.lock().unwrap_or_else(|p| p.into_inner()).push((
            path.to_path_buf(),
            fired.clone(),
            errno,
        ));
        Planted {
            path: path.to_path_buf(),
            fired,
        }
    }

    pub(super) fn before(path: &Path) -> Option<io::Error> {
        let plans = PLANS.lock().unwrap_or_else(|p| p.into_inner());
        let (_, fired, errno) = plans.iter().find(|(p, _, _)| p == path)?;
        fired.fetch_add(1, Ordering::SeqCst);
        Some(io::Error::from_raw_os_error(*errno))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// X-DELTA-INTEGRITY3-12: no decision about a file on a disk is made with `.exists()`. The sweep of
    /// azinit found it in the decisions that put a metadata group on a disk, open or create an index, replace
    /// a meta.db, remove the home's state files, mark a disk and give a disk back to the v1 store after a
    /// burn-in: each now goes through [`present`], where a failed stat is the error. What is left is counted
    /// here, by file, with what each does when the stat fails (all of them: nothing is deleted, created over
    /// or skipped for good; a probe of the kernel's sysfs answers "not a disk" for a disk that is not there
    /// either). A new `.exists()` in the node's code is a new decision and is registered here or goes
    /// through [`present`].
    #[test]
    fn x_delta_integrity3_12_no_exists_decides_about_a_file_on_a_disk_but_the_registered_ones() {
        use azlin_proto::pins::gate::{self, Allow, Gate, Needle, Root};
        let needles = vec![Needle::text(
            ".exists()",
            &["    if marker.exists() {"],
            &[
                "    if present(&marker)? {",
                "    let x = exists_somewhere();",
            ],
        )];
        gate::self_test(&needles);
        const ROOTS: &[Root] = &[Root {
            dir: "iso/crates/azinit/src",
            min_files: 100,
        }];
        Gate {
            name: "X-DELTA-INTEGRITY3-12: .exists() in the node's code",
            roots: ROOTS,
            needles,
            allows: &[
                Allow::exactly(
                    "iso/crates/azinit/src/init/ring.rs",
                    ".exists()",
                    1,
                    "the status file left by the earlier ring: a failed stat leaves it for the next boot",
                ),
                Allow::exactly(
                    "iso/crates/azinit/src/s3d/admin.rs",
                    ".exists()",
                    2,
                    "init's answer files: a failed stat is 'not answered yet' and the wait goes on to its deadline",
                ),
                Allow::exactly(
                    "iso/crates/azinit/src/s3d/control.rs",
                    ".exists()",
                    1,
                    "the control cache, which is fetched again: a cache that cannot be looked at is the same as one that does not read, a warning at the start",
                ),
                Allow::exactly(
                    "iso/crates/azinit/src/s3d/inventory.rs",
                    ".exists()",
                    2,
                    "sysfs probes of the hardware report (the bus type, ECC memory): a failed stat is 'not there'",
                ),
            ],
        }
        .run();
    }

    /// A file is there, a path that is not there is `Ok(false)` - and one the file system cannot look
    /// at is the error, not `false`: below a regular file (ENOTDIR) and a planted EIO.
    #[test]
    fn x_delta_integrity3_12_a_stat_that_fails_is_an_error_and_only_not_found_is_absent() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a-file");
        std::fs::write(&file, b"x").unwrap();
        assert!(matches!(present(&file), Ok(true)));
        assert!(matches!(present(&dir.path().join("none")), Ok(false)));
        let below = file.join("below");
        assert!(!below.exists(), "setup: exists() calls an ENOTDIR absent");
        assert!(
            present(&below).is_err(),
            "a stat that fails was read as absent"
        );
        let planted = fault::plant(&file);
        let e = present(&file).expect_err("a planted EIO is an error");
        assert_eq!(e.raw_os_error(), Some(5));
        assert_eq!(planted.fired(), 1);
        drop(planted);
        assert!(
            matches!(present(&file), Ok(true)),
            "the plan went with its guard"
        );
    }

    /// X-ARCH30-3A-17: `Path::is_file` answers false for a stat that FAILS, as `exists` does; [`file`] is its typed
    /// twin (init's rollback asks it of the other slot's kernel, which a failed look read as "holds no kernel"). A file
    /// is `Ok(true)`, a folder or a path that is not there is `Ok(false)`, and a path the file system cannot look at -
    /// below a regular file (ENOTDIR), a planted EIO - is the error, never `Ok(false)`.
    #[test]
    fn x_arch30_3a_17_a_file_look_that_fails_is_an_error_and_only_not_there_or_no_file_is_false() {
        let dir = tempfile::tempdir().unwrap();
        let regular = dir.path().join("a-file");
        std::fs::write(&regular, b"x").unwrap();
        assert!(matches!(file(&regular), Ok(true)));
        assert!(matches!(file(dir.path()), Ok(false)), "a folder is no file");
        assert!(matches!(file(&dir.path().join("none")), Ok(false)));
        let below = regular.join("kernel");
        assert!(
            !below.is_file(),
            "setup: is_file() calls an ENOTDIR a 'no file'"
        );
        assert!(
            file(&below).is_err(),
            "a stat that fails was read as 'no file'"
        );
        let planted = fault::plant(&regular);
        let e = file(&regular).expect_err("a planted EIO is an error");
        assert_eq!(e.raw_os_error(), Some(5));
        assert_eq!(planted.fired(), 1);
        drop(planted);
        assert!(
            matches!(file(&regular), Ok(true)),
            "the plan went with its guard"
        );
    }
}

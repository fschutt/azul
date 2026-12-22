//! Node state on disk that survives a crash and a power cut (ARCH27 RF3, classes K3 and K4).
//!
//! - [`DurableFile`]: every file of node state is replaced whole through it. The new bytes go to
//!   `<name>.new` (a new file: whatever was planted there is unlinked, never written through), are
//!   synced, renamed over the file, and the directory is synced. After a crash the file is the old
//!   one or the new one, whole; a replace that returned stays replaced after a power cut (a rename
//!   whose directory was not synced can come back as the old name, or as an empty file on XFS).
//! - [`replace_all`]: several files (node.toml on this node's ESPs and in /run) replaced all or nothing:
//!   every new file is written and synced before the first rename (K3-7).
//! - [`Durable`]: a fact that must survive a restart, kept in memory and in its file, written on
//!   every change.
//! - [`Volatile`]: a fact that is lost at a restart on purpose; the type says it was decided.
//!
//! Nothing else in azinit writes, renames or creates a state file: the source scan
//! `no_state_file_is_written_outside_durable_file` below keeps it so.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::de::DeserializeOwned;
use serde::Serialize;

use azlin_proto::units::ByteSize;

use super::safe_fs;

/// The piece [`DurableFile::replace_with_copy_of_marking`] copies between two marks.
const COPY_PIECE: ByteSize = ByteSize::mib(64);

/// A file of node state, only ever replaced whole ([`DurableFile::replace`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DurableFile {
    path: PathBuf,
    mode: u32,
}

impl DurableFile {
    /// A file others may read (mode 0644).
    pub fn new(path: impl Into<PathBuf>) -> DurableFile {
        DurableFile::with_mode(path, 0o644)
    }

    /// A file only its owner reads (mode 0600 from the start: a key, a token, node.toml with the
    /// seed is never readable by others, not even between the write and a chmod).
    pub fn secret(path: impl Into<PathBuf>) -> DurableFile {
        DurableFile::with_mode(path, 0o600)
    }

    /// A file with the permission bits `mode` (Unix; ignored elsewhere).
    pub fn with_mode(path: impl Into<PathBuf>, mode: u32) -> DurableFile {
        DurableFile {
            path: path.into(),
            mode,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Replaces the file with `body`: `<name>.new` written and synced, renamed over the file, the
    /// directory synced. A reader sees the old file or the new one, never half of one, and after
    /// a power cut the file is the new one once this returned.
    pub fn replace(&self, body: &[u8]) -> io::Result<()> {
        let tmp = self.stage(body)?;
        put_in_place(&tmp, &self.path)
    }

    /// [`DurableFile::replace`] after making the missing directories above the file.
    pub fn replace_creating_dirs(&self, body: &[u8]) -> io::Result<()> {
        if let Some(parent) = self.path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        self.replace(body)
    }

    /// Removes the file and syncs its directory, so it does not come back after a power cut. A
    /// file that is not there is fine.
    pub fn remove(&self) -> io::Result<()> {
        match remove(&self.path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        }
        sync_dir(parent_of(&self.path))
    }

    /// Replaces the file with a copy of the file at `from` (a snapshot kept, a log segment moved,
    /// an index put back from its copy), as [`DurableFile::replace`] does with bytes: a new file
    /// beside it, synced, renamed, the directory synced.
    pub fn replace_with_copy_of(&self, from: &Path) -> io::Result<()> {
        self.replace_with_copy_of_marking(from, &mut || {})
    }

    /// [`DurableFile::replace_with_copy_of`] that calls `mark` after each piece it copies
    /// ([`COPY_PIECE`]): the copy of a database of tens of GB takes minutes, and what waits for it
    /// (the start's budget, `s3d::status::start_progress`) judges it by progress and not by age
    /// (X-DELTA-NODE-INIT-2). The pieces are copied by `io::copy`, which keeps the kernel's own
    /// file-to-file copy.
    pub fn replace_with_copy_of_marking(
        &self,
        from: &Path,
        mark: &mut dyn FnMut(),
    ) -> io::Result<()> {
        let tmp = staging_path(&self.path)?;
        let staged = (|| {
            let src = std::fs::File::open(from)?;
            let mut f = create(&tmp, self.mode)?;
            loop {
                let copied = io::copy(&mut io::Read::take(&src, COPY_PIECE.get()), &mut f)?;
                if copied == 0 {
                    break;
                }
                mark();
            }
            sync_file(&f, &tmp)
        })();
        if let Err(e) = staged {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        put_in_place(&tmp, &self.path)
    }

    /// Writes `body` to a staging file of its own beside the file and syncs it; its path. A
    /// failed write leaves no staging file behind.
    fn stage(&self, body: &[u8]) -> io::Result<PathBuf> {
        #[cfg(test)]
        if fail_stage_here(&self.path) {
            return Err(io::Error::other(format!(
                "injected: {} could not be written",
                self.path.display()
            )));
        }
        let tmp = staging_path(&self.path)?;
        let staged = (|| {
            let mut f = create(&tmp, self.mode)?;
            f.write_all(body)?;
            sync_file(&f, &tmp)
        })();
        if let Err(e) = staged {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        Ok(tmp)
    }
}

/// The staging files' sequence in this process.
static STAGING_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// This process's run: 16 hex digits drawn once. A staging file names it, so one a crashed run
/// left is told from this run's (a pid does not: init is always pid 1).
fn run_id() -> &'static str {
    static RUN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    RUN.get_or_init(|| azlin_proto::hex(&azlin_proto::random_vec(8)))
}

/// A staging file of its own for one replace of `path`: `<name>.<run>.<n>.new`. Two replaces of
/// one file at once (two tasks, two processes) never share it: with one fixed name the second
/// unlinked the first's file while it was written, and the first renamed the second's half-written
/// one into place and answered Ok.
fn staging_path(path: &Path) -> io::Result<PathBuf> {
    let name = path.file_name().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{}: no file name", path.display()),
        )
    })?;
    let n = STAGING_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut tmp = name.to_os_string();
    tmp.push(format!(".{}.{n}.new", run_id()));
    Ok(path.with_file_name(tmp))
}

/// The run a staging file name (`<name>.<run>.<n>.new`) names, and its file's name; none for any
/// other name.
fn staging_parts(name: &str) -> Option<(&str, &str)> {
    let rest = name.strip_suffix(".new")?;
    let mut parts = rest.rsplitn(3, '.');
    let n = parts.next()?;
    let run = parts.next()?;
    let base = parts.next()?;
    let ok = !base.is_empty()
        && !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit())
        && run.len() == 16
        && run.bytes().all(|b| b.is_ascii_hexdigit());
    ok.then_some((base, run))
}

/// The staging files an earlier run left in `dir` (of the file `only` when given), not removed.
pub fn crash_leftovers(dir: &Path, only: Option<&str>) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some((base, run)) = staging_parts(&name) else {
            continue;
        };
        if run == run_id() || only.is_some_and(|o| o != base) {
            continue;
        }
        if e.file_type().is_ok_and(|t| t.is_file()) {
            out.push(e.path());
        }
    }
    out.sort();
    out
}

/// Removes the staging files an earlier run left in `dir` (a crash between a write and its
/// rename: the file is never renamed, and with a name of its own per replace nothing overwrites
/// it), of the file `only` when given; this run's own stay. The directory is synced when any went;
/// their paths (DURABLE27 round 2: they piled up beside the ESP's node.toml, in the shard and
/// snapshot directories).
pub fn remove_crash_leftovers(dir: &Path, only: Option<&str>) -> Vec<PathBuf> {
    let gone: Vec<PathBuf> = crash_leftovers(dir, only)
        .into_iter()
        .filter(|p| remove(p).is_ok())
        .collect();
    if !gone.is_empty() {
        if let Err(e) = sync_dir(dir) {
            log::warn!(target: "azlin::durable", "{}: {e}", dir.display());
        }
    }
    gone
}

/// Takes the file at `path` away (a request taken from its directory before it is acted on, in
/// `/run`, where nothing outlives a power cut: no directory sync); whether it was there to take.
pub fn claim(path: &Path) -> io::Result<bool> {
    match remove(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Whether `name` is a [`DurableFile`]'s file on its way in (`<name>.<run>.<n>.new`, renamed over
/// `<name>` once synced). A reader of a request directory leaves it alone: it is not a request
/// yet, and taking it away would fail the writer's rename.
pub fn is_staging(name: &str) -> bool {
    name.ends_with(".new")
}

/// Whether `name` is a staging file of a replace of `of` (one a crash left behind).
pub fn is_staging_of(name: &str, of: &str) -> bool {
    is_staging(name)
        && name
            .strip_prefix(of)
            .is_some_and(|rest| rest.starts_with('.'))
}

/// The directory a file is in (`.` for a bare name).
fn parent_of(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

// Each step below acts and records itself in one function, so the order the tests read from
// `record` is the order of what ran (a step removed is a step missing from the record).

/// Creates the staging file `tmp` ([`safe_fs::create_new_file_mode`]).
fn create(tmp: &Path, mode: u32) -> io::Result<std::fs::File> {
    let f = safe_fs::create_new_file_mode(tmp, mode)?;
    trace(|| format!("create {}", tmp.display()));
    Ok(f)
}

/// Syncs the file `f` (at `path`) to the disk.
fn sync_file(f: &std::fs::File, path: &Path) -> io::Result<()> {
    f.sync_all()?;
    trace(|| format!("sync {}", path.display()));
    Ok(())
}

/// Renames `from` to `to`.
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::rename(from, to)?;
    trace(|| format!("rename {} -> {}", from.display(), to.display()));
    Ok(())
}

/// Unlinks `path`.
fn remove(path: &Path) -> io::Result<()> {
    std::fs::remove_file(path)?;
    trace(|| format!("remove {}", path.display()));
    Ok(())
}

/// Syncs a directory's entries (a create, a rename or an unlink in it) to the disk.
pub fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(test)]
    if fail_dir_sync_here(dir) {
        return Err(io::Error::other(format!(
            "injected: the sync of {} failed",
            dir.display()
        )));
    }
    #[cfg(unix)]
    std::fs::File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    trace(|| format!("sync dir {}", dir.display()));
    Ok(())
}

/// Renames the staged file `tmp` over `to` ([`rename_synced`]); a staged file that could not be
/// renamed is removed, so a failed replace leaves nothing behind.
fn put_in_place(tmp: &Path, to: &Path) -> io::Result<()> {
    rename_synced(tmp, to).inspect_err(|_| {
        // gone already when the rename worked and only a directory sync failed
        let _ = std::fs::remove_file(tmp);
    })
}

/// Renames `from` to `to` (a file the caller wrote and synced already), then syncs the
/// directories of both: a power cut after it can neither bring the old name back nor lose the new
/// file while the node went on as if it were there (R36).
pub fn rename_synced(from: &Path, to: &Path) -> io::Result<()> {
    rename_synced_reporting(from, to).map_err(|failed| failed.error)
}

/// [`rename_synced`] failed: the error, and whether the rename itself had happened. A directory
/// sync that fails after a rename that worked leaves `to` holding the new file, which a caller
/// that undoes its work must know (REVIEW28 B7-12: it counted such a file as not replaced).
#[derive(Debug)]
pub struct RenameFailed {
    /// The rename took effect: `to` is the new file, and only a directory sync failed.
    pub renamed: bool,
    pub error: io::Error,
}

/// [`rename_synced`], the failure saying whether the rename happened.
pub fn rename_synced_reporting(from: &Path, to: &Path) -> Result<(), RenameFailed> {
    #[cfg(test)]
    if fail_rename_here(to) {
        return Err(RenameFailed {
            renamed: false,
            error: io::Error::other(format!("injected: the rename to {} failed", to.display())),
        });
    }
    rename(from, to).map_err(|error| RenameFailed {
        renamed: false,
        error,
    })?;
    let (a, b) = (parent_of(from), parent_of(to));
    let synced = sync_dir(b).and_then(|()| if a != b { sync_dir(a) } else { Ok(()) });
    synced.map_err(|error| RenameFailed {
        renamed: true,
        error,
    })
}

/// Tests: the paths whose next rename (`RENAMES`) or next write of its new file (`STAGES`) fails,
/// each once (a full disk, an ESP that does not take the write). Keyed by path, so tests running
/// beside each other never take one another's fault.
#[cfg(test)]
static RENAMES: Mutex<std::collections::BTreeSet<PathBuf>> =
    Mutex::new(std::collections::BTreeSet::new());
#[cfg(test)]
static STAGES: Mutex<std::collections::BTreeSet<PathBuf>> =
    Mutex::new(std::collections::BTreeSet::new());

/// Tests: the next rename to `to` fails.
#[cfg(test)]
pub(crate) fn fail_next_rename(to: &Path) {
    RENAMES
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(to.to_path_buf());
}

/// Tests: the next replace of `path` fails while its new file is written.
#[cfg(test)]
pub(crate) fn fail_next_stage(path: &Path) {
    STAGES
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(path.to_path_buf());
}

/// Tests: whether the rename fault set for `to` is still waiting (it did not fire).
#[cfg(test)]
pub(crate) fn rename_fault_waits(to: &Path) -> bool {
    RENAMES
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contains(to)
}

/// Tests: whether the write fault set for `path` is still waiting (it did not fire).
#[cfg(test)]
pub(crate) fn stage_fault_waits(path: &Path) -> bool {
    STAGES
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contains(path)
}

/// Tests: the directories whose next sync fails, each once (an ESP whose FAT does not flush).
#[cfg(test)]
static DIR_SYNCS: Mutex<std::collections::BTreeSet<PathBuf>> =
    Mutex::new(std::collections::BTreeSet::new());

/// Tests: the next sync of `dir` fails.
#[cfg(test)]
pub(crate) fn fail_next_dir_sync(dir: &Path) {
    DIR_SYNCS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(dir.to_path_buf());
}

/// Tests: whether the directory-sync fault set for `dir` is still waiting (it did not fire).
#[cfg(test)]
pub(crate) fn dir_sync_fault_waits(dir: &Path) -> bool {
    DIR_SYNCS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contains(dir)
}

#[cfg(test)]
fn fail_dir_sync_here(dir: &Path) -> bool {
    DIR_SYNCS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(dir)
}

#[cfg(test)]
fn fail_stage_here(path: &Path) -> bool {
    STAGES
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(path)
}

#[cfg(test)]
fn fail_rename_here(to: &Path) -> bool {
    RENAMES.lock().unwrap_or_else(|p| p.into_inner()).remove(to)
}

/// [`replace_all`] failed after `renamed` of its files were replaced already.
#[derive(Debug)]
pub struct PartlyReplaced {
    /// How many of the files, in order, hold their new bytes.
    pub renamed: usize,
    pub error: io::Error,
}

impl std::fmt::Display for PartlyReplaced {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.renamed == 0 {
            write!(f, "{}", self.error)
        } else {
            write!(
                f,
                "{} (after {} file(s) were replaced)",
                self.error, self.renamed
            )
        }
    }
}

/// Replaces every one of `files` or none: each new file is written to its staging file and synced
/// before the first rename, so a full disk, an ESP that does not take the write or a target that
/// does not open leaves every file as it was (the staged ones are removed). Only a rename itself
/// failing can leave some files replaced: `renamed` says how many, so the caller can put the old
/// bytes back.
pub fn replace_all(files: &[(&DurableFile, &[u8])]) -> Result<(), PartlyReplaced> {
    let mut staged: Vec<PathBuf> = Vec::with_capacity(files.len());
    for (file, body) in files {
        match file.stage(body) {
            Ok(tmp) => staged.push(tmp),
            Err(error) => {
                for tmp in &staged {
                    let _ = std::fs::remove_file(tmp);
                }
                return Err(PartlyReplaced { renamed: 0, error });
            }
        }
    }
    for (i, (tmp, (file, _))) in staged.iter().zip(files).enumerate() {
        if let Err(failed) = rename_synced_reporting(tmp, &file.path) {
            for t in staged.iter().skip(i) {
                let _ = std::fs::remove_file(t);
            }
            // a rename that took effect and whose directory sync failed holds the new bytes too
            return Err(PartlyReplaced {
                renamed: i + usize::from(failed.renamed),
                error: failed.error,
            });
        }
    }
    Ok(())
}

/// A fact that must survive a restart (ARCH27 RF3): kept in memory and, as JSON, in its
/// [`DurableFile`], which every change rewrites before [`Durable::update`] returns. Without a file
/// (tests, tools) it lives in memory only.
#[derive(Debug)]
pub struct Durable<T> {
    file: Option<DurableFile>,
    value: Mutex<T>,
}

impl<T> Durable<T>
where
    T: Serialize + DeserializeOwned + Default + PartialEq + Clone,
{
    /// What `file` holds (at most `cap` bytes, a regular file, no link followed). A file that is
    /// not there is the default; one that does not read or does not decode is the default too,
    /// and the second value says why, for the caller to tell the operator.
    pub fn load(file: Option<DurableFile>, cap: u64) -> (Durable<T>, Option<String>) {
        let (value, problem) = match &file {
            None => (T::default(), None),
            Some(f) => match safe_fs::read_regular(f.path(), cap) {
                Ok(bytes) => match serde_json::from_slice::<T>(&bytes) {
                    Ok(v) => (v, None),
                    Err(e) => (
                        T::default(),
                        Some(format!("{}: does not decode: {e}", f.path().display())),
                    ),
                },
                Err(e) if e.kind() == io::ErrorKind::NotFound => (T::default(), None),
                Err(e) => (T::default(), Some(format!("{}: {e}", f.path().display()))),
            },
        };
        (
            Durable {
                file,
                value: Mutex::new(value),
            },
            problem,
        )
    }

    /// A value kept in memory only (tests, a node without a state home).
    pub fn memory(value: T) -> Durable<T> {
        Durable {
            file: None,
            value: Mutex::new(value),
        }
    }

    /// The file, if any.
    pub fn file(&self) -> Option<&DurableFile> {
        self.file.as_ref()
    }

    /// The value now.
    pub fn get(&self) -> T {
        self.value.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Reads the value under its lock.
    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        f(&self.value.lock().unwrap_or_else(|p| p.into_inner()))
    }

    /// Changes the value under its lock. A change is written to the file before this returns; when
    /// the write fails the change stays in memory and the error says so (the caller tells the
    /// operator: a restart before the next good write forgets it).
    pub fn update<R>(&self, f: impl FnOnce(&mut T) -> R) -> (R, io::Result<()>) {
        let mut v = self.value.lock().unwrap_or_else(|p| p.into_inner());
        let before = v.clone();
        let r = f(&mut v);
        if *v == before {
            return (r, Ok(()));
        }
        let saved = match &self.file {
            None => Ok(()),
            Some(file) => serde_json::to_vec(&*v)
                .map_err(io::Error::other)
                .and_then(|b| file.replace(&b)),
        };
        (r, saved)
    }
}

/// A fact lost at a restart on purpose (a rate window, a cache, a wake-up): the type records that
/// the choice was made, unlike a plain field that nobody decided about.
#[derive(Debug, Default)]
pub struct Volatile<T>(pub T);

impl<T> std::ops::Deref for Volatile<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T> std::ops::DerefMut for Volatile<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

#[cfg(test)]
thread_local! {
    /// The file operations this thread made, while a test records them ([`record`]).
    static TRACE: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn trace(op: impl FnOnce() -> String) {
    TRACE.with(|t| {
        if let Some(v) = t.borrow_mut().as_mut() {
            v.push(op());
        }
    });
}

#[cfg(not(test))]
fn trace(_op: impl FnOnce() -> String) {}

/// Runs `f` and returns the file operations it made on this thread.
#[cfg(test)]
pub(crate) fn record(f: impl FnOnce()) -> Vec<String> {
    TRACE.with(|t| *t.borrow_mut() = Some(Vec::new()));
    f();
    TRACE.with(|t| t.borrow_mut().take().unwrap_or_default())
}

#[cfg(all(test, unix))]
#[path = "durable_tests.rs"]
pub(crate) mod tests;

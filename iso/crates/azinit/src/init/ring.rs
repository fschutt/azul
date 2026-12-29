//! The durable log ring. It holds the kernel's lines, init's own, and what s3d and logship print,
//! from the moment `/dev/kmsg` is readable. It is kept on a data disk across reboots, so
//! `azinit logship` can ship the logs of a boot that crashed, too.
//!
//! - [`push`] never blocks. It puts a record into a RAM queue under a short lock and returns. When
//!   the queue is over [`QUEUE_BYTES`], its oldest record is dropped and counted.
//! - One writer thread moves the queue into NDJSON segment files. At first they live on tmpfs,
//!   under `/run/azlin/log/<boot>/` (at most [`TMP_BYTES`]). After [`attach`] they live on a data
//!   disk, under `<mount>/.azlin-log/<boot>/` (at most [`DISK_BYTES`] for all boots together), and
//!   the tmpfs segments move there first. With neither, the writer keeps the newest lines in RAM
//!   (at most [`RAM_BYTES`]) and writes them to the first ring that opens.
//! - A segment is at most [`SEGMENT_BYTES`] and named after the sequence number of its first line.
//!   When a ring is over its cap, the oldest segment is deleted. Lines in it that logship has not
//!   shipped yet are counted as dropped.
//! - The writer syncs every 2 s, and at once after a warning or an error. A disk that hangs stalls
//!   only the writer. A disk that fails sends the ring back to tmpfs.
//! - Before a data disk is unmounted, [`detach`] moves the ring off it. The ring is put back on a
//!   disk by `disk_reconcile`'s `LogRing` (REVIEW28 B7-14): after a detach or a failed write it was
//!   final for the boot. Not on a disk that is being evacuated ([`left_at`]), and on one the writer
//!   failed on only after a while that doubles with each failure.
//! - Next to the segments the writer keeps `boot.json`, the boot status from `status.rs`.

use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::beneath::{Beneath, Kind};
use crate::util::safe_fs;

/// The tmpfs ring, before a data disk is there (and when none is).
pub const TMP_ROOT: &str = crate::contract::files::LOG_RING;
/// The ring's directory on a data disk (under its mount point).
pub const DISK_DIR: &str = ".azlin-log";
/// What logship says it shipped (`<boot> <seq>`), in its own directory.
pub const SHIPPED_FILE: &str = crate::contract::files::SHIPPED;
pub const QUEUE_BYTES: azlin_proto::units::ByteSize = azlin_proto::units::ByteSize::new(1 << 20);
pub const TMP_BYTES: azlin_proto::units::ByteSize = azlin_proto::units::ByteSize::new(4 << 20);
pub const DISK_BYTES: azlin_proto::units::ByteSize = azlin_proto::units::ByteSize::new(64 << 20);
pub const SEGMENT_BYTES: azlin_proto::units::ByteSize = azlin_proto::units::ByteSize::new(1 << 20);
/// A longer line is cut (and says so).
pub const LINE_BYTES: azlin_proto::units::ByteSize = azlin_proto::units::ByteSize::new(4096);
/// The most bytes of lines (by [`cost`]) the writer keeps in RAM while no ring directory takes
/// them; past it the oldest go and count as lost.
pub const RAM_BYTES: azlin_proto::units::ByteSize = QUEUE_BYTES;
/// The status file in a boot's directory.
pub const STATUS_FILE: &str = "boot.json";

pub use crate::util::logrec::{Level, Record, Source};

/// A ring directory: `<root>/<order>-<boot>/<first seq>.ndjson` and `boot.json`. `<order>` counts
/// the boots this root has seen, so the oldest boot sorts first whatever the clock said then.
///
/// On a data disk the root lies in a folder where s3d makes files too, and on a disk of an earlier
/// release that folder was s3d's. So everything root does goes through a handle on the ring's root
/// ([`Beneath`]): no symlink s3d plants is followed (REVIEW28 B7-10).
pub struct Store {
    /// The ring's root, like `/run/azlin/log`. The cap counts every boot under it, and
    /// `enforce_cap` deletes old boots there.
    root: PathBuf,
    /// This boot's directory under `root`. New segments go here.
    dir: PathBuf,
    /// The name of `dir` under `root`.
    boot_dir: String,
    /// The most bytes of segments under `root`, all boots together.
    cap: u64,
    /// The open segment, its path and its length. None before the first append, or after the
    /// writer closed it to move the ring; the next append opens a new one.
    segment: Option<(std::fs::File, PathBuf, u64)>,
    /// A handle on `root`, opened without following a symlink.
    tree: Beneath,
}

/// The order number of a boot directory (`00000012-<boot>`).
pub fn order_of(dir: &Path) -> Option<u64> {
    order_of_name(dir.file_name()?.to_str()?)
}

/// [`order_of`] of the directory's name.
fn order_of_name(name: &str) -> Option<u64> {
    let (order, _) = name.split_once('-')?;
    (order.len() == 8).then(|| order.parse().ok()).flatten()
}

pub fn boot_of(dir: &Path) -> Option<&str> {
    boot_of_name(dir.file_name()?.to_str()?)
}

/// [`boot_of`] of the directory's name.
fn boot_of_name(name: &str) -> Option<&str> {
    name.split_once('-').map(|(_, boot)| boot)
}

/// The boot directories under `root`, oldest first.
pub fn boot_dirs(root: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| order_of(p).is_some())
        // X-ARCH30-3A-17 (B, no lint names `is_ok_and`): a boot folder whose lstat fails is left out of this round's list.
        // The list is only read (logship ships what it names); nothing is deleted, moved or marked shipped for a folder
        // that was not listed, and the next round looks again
        .filter(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()))
        .collect();
    dirs.sort();
    dirs
}

/// The segments of a boot directory: (first line, path, length), in order.
pub fn segments(dir: &Path) -> Vec<(u64, PathBuf, u64)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<(u64, PathBuf, u64)> = rd
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let first: u64 = path
                .file_name()?
                .to_str()?
                .strip_suffix(".ndjson")?
                .parse()
                .ok()?;
            let len = e.metadata().ok()?.len();
            Some((first, path, len))
        })
        .collect();
    out.sort_by_key(|s| s.0);
    out
}

impl Store {
    /// Opens the ring under `root` for `boot`, reusing the boot's directory if it has one. `cap`
    /// limits the segments of all boots under `root` together. The root is made inside its parent
    /// (the mount point of a data disk, `/run/azlin`: root's own paths) through a handle on the
    /// parent, and opened without following a symlink: one s3d put there is an error, and so is
    /// everything it plants later.
    pub fn open(root: &Path, boot: &str, cap: u64) -> std::io::Result<Store> {
        let bad = |why: &str| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("{}: {why}", root.display()),
            )
        };
        let parent = root.parent().ok_or_else(|| bad("no parent directory"))?;
        let name = root.file_name().ok_or_else(|| bad("no name"))?;
        // the parent is root's own path - the mount point of a data disk, `/run/azlin`, which the
        // ring (started first thing) may find not made yet
        std::fs::create_dir_all(parent)?;
        let top = Beneath::open(parent)?;
        match top.mkdir(Path::new(name), 0o755) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        let tree = top.sub(Path::new(name))?;
        let dirs = boot_dir_names(&tree)?;
        let boot_dir = match dirs.iter().find(|d| boot_of_name(d) == Some(boot)) {
            Some(d) => d.clone(),
            None => {
                let order = dirs
                    .iter()
                    .filter_map(|d| order_of_name(d))
                    .max()
                    .unwrap_or(0)
                    + 1;
                let d = format!("{order:08}-{boot}");
                tree.mkdir(Path::new(&d), 0o755)?;
                d
            }
        };
        // a real directory, not a link s3d put in its place
        tree.sub(Path::new(&boot_dir))?;
        Ok(Store {
            root: root.to_path_buf(),
            dir: root.join(&boot_dir),
            boot_dir,
            cap,
            segment: None,
            tree,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// `name` in this boot's directory, relative to the root.
    fn in_boot(&self, name: &str) -> PathBuf {
        Path::new(&self.boot_dir).join(name)
    }

    /// Opens a new segment for lines from `first_seq` on (syncing the one before).
    fn rotate(&mut self, first_seq: u64) -> std::io::Result<()> {
        if let Some((f, _, _)) = self.segment.take() {
            f.sync_data()?;
        }
        let name = format!("{first_seq:012}.ndjson");
        // a new file, appended to: whatever s3d planted at the name is unlinked, never written
        // through (REVIEW28 B7-10)
        let f = self.tree.create_new(&self.in_boot(&name), true, 0o644)?;
        self.segment = Some((f, self.dir.join(name), 0));
        Ok(())
    }

    /// Appends `recs` and returns how many lines the cap pushed out before logship shipped them.
    /// `shipped` is the last line of this boot that logship has, None if nothing yet.
    pub fn append(&mut self, recs: &[Record], shipped: Option<u64>) -> std::io::Result<u64> {
        let mut buf = String::new();
        for r in recs {
            let full = self
                .segment
                .as_ref()
                .is_none_or(|(_, _, len)| *len >= SEGMENT_BYTES.get());
            if full {
                self.write_buf(&mut buf)?;
                self.rotate(r.seq)?;
            }
            let line = r.to_json();
            buf.push_str(&line);
            buf.push('\n');
            if let Some((_, _, len)) = self.segment.as_mut() {
                *len += line.len() as u64 + 1;
            }
        }
        self.write_buf(&mut buf)?;
        self.enforce_cap(shipped)
    }

    fn write_buf(&mut self, buf: &mut String) -> std::io::Result<()> {
        if buf.is_empty() {
            return Ok(());
        }
        if let Some((f, _, _)) = self.segment.as_mut() {
            f.write_all(buf.as_bytes())?;
        }
        buf.clear();
        Ok(())
    }

    /// Drops the oldest segments (older boots first, never the open one) until the ring fits its cap.
    fn enforce_cap(&mut self, shipped: Option<u64>) -> std::io::Result<u64> {
        let open = self.segment.as_ref().map(|(_, p, _)| p.clone());
        // (boot directory, first line, segment file, length), oldest first
        let mut all: Vec<(String, u64, String, u64)> = Vec::new();
        for d in boot_dir_names(&self.tree)? {
            // a directory that s3d swapped or that does not read is left alone
            let Ok(files) = self
                .tree
                .sub(Path::new(&d))
                .and_then(|sub| segment_files(&sub))
            else {
                continue;
            };
            for (first, name, len) in files {
                all.push((d.clone(), first, name, len));
            }
        }
        let mut total: u64 = all.iter().map(|s| s.3).sum();
        let mut lost = 0u64;
        let mut left_empty = Vec::new();
        for (k, (dir, first, name, len)) in all.iter().enumerate() {
            if total <= self.cap {
                break;
            }
            let path = self.root.join(dir).join(name);
            if open.as_ref() == Some(&path) {
                continue;
            }
            if *dir == self.boot_dir {
                // This segment holds lines first..next-1 of this boot. Those after `shipped`
                // were never shipped, so they count as lost.
                if let Some(next) = all.get(k + 1).filter(|n| n.0 == *dir).map(|n| n.1) {
                    let last = next.saturating_sub(1);
                    let done = shipped.unwrap_or(0).max(first.saturating_sub(1));
                    lost += last.saturating_sub(done);
                }
            } else {
                left_empty.push(dir.clone());
            }
            self.tree.remove_file(&Path::new(dir).join(name))?;
            total = total.saturating_sub(*len);
        }
        left_empty.sort();
        left_empty.dedup();
        for dir in left_empty {
            let empty = self
                .tree
                .sub(Path::new(&dir))
                .and_then(|sub| segment_files(&sub))
                .is_ok_and(|segs| segs.is_empty());
            if empty {
                // The boot.json goes with the directory. If that fails, only a few bytes stay.
                if let Err(e) = self.tree.remove_all(Path::new(&dir)) {
                    crate::initwarn!("log ring: {}: {e}", self.root.join(&dir).display());
                }
            }
        }
        Ok(lost)
    }

    pub fn sync(&mut self) -> std::io::Result<()> {
        match self.segment.as_ref() {
            Some((f, _, _)) => f.sync_data(),
            None => Ok(()),
        }
    }

    /// Takes the segments of `other` (the same boot's tmpfs ring) and its status into this one and
    /// removes them there. Returns how many segments moved.
    pub fn import(&mut self, other: &Path) -> std::io::Result<u64> {
        let mut moved = 0;
        for (_, path, _) in segments(other) {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            // a new file here, copied, synced: a log segment, written as the ring writes them
            let mut src = std::fs::File::open(&path)?;
            let mut dst = self.tree.create_new(&self.in_boot(name), false, 0o644)?;
            std::io::copy(&mut src, &mut dst)?;
            dst.sync_all()?;
            std::fs::remove_file(&path)?;
            moved += 1;
        }
        if moved > 0 {
            self.tree.sub(Path::new(&self.boot_dir))?.sync()?;
        }
        let status = other.join(STATUS_FILE);
        #[expect(
            clippy::disallowed_methods,
            reason = "X-ARCH30-3A-17 B nothing is deleted or replaced on a failed stat: the status of the earlier tmpfs ring is not adopted and stays where it is, and the ring writes a fresh boot.json right after (Cmd::Attach calls maybe_status)"
        )]
        if status.exists() {
            let body = safe_fs::read_regular(&status, STATUS_CAP)?;
            self.tree
                .replace(&self.in_boot(STATUS_FILE), &body, 0o644)?;
            std::fs::remove_file(&status)?;
        }
        Ok(moved)
    }

    pub fn write_status(&self, json: &str) -> std::io::Result<()> {
        self.tree
            .replace(&self.in_boot(STATUS_FILE), json.as_bytes(), 0o644)
    }
}

/// The most a `boot.json` is read for when it moves from tmpfs to a disk.
const STATUS_CAP: u64 = 64 * 1024;

/// The boot directories of the ring `tree` holds, oldest first (a symlink or a file with such a
/// name is none).
fn boot_dir_names(tree: &Beneath) -> std::io::Result<Vec<String>> {
    let mut out: Vec<String> = tree
        .entries()?
        .into_iter()
        .filter(|e| e.kind == Kind::Dir)
        .filter_map(|e| e.name.into_string().ok())
        .filter(|n| order_of_name(n).is_some())
        .collect();
    out.sort();
    Ok(out)
}

/// The segments of a boot directory `sub`: (first line, file name, length), in order.
fn segment_files(sub: &Beneath) -> std::io::Result<Vec<(u64, String, u64)>> {
    let mut out: Vec<(u64, String, u64)> = sub
        .entries()?
        .into_iter()
        .filter(|e| e.kind == Kind::File)
        .filter_map(|e| {
            let name = e.name.into_string().ok()?;
            let first: u64 = name.strip_suffix(".ndjson")?.parse().ok()?;
            Some((first, name, e.len))
        })
        .collect();
    out.sort_by_key(|s| s.0);
    Ok(out)
}

/// Logs a warning for each `panic-<run>.txt` that a panicking run of init left under `root` (see
/// `panic.rs`), and renames the file to `.reported` so it is reported only once. `root` is a ring
/// root, beside files of s3d when it is on a disk: the files are read and renamed through a handle.
pub fn report_panics(root: &Path) {
    let Ok(tree) = Beneath::open(root) else {
        return;
    };
    let Ok(dirs) = boot_dir_names(&tree) else {
        return;
    };
    for d in dirs {
        let Ok(sub) = tree.sub(Path::new(&d)) else {
            continue;
        };
        let Ok(files) = sub.entries() else {
            continue;
        };
        for e in files.into_iter().filter(|e| e.kind == Kind::File) {
            let Ok(name) = e.name.into_string() else {
                continue;
            };
            if !(name.starts_with("panic-") && name.ends_with(".txt")) {
                continue;
            }
            // a record that does not read is still a panic that happened: said as unreadable
            let text = match sub.read(Path::new(&name), azlin_proto::units::ByteSize::kib(16)) {
                Ok(bytes) => String::from_utf8_lossy(&bytes).trim().to_string(),
                Err(e) => format!("(the record does not read: {e})"),
            };
            super::status::note_fault(&format!("the start program of this server crashed: {text}"));
            crate::initwarn!(
                "an earlier run of init panicked (boot {}): {text}",
                boot_of_name(&d).unwrap_or("?")
            );
            let reported = Path::new(&name).with_extension("reported");
            if let Err(e) = sub.rename(Path::new(&name), &reported) {
                crate::initwarn!("{}/{d}/{name}: {e}", root.display());
            }
        }
    }
}

/// The biggest segment a reader takes (a segment is cut at [`SEGMENT_BYTES`] plus one line).
const READ_CAP: u64 = SEGMENT_BYTES.get() + 2 * LINE_BYTES.to_usize() as u64 + 4096;

/// Up to `limit` records of `dir` after line `after`, in order (logship reads this way).
pub fn read_records_after(dir: &Path, after: u64, limit: usize) -> Vec<Record> {
    let segs = segments(dir);
    // the segment holding `after + 1`: the last one starting at or before it
    let from = segs
        .iter()
        .rposition(|(first, _, _)| *first <= after.saturating_add(1))
        .unwrap_or(0);
    let mut out = Vec::new();
    for (_, path, _) in segs.iter().skip(from) {
        let Ok(bytes) = safe_fs::read_regular(path, READ_CAP) else {
            continue;
        };
        for line in String::from_utf8_lossy(&bytes).lines() {
            if let Some(r) = Record::from_json(line).filter(|r| r.seq > after) {
                out.push(r);
                if out.len() >= limit {
                    return out;
                }
            }
        }
    }
    out
}

/// Every record in `dir`'s segments, in order.
pub fn read_dir_records(dir: &Path) -> Vec<Record> {
    read_records_after(dir, 0, usize::MAX)
}

// ---- the queue and the writer ---------------------------------------------------------------------

/// The RAM queue between [`push`] and the writer thread.
struct Queue {
    /// Records waiting for the writer, oldest first.
    recs: VecDeque<Record>,
    /// The [`cost`] of `recs` together. `push` keeps it under [`QUEUE_BYTES`].
    bytes: usize,
    /// The last sequence number given out. They start at 1 and are unique per boot key (each run
    /// of init has its own key). logship and the segment names rely on that.
    next_seq: u64,
    /// Records the full queue dropped, for `boot.json`.
    dropped: u64,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue {
    recs: VecDeque::new(),
    bytes: 0,
    next_seq: 0,
    dropped: 0,
});
/// Wakes the writer when `push` added a record.
static WAKE: Condvar = Condvar::new();

fn queue() -> std::sync::MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(|p| p.into_inner())
}

/// A record's share of [`QUEUE_BYTES`].
fn cost(r: &Record) -> usize {
    r.message.len() + 64
}

/// Puts a line into the ring. Never blocks on I/O. `message` must be scrubbed already (`log.rs`
/// does that).
pub fn push(source: Source, level: Level, message: String, boot_us: Option<u64>) {
    let at_ms = wall_ms();
    let boot_us = boot_us.unwrap_or_else(super::sys::boottime_us);
    queue().push_rec(source, level, message, at_ms, boot_us);
    WAKE.notify_one();
}

impl Queue {
    /// [`push`] into this queue: the line cut to [`LINE_BYTES`], numbered, and the oldest lines
    /// dropped (and counted) until it fits [`QUEUE_BYTES`].
    fn push_rec(
        &mut self,
        source: Source,
        level: Level,
        message: String,
        at_ms: i64,
        boot_us: u64,
    ) {
        let mut message = message;
        if message.len() > LINE_BYTES.to_usize() {
            let mut cut = LINE_BYTES.to_usize();
            while !message.is_char_boundary(cut) {
                cut -= 1;
            }
            message.truncate(cut);
            message.push_str(" [cut]");
        }
        self.next_seq += 1;
        let rec = Record {
            seq: self.next_seq,
            at_ms,
            boot_us,
            source,
            level,
            message,
        };
        let size = cost(&rec);
        while self.bytes + size > QUEUE_BYTES.to_usize() {
            let Some(old) = self.recs.pop_front() else {
                break;
            };
            self.bytes = self.bytes.saturating_sub(cost(&old));
            self.dropped += 1;
        }
        self.bytes += size;
        self.recs.push_back(rec);
    }
}

/// What the queue holds now (the tests look into it; nothing drains it there).
#[cfg(test)]
pub fn queued() -> Vec<(Source, Level, String)> {
    queue()
        .recs
        .iter()
        .map(|r| (r.source, r.level, r.message.clone()))
        .collect()
}

/// The last line number given out, which is also how many lines were pushed (the numbers start at
/// 1 and have no gaps), and how many lines the full queue dropped.
pub fn counters() -> (u64, u64) {
    let q = queue();
    (q.next_seq, q.dropped)
}

fn wall_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// What the writer thread is asked to do besides writing.
enum Cmd {
    /// Move the ring onto the data disk mounted here.
    Attach(PathBuf),
    /// Move the ring off this mount point, then reply.
    Detach(PathBuf, mpsc::Sender<()>),
    /// Write and sync everything queued, then reply.
    Sync(mpsc::Sender<()>),
}

/// The writer's command channel, set once by [`start`].
static CMDS: OnceLock<mpsc::Sender<Cmd>> = OnceLock::new();
/// This boot's key, once [`start`] ran.
static BOOT: OnceLock<String> = OnceLock::new();

/// Waits at most `limit` until logship says it has this boot's lines up to `upto` (`true`), polling
/// every 2 s.
pub fn wait_shipped(upto: u64, limit: Duration) -> bool {
    let Some(boot) = BOOT.get() else {
        return false;
    };
    let deadline = Instant::now() + limit;
    loop {
        if shipped_of(boot).is_some_and(|s| s >= upto) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}
/// The directory the writer writes to now. The panic hook (`panic.rs`) puts its file there.
static CURRENT_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The directory of this boot's ring right now, if the lock is free (the panic hook must not wait).
pub fn current_dir() -> Option<PathBuf> {
    CURRENT_DIR.try_lock().ok().and_then(|g| g.clone())
}

/// The data disk the writer writes the ring on now (its mount point); none: tmpfs.
static ATTACHED: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The data disk the ring is written on now; none: it is on tmpfs, and
/// `disk_reconcile::LogRing` puts it on a disk when there is one to put it on.
pub fn attached() -> Option<PathBuf> {
    ATTACHED.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

fn set_attached(mount: Option<PathBuf>) {
    *ATTACHED.lock().unwrap_or_else(|p| p.into_inner()) = mount;
}

/// How long a disk the writer failed on stays out the first time; it doubles with each failure, up
/// to [`LEFT_MAX`].
const LEFT_FIRST: Duration = Duration::from_secs(5 * 60);
const LEFT_MAX: Duration = Duration::from_secs(60 * 60);

/// A mount point the ring is not put back on.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Left {
    mount: String,
    /// Until when. None: until the disk was unmounted (an evacuation: its data is moved away and the
    /// disk pulled).
    until: Option<Instant>,
    /// The failed writes on it so far (an evacuation is none).
    strikes: u32,
}

/// The mount points the ring was moved off and is not put back on.
static LEFT: Mutex<Vec<Left>> = Mutex::new(Vec::new());

fn left() -> std::sync::MutexGuard<'static, Vec<Left>> {
    LEFT.lock().unwrap_or_else(|p| p.into_inner())
}

/// Takes `mount` out of `left` until it was unmounted ([`unmounted`]): its data is being moved
/// away, and a ring on it would keep the unmount from finishing.
fn mark_evacuated(left: &mut Vec<Left>, mount: &str) {
    match left.iter_mut().find(|e| e.mount == mount) {
        Some(e) => e.until = None,
        None => left.push(Left {
            mount: mount.to_string(),
            until: None,
            strikes: 0,
        }),
    }
}

/// Takes `mount` out of `left` for a while: the writer failed on it at `at`. The wait doubles with
/// every failure; an evacuation stays an evacuation.
fn mark_failed(left: &mut Vec<Left>, mount: &str, at: Instant) {
    if left.iter().any(|e| e.mount == mount && e.until.is_none()) {
        return;
    }
    let strikes = left
        .iter()
        .find(|e| e.mount == mount)
        .map_or(0, |e| e.strikes)
        .saturating_add(1);
    let out = LEFT_FIRST
        .saturating_mul(1u32 << strikes.saturating_sub(1).min(8))
        .min(LEFT_MAX);
    left.retain(|e| e.mount != mount);
    left.push(Left {
        mount: mount.to_string(),
        until: Some(at + out),
        strikes,
    });
}

/// The mount points of `left` the ring is not put on at `now`.
fn out_at(left: &[Left], now: Instant) -> Vec<String> {
    left.iter()
        .filter(|e| e.until.is_none_or(|u| now < u))
        .map(|e| e.mount.clone())
        .collect()
}

fn leave_evacuated(mount: &str) {
    mark_evacuated(&mut left(), mount);
}

fn leave_failed(mount: &Path, at: Instant) {
    mark_failed(&mut left(), &mount.to_string_lossy(), at);
}

/// The mount points the ring is not put on at `now`.
pub fn left_at(now: Instant) -> Vec<String> {
    out_at(&left(), now)
}

/// `mount` was unmounted: a disk mounted there again is a new one, and the ring may go on it.
pub fn unmounted(mount: &str) {
    left().retain(|e| e.mount != mount);
}

/// Forgets the mount points of `left` that are not in `mounted`.
fn forget(left: &mut Vec<Left>, mounted: &[String]) {
    left.retain(|e| mounted.contains(&e.mount));
}

/// Forgets the mount points that are not mounted any more (`mounted`: the data disks mounted now),
/// whatever way they went.
pub fn forget_gone(mounted: &[String]) {
    forget(&mut left(), mounted);
}

fn send(cmd: Cmd) -> bool {
    CMDS.get().is_some_and(|tx| tx.send(cmd).is_ok())
}

/// Moves the ring onto the data disk mounted at `mount_point`. The tmpfs segments move there first.
pub fn attach(mount_point: &str) {
    if !send(Cmd::Attach(PathBuf::from(mount_point))) {
        crate::initwarn!("log ring: no writer to move onto {mount_point}");
    }
}

/// Moves the ring off `mount_point` before it is unmounted, back to tmpfs, and keeps it off the
/// disk until [`unmounted`] says it is gone. Waits at most 5 s.
pub fn detach(mount_point: &str) {
    leave_evacuated(mount_point);
    let (tx, rx) = mpsc::channel();
    if send(Cmd::Detach(PathBuf::from(mount_point), tx))
        && rx.recv_timeout(Duration::from_secs(5)).is_err()
    {
        crate::initwarn!("log ring: the writer did not leave {mount_point} within 5 s");
    }
}

/// Writes and syncs everything pushed so far. Waits at most 2 s.
pub fn sync() {
    let (tx, rx) = mpsc::channel();
    if send(Cmd::Sync(tx)) {
        let _ = rx.recv_timeout(Duration::from_secs(2)); // late: the writer is stuck on a disk
    }
}

fn set_current(dir: Option<PathBuf>) {
    *CURRENT_DIR.lock().unwrap_or_else(|p| p.into_inner()) = dir;
}

/// Starts the writer for boot `boot` (the boot key); a second call does nothing.
pub fn start(boot: String) {
    let (tx, rx) = mpsc::channel();
    if CMDS.set(tx).is_err() {
        return;
    }
    let _ = BOOT.set(boot.clone()); // set once, with CMDS
    let spawned = std::thread::Builder::new()
        .name("log-ring".into())
        .spawn(move || Writer::new(boot).run(rx));
    if let Err(e) = spawned {
        crate::initwarn!(
            "log ring: no writer thread ({e}): the newest lines stay in the RAM queue only \
             ({QUEUE_BYTES} bytes at most), no ring and no logship gets them",
            QUEUE_BYTES = QUEUE_BYTES.get()
        );
    }
}

/// What logship says it has of `boot`: the file holds `<boot> <seq>`.
fn shipped_of(boot: &str) -> Option<u64> {
    shipped_in(Path::new(SHIPPED_FILE), boot)
}

/// [`shipped_of`] in the marker file `path`. A marker that cannot be read says nothing shipped, and
/// the writer counts the lines it pushes out as lost: the safe side.
pub(crate) fn shipped_in(path: &Path, boot: &str) -> Option<u64> {
    let text = safe_fs::read_regular_string(path, 256).ok()?;
    let (b, seq) = text.trim().split_once(' ')?;
    (b == boot).then(|| seq.parse().ok()).flatten()
}

/// The marker's contents when logship has the lines of `boot` up to `last`: the one spelling of
/// what [`shipped_in`] reads.
pub(crate) fn shipped_line(boot: &str, last: u64) -> String {
    format!("{boot} {last}\n")
}

/// The writer thread's state.
struct Writer {
    /// This boot's key. It names the ring directories and is matched against logship's
    /// [`SHIPPED_FILE`].
    boot: String,
    /// The tmpfs ring. None if `/run/azlin/log` could not be opened.
    tmp: Option<Store>,
    /// The data disk's mount point and its ring, set by [`attach`]. While set, it is the ring that
    /// is written.
    disk: Option<(PathBuf, Store)>,
    /// When the written ring was synced last. It is synced at least every 2 s.
    last_sync: Instant,
    /// Lines were written since the last sync.
    unsynced: bool,
    /// When `boot.json` was written last. It is rewritten at least every 10 s for the counters.
    last_status: Instant,
    /// Lines lost after the queue: pushed out unshipped, or not writable anywhere.
    lost: u64,
    /// The "lines are lost" warning was given. It is given once until a write works again.
    warned: bool,
    /// Lines no ring directory took (no tmpfs ring and no disk, or both failing), oldest first.
    /// The next ring that takes a write gets them first. At most [`RAM_BYTES`].
    ram: VecDeque<Record>,
    /// The [`cost`] of `ram` together.
    ram_bytes: usize,
}

impl Writer {
    fn new(boot: String) -> Writer {
        let tmp = match Store::open(Path::new(TMP_ROOT), &boot, TMP_BYTES.get()) {
            Ok(s) => Some(s),
            Err(e) => {
                crate::initwarn!(
                    "log ring: {TMP_ROOT}: {e}: the newest lines stay in RAM ({RAM_BYTES} bytes \
                     at most) until a data disk's ring takes them",
                    RAM_BYTES = RAM_BYTES.get()
                );
                None
            }
        };
        set_current(tmp.as_ref().map(|s| s.dir().to_path_buf()));
        Writer {
            boot,
            tmp,
            disk: None,
            last_sync: Instant::now(),
            unsynced: false,
            last_status: Instant::now(),
            lost: 0,
            warned: false,
            ram: VecDeque::new(),
            ram_bytes: 0,
        }
    }

    fn run(mut self, rx: mpsc::Receiver<Cmd>) {
        loop {
            let batch = take_batch(Duration::from_millis(500));
            self.write(&batch);
            while let Ok(cmd) = rx.try_recv() {
                self.handle(cmd);
            }
            self.maybe_status(false);
        }
    }

    fn active(&mut self) -> Option<&mut Store> {
        match self.disk.as_mut() {
            Some((_, s)) => Some(s),
            None => self.tmp.as_mut(),
        }
    }

    fn write(&mut self, batch: &[Record]) {
        if batch.is_empty() && self.ram.is_empty() {
            if self.unsynced && self.last_sync.elapsed() >= Duration::from_secs(2) {
                self.sync();
            }
            return;
        }
        // what no ring took before goes first, so the lines stay in order
        let mut pending: Vec<Record> = self.ram.drain(..).collect();
        self.ram_bytes = 0;
        pending.extend_from_slice(batch);
        let shipped = shipped_of(&self.boot);
        let result = match self.active() {
            Some(s) => s.append(&pending, shipped),
            None => Err(std::io::Error::other("no ring directory")),
        };
        let urgent = pending.iter().any(|r| r.level <= Level::Warn);
        match result {
            Ok(lost) => {
                self.lost += lost;
                self.unsynced = true;
                self.warned = false;
            }
            Err(e) => {
                let again = match self.disk.take() {
                    Some((mount, _)) => {
                        crate::initwarn!("log ring: {}: {e}; back to {TMP_ROOT}", mount.display());
                        leave_failed(&mount, Instant::now());
                        set_attached(None);
                        set_current(self.tmp.as_ref().map(|s| s.dir().to_path_buf()));
                        match self.tmp.as_mut() {
                            Some(t) => t.append(&pending, shipped),
                            None => Err(e),
                        }
                    }
                    None => Err(e),
                };
                match again {
                    Ok(lost) => {
                        self.lost += lost;
                        self.unsynced = true;
                    }
                    Err(e) => {
                        if !self.warned {
                            crate::initwarn!(
                                "log ring: {e}: the newest lines stay in RAM ({RAM_BYTES} bytes at \
                                 most) until a ring directory takes them", RAM_BYTES = RAM_BYTES.get()
                            );
                            self.warned = true;
                        }
                        self.keep(pending);
                    }
                }
            }
        }
        if urgent || self.last_sync.elapsed() >= Duration::from_secs(2) {
            self.sync();
        }
    }

    /// Keeps `recs` in the RAM ring after what it holds. Past [`RAM_BYTES`] the oldest go and
    /// count as lost.
    fn keep(&mut self, recs: Vec<Record>) {
        for r in recs {
            self.ram_bytes += cost(&r);
            self.ram.push_back(r);
        }
        while self.ram_bytes > RAM_BYTES.to_usize() {
            let Some(old) = self.ram.pop_front() else {
                break;
            };
            self.ram_bytes = self.ram_bytes.saturating_sub(cost(&old));
            self.lost += 1;
        }
    }

    fn sync(&mut self) {
        if let Some(s) = self.active() {
            if let Err(e) = s.sync() {
                crate::initwarn!("log ring: sync: {e}");
            }
        }
        self.unsynced = false;
        self.last_sync = Instant::now();
    }

    fn maybe_status(&mut self, now: bool) {
        let dirty = crate::init::status::take_dirty();
        if !(now || dirty || self.last_status.elapsed() >= Duration::from_secs(10)) {
            return;
        }
        self.last_status = Instant::now();
        let (lines, dropped) = counters();
        let lost = self.lost;
        let Some(json) = crate::init::status::json(lines, dropped + lost) else {
            return;
        };
        if let Some(s) = self.active() {
            if let Err(e) = s.write_status(&json) {
                crate::initwarn!("log ring: {STATUS_FILE}: {e}");
            }
        }
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Sync(reply) => {
                let rest = take_batch(Duration::ZERO);
                self.write(&rest);
                self.sync();
                self.maybe_status(true);
                let _ = reply.send(()); // the caller may have stopped waiting
            }
            Cmd::Attach(mount) => {
                if self.disk.is_some() {
                    return;
                }
                match Store::open(&mount.join(DISK_DIR), &self.boot, DISK_BYTES.get()) {
                    Ok(mut disk) => {
                        if let Some(t) = self.tmp.as_mut() {
                            // Close the tmpfs segment. It is complete on its own, and everything
                            // on tmpfs moves to the disk now.
                            let _ = t.sync(); // tmpfs: nothing to wait for
                            t.segment = None;
                            match disk.import(&t.dir) {
                                Ok(n) => crate::initlog!(
                                    "log ring: on {} ({n} segment(s) from {TMP_ROOT})",
                                    mount.display()
                                ),
                                Err(e) => crate::initwarn!(
                                    "log ring: moving {TMP_ROOT} onto {}: {e}",
                                    mount.display()
                                ),
                            }
                        }
                        set_current(Some(disk.dir().to_path_buf()));
                        set_attached(Some(mount.clone()));
                        self.disk = Some((mount, disk));
                        self.maybe_status(true);
                    }
                    Err(e) => {
                        // remembered like a disk the writer failed on: the reconciler asks the NEXT
                        // disk at its next try, not this one again at 60 s, 120 s ... (a first
                        // disk that mounts but will not open - its XFS shut down, a `.azlin-log`
                        // that is a link s3d planted - pinned the ring to 4 MiB of RAM for the
                        // whole boot while eleven disks were healthy: X-DELTA-NODE-INIT-21)
                        leave_failed(&mount, Instant::now());
                        crate::initwarn!(
                            "log ring: {}: {e}; staying on {TMP_ROOT}, another disk is tried next",
                            mount.display()
                        );
                    }
                }
            }
            Cmd::Detach(mount, reply) => {
                let leaving = self
                    .disk
                    .as_ref()
                    .is_some_and(|(m, _)| m.starts_with(&mount) || mount.starts_with(m));
                if leaving {
                    let rest = take_batch(Duration::ZERO);
                    self.write(&rest);
                    self.sync();
                    self.maybe_status(true);
                    if let Some((m, _)) = self.disk.take() {
                        crate::initlog!("log ring: off {} (back to {TMP_ROOT})", m.display());
                    }
                    set_attached(None);
                    set_current(self.tmp.as_ref().map(|s| s.dir().to_path_buf()));
                }
                let _ = reply.send(()); // the caller may have stopped waiting
            }
        }
    }
}

/// The queue's records, after waiting up to `wait` for the first one.
fn take_batch(wait: Duration) -> Vec<Record> {
    let q = queue();
    let mut q = if wait.is_zero() {
        q
    } else {
        WAKE.wait_timeout_while(q, wait, |q| q.recs.is_empty())
            .map(|(g, _)| g)
            .unwrap_or_else(|p| p.into_inner().0)
    };
    q.bytes = 0;
    std::mem::take(&mut q.recs).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(seq: u64, level: Level, msg: &str) -> Record {
        Record {
            seq,
            at_ms: 1_790_000_000_000 + seq as i64,
            boot_us: 5_000_000 + seq,
            source: Source::S3d,
            level,
            message: msg.to_string(),
        }
    }

    /// A writer without a ring directory, as when `/run/azlin/log` could not be opened.
    fn homeless() -> Writer {
        Writer {
            boot: "b-test".into(),
            tmp: None,
            disk: None,
            last_sync: Instant::now(),
            unsynced: false,
            last_status: Instant::now(),
            lost: 0,
            warned: false,
            ram: VecDeque::new(),
            ram_bytes: 0,
        }
    }

    #[test]
    fn without_a_ring_the_newest_lines_stay_in_ram_and_go_to_the_first_ring_that_opens() {
        let mut w = homeless();
        w.write(&[rec(1, Level::Info, "one"), rec(2, Level::Info, "two")]);
        w.write(&[rec(3, Level::Warn, "three")]);
        assert_eq!(w.lost, 0, "nothing is lost yet");
        assert_eq!(w.ram.len(), 3, "kept in RAM");
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path(), "b-test", TMP_BYTES.get()).unwrap();
        let dir = store.dir().to_path_buf();
        w.tmp = Some(store);
        w.write(&[rec(4, Level::Info, "four")]);
        assert!(w.ram.is_empty(), "the ring took them");
        let seqs: Vec<u64> = read_dir_records(&dir).iter().map(|r| r.seq).collect();
        assert_eq!(seqs, vec![1, 2, 3, 4], "in order, the RAM lines first");
    }

    #[test]
    fn the_lines_kept_in_ram_are_bounded_and_the_oldest_count_as_lost() {
        let mut w = homeless();
        let line = "x".repeat(1000);
        let each = cost(&rec(1, Level::Info, &line));
        let n = (RAM_BYTES.to_usize() / each) as u64 + 10;
        for seq in 1..=n {
            w.write(&[rec(seq, Level::Info, &line)]);
        }
        assert!(w.ram_bytes <= RAM_BYTES.to_usize(), "{} bytes", w.ram_bytes);
        assert_eq!(w.lost + w.ram.len() as u64, n, "every line kept or counted");
        assert!(w.lost >= 10, "{} lost", w.lost);
        assert_eq!(w.ram.back().map(|r| r.seq), Some(n), "the newest stays");
    }

    #[test]
    fn a_record_reads_back_from_its_line() {
        let r = rec(7, Level::Warn, "tab\there \"quoted\" \u{1F600}\nnewline");
        let line = r.to_json();
        assert!(!line.contains('\n'), "one record, one line");
        assert_eq!(Record::from_json(&line), Some(r));
        assert_eq!(Record::from_json("{\"s\":1}"), None);
        assert_eq!(Record::from_json("not json"), None);
    }

    #[test]
    fn segments_rotate_and_the_oldest_go_when_the_ring_is_full() {
        let d = tempfile::tempdir().unwrap();
        let mut store = Store::open(d.path(), "boot-a", 3 * SEGMENT_BYTES.get()).unwrap();
        let big = "x".repeat(4000);
        let recs: Vec<Record> = (1..=1200).map(|i| rec(i, Level::Info, &big)).collect();
        store.append(&recs, None).unwrap();
        store.sync().unwrap();
        let back = read_dir_records(store.dir());
        assert!(!back.is_empty());
        assert_eq!(
            back.last().map(|r| r.seq),
            Some(1200),
            "the newest line is kept"
        );
        let total: u64 = std::fs::read_dir(store.dir())
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "ndjson"))
            .map(|e| e.metadata().unwrap().len())
            .sum();
        assert!(
            total <= 3 * SEGMENT_BYTES.get() + 8192,
            "{total} bytes kept"
        );
        assert!(back.len() < 1200, "the oldest segments were dropped");
        // what is kept is a run without holes, ending at the newest
        let first = back.first().unwrap().seq;
        assert_eq!(
            back.iter().map(|r| r.seq).collect::<Vec<_>>(),
            (first..=1200).collect::<Vec<_>>()
        );
    }

    #[test]
    fn lines_pushed_out_before_logship_shipped_them_are_counted() {
        let d = tempfile::tempdir().unwrap();
        let mut store = Store::open(d.path(), "boot-a", 2 * SEGMENT_BYTES.get()).unwrap();
        let big = "y".repeat(4000);
        let recs: Vec<Record> = (1..=1000).map(|i| rec(i, Level::Info, &big)).collect();
        let lost = store.append(&recs, Some(10)).unwrap();
        // exactly the unshipped lines dropped: those before the first kept segment, past line
        // 10 (TESTREVIEW27 ring.rs:901)
        let first_kept = segments(store.dir())
            .iter()
            .map(|s| s.0)
            .min()
            .expect("a segment is kept");
        assert!(first_kept > 11, "the cap pushed lines out: {first_kept}");
        assert_eq!(
            lost,
            first_kept - 1 - 10,
            "lines past what was shipped were dropped uncounted"
        );
        let mut store = Store::open(d.path(), "boot-b", 2 * SEGMENT_BYTES.get()).unwrap();
        let recs: Vec<Record> = (1..=1000).map(|i| rec(i, Level::Info, &big)).collect();
        assert_eq!(store.append(&recs, Some(1000)).unwrap(), 0, "all shipped");
    }

    #[test]
    fn older_boots_go_first_and_boot_directories_keep_their_order() {
        let d = tempfile::tempdir().unwrap();
        let big = "z".repeat(4000);
        for boot in ["first", "second", "third"] {
            let mut s = Store::open(d.path(), boot, 2 * SEGMENT_BYTES.get()).unwrap();
            let recs: Vec<Record> = (1..=300).map(|i| rec(i, Level::Info, &big)).collect();
            s.append(&recs, None).unwrap();
            s.write_status("{}").unwrap();
        }
        let dirs = boot_dirs(d.path());
        let names: Vec<String> = dirs
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert!(
            names.last().is_some_and(|n| n.ends_with("third")),
            "{names:?}"
        );
        assert!(
            !names.iter().any(|n| n.ends_with("first")),
            "the oldest boot went first: {names:?}"
        );
        // reopening a boot finds its directory again
        let again = Store::open(d.path(), "third", 2 * SEGMENT_BYTES.get()).unwrap();
        assert_eq!(again.dir(), dirs.last().unwrap().as_path());
    }

    /// REVIEW28 B7-14: after a detach or a failed write the ring was on tmpfs for the rest of the
    /// boot. The places it may be put back on: not a disk that is being evacuated (until it was
    /// unmounted), a disk the writer failed on only after a while that doubles with each failure
    /// (5 min, 10, 20 ... at most an hour), and an evacuation is not turned into a timeout by a
    /// failed write.
    #[test]
    fn b7_14_the_ring_is_not_put_back_on_a_disk_being_evacuated_or_one_that_just_failed() {
        let t0 = Instant::now();
        let min = |m: u64| t0 + Duration::from_secs(m * 60);
        let mut left = Vec::new();
        mark_evacuated(&mut left, "/data/azlin-data0");
        assert_eq!(
            out_at(&left, min(10_000)),
            ["/data/azlin-data0"],
            "until unmounted"
        );
        mark_failed(&mut left, "/data/azlin-data1", t0);
        assert_eq!(out_at(&left, min(4)).len(), 2);
        assert_eq!(out_at(&left, min(6)), ["/data/azlin-data0"], "five minutes");
        mark_failed(&mut left, "/data/azlin-data1", min(6));
        assert_eq!(
            out_at(&left, min(15)).len(),
            2,
            "ten minutes the second time"
        );
        assert_eq!(out_at(&left, min(17)).len(), 1);
        for i in 0..20 {
            mark_failed(&mut left, "/data/azlin-data1", min(20 + i));
        }
        assert_eq!(
            out_at(&left, min(60)).len(),
            2,
            "an hour at most, from the last failure at 39"
        );
        assert_eq!(
            out_at(&left, min(39) + LEFT_MAX + Duration::from_secs(1)).len(),
            1
        );
        // an evacuation stays one when the disk also failed
        mark_failed(&mut left, "/data/azlin-data0", min(1));
        assert_eq!(
            left.iter()
                .find(|e| e.mount == "/data/azlin-data0")
                .map(|e| e.until),
            Some(None)
        );
    }

    /// REVIEW28 B7-10, through `Store::append`, the call the writer makes: s3d plants a symlink at
    /// the name of the segment the next rotation opens (it can know the sequence numbers), pointing
    /// at a file of root's. The old `create + append` open wrote the line through it; now the link
    /// is replaced by a file of the ring's own and the target is untouched.
    #[test]
    fn b7_10_a_symlink_planted_for_the_next_segment_is_never_written_through() {
        let d = tempfile::tempdir().unwrap();
        let mut store = Store::open(d.path(), "boot-a", 3 * SEGMENT_BYTES.get()).unwrap();
        let victim = tempfile::tempdir().unwrap();
        let target = victim.path().join("node.toml");
        std::fs::write(&target, b"seed = \"secret\"\n").unwrap();
        let planted = store.dir().join(format!("{:012}.ndjson", 7));
        std::os::unix::fs::symlink(&target, &planted).unwrap();
        store
            .append(&[rec(7, Level::Info, "after the plant")], None)
            .unwrap();
        store.sync().unwrap();
        assert_eq!(
            std::fs::read(&target).unwrap(),
            b"seed = \"secret\"\n",
            "the file the link pointed at got a line of JSON"
        );
        assert!(!std::fs::symlink_metadata(&planted)
            .unwrap()
            .file_type()
            .is_symlink());
        let back: Vec<u64> = read_dir_records(store.dir())
            .iter()
            .map(|r| r.seq)
            .collect();
        assert_eq!(back, vec![7], "the line is in the ring's own file");
    }

    /// A ring root that is a symlink (s3d renamed `.azlin-log` and put a link in its place) and a boot
    /// directory that is a symlink are errors, never followed: the writer goes back to tmpfs.
    #[test]
    fn b7_10_a_ring_root_or_a_boot_directory_that_is_a_symlink_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let root = d.path().join(".azlin-log");
        std::os::unix::fs::symlink(elsewhere.path(), &root).unwrap();
        assert!(Store::open(&root, "boot-a", TMP_BYTES.get()).is_err());
        assert_eq!(std::fs::read_dir(elsewhere.path()).unwrap().count(), 0);
        // a real root with a link in the place of this boot's directory
        let root2 = d.path().join("ring2");
        std::fs::create_dir(&root2).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), root2.join("00000001-boot-a")).unwrap();
        assert!(Store::open(&root2, "boot-a", TMP_BYTES.get()).is_err());
        assert_eq!(std::fs::read_dir(elsewhere.path()).unwrap().count(), 0);
    }

    /// X-AR4-29 / B7-10, the cap: an old boot's directory with a link s3d planted inside it is
    /// emptied and removed as the link, and what the link points at is untouched.
    #[test]
    fn x_ar4_29_an_old_boots_directory_is_removed_without_following_what_s3d_planted() {
        let d = tempfile::tempdir().unwrap();
        let victim = tempfile::tempdir().unwrap();
        std::fs::write(victim.path().join("precious"), b"keep").unwrap();
        {
            let mut old = Store::open(d.path(), "old", 2 * SEGMENT_BYTES.get()).unwrap();
            old.append(&[rec(1, Level::Info, "old boot")], None)
                .unwrap();
            old.sync().unwrap();
            std::os::unix::fs::symlink(victim.path(), old.dir().join("link")).unwrap();
        }
        let mut now = Store::open(d.path(), "now", 2 * SEGMENT_BYTES.get()).unwrap();
        let big = "x".repeat(4000);
        let recs: Vec<Record> = (1..=900).map(|i| rec(i, Level::Info, &big)).collect();
        now.append(&recs, None).unwrap();
        now.sync().unwrap();
        let boots: Vec<String> = boot_dirs(d.path())
            .iter()
            .filter_map(|p| boot_of(p).map(String::from))
            .collect();
        assert_eq!(boots, ["now"], "the old boot went with its link: {boots:?}");
        assert_eq!(
            std::fs::read(victim.path().join("precious")).unwrap(),
            b"keep",
            "what the link pointed at is untouched"
        );
    }

    /// The ring (started first thing) may find `/run/azlin` not made yet: the parent of the root is
    /// made, as `create_dir_all` made the whole path before the ring went through a handle.
    #[test]
    fn a_ring_root_whose_parent_is_not_made_yet_is_made() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("run/azlin/log");
        let store = Store::open(&root, "boot-a", TMP_BYTES.get()).unwrap();
        assert!(store.dir().is_dir());
        assert_eq!(boot_dirs(&root).len(), 1);
    }

    /// An unmounted disk is let go of at once (a disk mounted there again is a new one), and a mount
    /// point that is not in the table any more is forgotten.
    #[test]
    fn b7_14_a_disk_that_was_unmounted_or_is_gone_may_hold_the_ring_again() {
        // the global list, with mount points no other test names
        let a = "/data/b7-14-global-a";
        leave_evacuated(a);
        assert!(left_at(Instant::now()).contains(&a.to_string()));
        unmounted(a);
        assert!(!left_at(Instant::now()).contains(&a.to_string()));
        // a local list: only what is still mounted stays
        let mut left = Vec::new();
        mark_evacuated(&mut left, "/data/azlin-data0");
        mark_evacuated(&mut left, "/data/azlin-data2");
        forget(&mut left, &["/data/azlin-data2".to_string()]);
        assert_eq!(out_at(&left, Instant::now()), ["/data/azlin-data2"]);
    }

    /// X-DELTA-NODE-INIT-21: an Attach that failed (the disk mounts, its ring directory will not open)
    /// was not remembered, so the reconciler picked the same first disk again at 60 s, 120 s ... for
    /// the whole boot. The writer that failed to attach leaves the disk like one it failed to write
    /// on: out of `left_at` for a while, and doubling; a disk that attaches is not left.
    #[test]
    fn x_delta_node_init_21_a_disk_the_ring_could_not_attach_to_is_left_for_a_while() {
        let mounts = tempfile::tempdir().unwrap();
        let broken = mounts.path().join("data0");
        let healthy = mounts.path().join("data1");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::create_dir_all(&healthy).unwrap();
        // `.azlin-log` is a plain file on the first disk: the ring directory cannot be made there
        std::fs::write(broken.join(DISK_DIR), b"s3d planted this").unwrap();
        let mut w = homeless();
        w.handle(Cmd::Attach(broken.clone()));
        assert!(w.disk.is_none(), "the ring did not attach");
        let out = left_at(Instant::now());
        let broken_s = broken.to_string_lossy().to_string();
        let healthy_s = healthy.to_string_lossy().to_string();
        assert!(out.contains(&broken_s), "the failed disk is left: {out:?}");
        // the reconciler's next pick is the other disk
        let mounted = [broken_s.clone(), healthy_s.clone()];
        let pick = mounted
            .iter()
            .find(|d| !left_at(Instant::now()).contains(d));
        assert_eq!(pick, Some(&healthy_s));
        // the healthy disk attaches and is not left
        w.handle(Cmd::Attach(healthy.clone()));
        assert!(w.disk.is_some(), "the next disk took the ring");
        assert!(!left_at(Instant::now()).contains(&healthy_s));
        unmounted(&broken_s);
        unmounted(&healthy_s);
        // (the writer set the process-wide pointers to its ring: not for the next test)
        set_attached(None);
        set_current(None);
    }

    #[test]
    fn attaching_a_disk_takes_the_tmpfs_lines_along() {
        let tmp = tempfile::tempdir().unwrap();
        let disk = tempfile::tempdir().unwrap();
        let mut t = Store::open(tmp.path(), "boot-a", TMP_BYTES.get()).unwrap();
        t.append(
            &[rec(1, Level::Info, "kernel"), rec(2, Level::Warn, "early")],
            None,
        )
        .unwrap();
        t.sync().unwrap();
        let mut on_disk = Store::open(disk.path(), "boot-a", DISK_BYTES.get()).unwrap();
        assert_eq!(on_disk.import(t.dir()).unwrap(), 1, "one segment moved");
        on_disk
            .append(&[rec(3, Level::Info, "after the disk")], None)
            .unwrap();
        on_disk.sync().unwrap();
        let back: Vec<u64> = read_dir_records(on_disk.dir())
            .iter()
            .map(|r| r.seq)
            .collect();
        assert_eq!(back, vec![1, 2, 3]);
        assert!(read_dir_records(t.dir()).is_empty(), "moved, not copied");
    }

    /// TESTREVIEW27 (ring.rs:970): on a queue of the test's own (the static one is shared with
    /// log.rs's test, which reads it), a full queue drops exactly its oldest lines past
    /// QUEUE_BYTES and counts each, keeps the newest, numbers every line, and no push waits.
    #[test]
    fn a_full_queue_of_its_own_drops_exactly_its_oldest_lines_and_never_waits() {
        let mut q = Queue {
            recs: VecDeque::new(),
            bytes: 0,
            next_seq: 0,
            dropped: 0,
        };
        let line = "q".repeat(LINE_BYTES.to_usize() * 2);
        let n = QUEUE_BYTES.to_usize() / LINE_BYTES.to_usize() + 50;
        let mut slowest = std::time::Duration::ZERO;
        for i in 0..n {
            let started = std::time::Instant::now();
            q.push_rec(Source::Init, Level::Info, format!("{i:06}{line}"), 1, 1);
            slowest = slowest.max(started.elapsed());
        }
        let each = LINE_BYTES.to_usize() + " [cut]".len() + 64;
        let fits = QUEUE_BYTES.to_usize() / each;
        assert_eq!(q.next_seq, n as u64, "every line numbered");
        assert_eq!(q.recs.len(), fits);
        assert_eq!(q.dropped, (n - fits) as u64, "each dropped line counted");
        assert_eq!(q.bytes, fits * each);
        assert!(q.bytes <= QUEUE_BYTES.to_usize());
        assert_eq!(
            q.recs.front().map(|r| r.seq),
            Some((n - fits + 1) as u64),
            "the oldest went"
        );
        assert_eq!(q.recs.back().map(|r| r.seq), Some(n as u64));
        assert!(
            q.recs
                .iter()
                .all(|r| r.message.len() == LINE_BYTES.to_usize() + 6),
            "a line is cut"
        );
        assert!(
            slowest < std::time::Duration::from_millis(50),
            "a push waited {slowest:?}"
        );
    }

    #[test]
    fn a_full_queue_drops_its_oldest_lines_and_counts_them_and_push_never_waits() {
        let (lines_before, dropped_before) = counters();
        let line = "q".repeat(LINE_BYTES.to_usize() * 2);
        for _ in 0..(QUEUE_BYTES.to_usize() / LINE_BYTES.to_usize() + 50) {
            push(Source::Init, Level::Info, line.clone(), Some(1));
        }
        let (lines, dropped) = counters();
        assert!(
            lines - lines_before >= (QUEUE_BYTES.to_usize() / LINE_BYTES.to_usize() + 50) as u64
        );
        assert!(
            dropped > dropped_before,
            "nothing was dropped from a full queue"
        );
        let q = queue();
        assert!(q.bytes <= QUEUE_BYTES.to_usize());
        assert!(
            q.recs
                .iter()
                .all(|r| r.message.len() <= LINE_BYTES.to_usize() + 8),
            "a line is cut"
        );
    }
}

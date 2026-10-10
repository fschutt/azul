//! The durable log ring (REVIEW-INIT-2026-10.md I6, "The logs as soon as possible"): the kernel's
//! lines (`/dev/kmsg`), init's own and s3d's stdout and stderr, from the moment `/dev/kmsg` is
//! readable, kept on disk across reboots so `azinit logship` can ship them to Turso, a crashed
//! boot's included.
//!
//! - Callers never block: [`push`] puts a record into a RAM queue (at most [`QUEUE_BYTES`]; when it
//!   is full the oldest record goes and is counted) under a short lock and returns.
//! - One writer thread moves the queue into segment files of NDJSON ([`Record::to_json`]), first
//!   under `/run/azlin/log/<boot>/` (tmpfs, [`TMP_BYTES`]), and after [`attach`] under
//!   `<data disk>/.azlin-log/<boot>/` ([`DISK_BYTES`] for every boot together), copying the tmpfs
//!   segments there first. A segment is at most [`SEGMENT_BYTES`] and named by its first line's
//!   number; when a ring is over its cap the oldest segment goes (lines not shipped yet are counted
//!   as dropped). The writer syncs every 2 s and after a warning or an error. A disk that hangs
//!   stalls only the writer; a disk that fails sends the ring back to tmpfs.
//! - Before a data disk is unmounted, [`detach`] moves the ring off it.
//! - Next to the segments the writer keeps `boot.json`, the boot status (`status.rs`).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::util::safe_fs;

/// The tmpfs ring, before a data disk is there (and when none is).
pub const TMP_ROOT: &str = "/run/azlin/log";
/// The ring's directory on a data disk (under its mount point).
pub const DISK_DIR: &str = ".azlin-log";
/// What logship says it shipped (`<boot> <seq>`), in its own directory.
pub const SHIPPED_FILE: &str = "/run/azlin/logship/shipped";
pub const QUEUE_BYTES: usize = 1 << 20;
pub const TMP_BYTES: u64 = 4 << 20;
pub const DISK_BYTES: u64 = 64 << 20;
pub const SEGMENT_BYTES: u64 = 1 << 20;
/// A longer line is cut (and says so).
pub const LINE_BYTES: usize = 4096;
/// The status file in a boot's directory.
pub const STATUS_FILE: &str = "boot.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Error => "error",
            Level::Warn => "warn",
            Level::Info => "info",
            Level::Debug => "debug",
        }
    }
    pub fn parse(s: &str) -> Option<Level> {
        match s {
            "error" => Some(Level::Error),
            "warn" => Some(Level::Warn),
            "info" => Some(Level::Info),
            "debug" => Some(Level::Debug),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Kernel,
    Init,
    S3d,
    Logship,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Kernel => "kernel",
            Source::Init => "init",
            Source::S3d => "s3d",
            Source::Logship => "logship",
        }
    }
    pub fn parse(s: &str) -> Option<Source> {
        match s {
            "kernel" => Some(Source::Kernel),
            "init" => Some(Source::Init),
            "s3d" => Some(Source::S3d),
            "logship" => Some(Source::Logship),
            _ => None,
        }
    }
}

/// One line of the ring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// 1, 2, ... within the boot (the boot key, see `mod.rs`).
    pub seq: u64,
    /// The wall clock in milliseconds (before SNTP: the RTC's).
    pub at_ms: i64,
    /// Microseconds since the kernel started (the kernel's own stamp for its lines).
    pub boot_us: u64,
    pub source: Source,
    pub level: Level,
    pub message: String,
}

impl Record {
    /// `{"s":seq,"t":at_ms,"k":boot_us,"src":"...","l":"...","m":"..."}` (the `node_logs` format).
    pub fn to_json(&self) -> String {
        String::new()
    }

    pub fn from_json(line: &str) -> Option<Record> {
        let _ = line;
        None
    }
}

/// A ring directory: `<root>/<order>-<boot>/<first seq>.ndjson` and `boot.json`.
pub struct Store {
    root: PathBuf,
    dir: PathBuf,
    cap: u64,
    segment: Option<(std::fs::File, PathBuf, u64)>,
}

impl Store {
    /// The ring under `root` for `boot` (a directory made for it, or the one it had), at most `cap`
    /// bytes of segments for every boot together.
    pub fn open(root: &Path, boot: &str, cap: u64) -> std::io::Result<Store> {
        let dir = root.join(boot);
        Ok(Store {
            root: root.to_path_buf(),
            dir,
            cap,
            segment: None,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Appends `recs`; returns how many lines not shipped yet the cap pushed out.
    pub fn append(&mut self, recs: &[Record], shipped: Option<u64>) -> std::io::Result<u64> {
        let _ = (recs, shipped, &self.root, self.cap, &self.segment);
        Ok(0)
    }

    pub fn sync(&mut self) -> std::io::Result<()> {
        Ok(())
    }

    /// Takes the segments of `other` (the same boot's tmpfs ring) into this one and removes them there.
    pub fn import(&mut self, other: &Path) -> std::io::Result<u64> {
        let _ = other;
        Ok(0)
    }

    pub fn write_status(&self, json: &str) -> std::io::Result<()> {
        safe_fs::write_atomic(&self.dir.join(STATUS_FILE), json.as_bytes())
    }
}

/// Every record in `dir`'s segments, in order (logship and the tests).
pub fn read_dir_records(dir: &Path) -> Vec<Record> {
    let _ = dir;
    Vec::new()
}

/// The boot directories under `root`, oldest first.
pub fn boot_dirs(root: &Path) -> Vec<PathBuf> {
    let _ = root;
    Vec::new()
}

// ---- the queue and the writer ---------------------------------------------------------------------

struct Queue {
    recs: VecDeque<Record>,
    bytes: usize,
    next_seq: u64,
    lines: u64,
    dropped: u64,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue {
    recs: VecDeque::new(),
    bytes: 0,
    next_seq: 0,
    lines: 0,
    dropped: 0,
});
static WAKE: Condvar = Condvar::new();

fn queue() -> std::sync::MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(|p| p.into_inner())
}

/// A record's share of [`QUEUE_BYTES`].
fn cost(r: &Record) -> usize {
    r.message.len() + 64
}

/// Puts a line into the ring; never blocks on I/O. `message` is scrubbed already (`log.rs`).
pub fn push(source: Source, level: Level, message: String, boot_us: Option<u64>) {
    let at_ms = wall_ms();
    let boot_us = boot_us.unwrap_or_else(super::sys::boottime_us);
    let mut message = message;
    if message.len() > LINE_BYTES {
        let mut cut = LINE_BYTES;
        while !message.is_char_boundary(cut) {
            cut -= 1;
        }
        message.truncate(cut);
        message.push_str(" [cut]");
    }
    let mut q = queue();
    q.next_seq += 1;
    q.lines += 1;
    let rec = Record {
        seq: q.next_seq,
        at_ms,
        boot_us,
        source,
        level,
        message,
    };
    let size = cost(&rec);
    while q.bytes + size > QUEUE_BYTES {
        let Some(old) = q.recs.pop_front() else {
            break;
        };
        q.bytes = q.bytes.saturating_sub(cost(&old));
        q.dropped += 1;
    }
    q.bytes += size;
    q.recs.push_back(rec);
    drop(q);
    WAKE.notify_one();
}

/// The last line number given out, the lines so far and the ones the queue dropped.
pub fn counters() -> (u64, u64, u64) {
    let q = queue();
    (q.next_seq, q.lines, q.dropped)
}

fn wall_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

enum Cmd {
    Attach(PathBuf),
    Detach(PathBuf, mpsc::Sender<()>),
    Sync(mpsc::Sender<()>),
}

static CMDS: OnceLock<mpsc::Sender<Cmd>> = OnceLock::new();
/// The directory the writer writes to now (the panic hook writes there, `mod.rs`).
static CURRENT_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The directory of this boot's ring right now, if the lock is free (the panic hook must not wait).
pub fn current_dir() -> Option<PathBuf> {
    CURRENT_DIR.try_lock().ok().and_then(|g| g.clone())
}

fn send(cmd: Cmd) -> bool {
    CMDS.get().is_some_and(|tx| tx.send(cmd).is_ok())
}

/// The ring moves onto the data disk mounted at `mount_point` (tmpfs segments copied there first).
pub fn attach(mount_point: &str) {
    if !send(Cmd::Attach(PathBuf::from(mount_point))) {
        crate::initwarn!("log ring: no writer to move onto {mount_point}");
    }
}

/// Before `mount_point` is unmounted: the ring leaves it (waits at most 5 s).
pub fn detach(mount_point: &str) {
    let (tx, rx) = mpsc::channel();
    if send(Cmd::Detach(PathBuf::from(mount_point), tx))
        && rx.recv_timeout(Duration::from_secs(5)).is_err()
    {
        crate::initwarn!("log ring: the writer did not leave {mount_point} within 5 s");
    }
}

/// Everything pushed so far on disk and synced (waits at most 2 s).
pub fn sync() {
    let (tx, rx) = mpsc::channel();
    if send(Cmd::Sync(tx)) {
        let _ = rx.recv_timeout(Duration::from_secs(2)); // late: the writer is stuck on a disk
    }
}

/// Starts the writer for boot `boot` (the boot key).
pub fn start(boot: String) {
    let _ = (boot, Instant::now(), &CURRENT_DIR);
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
        let mut store = Store::open(d.path(), "boot-a", 3 * SEGMENT_BYTES).unwrap();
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
        assert!(total <= 3 * SEGMENT_BYTES + 8192, "{total} bytes kept");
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
        let mut store = Store::open(d.path(), "boot-a", 2 * SEGMENT_BYTES).unwrap();
        let big = "y".repeat(4000);
        let recs: Vec<Record> = (1..=1000).map(|i| rec(i, Level::Info, &big)).collect();
        let lost = store.append(&recs, Some(10)).unwrap();
        assert!(
            lost > 0,
            "lines past what was shipped were dropped uncounted"
        );
        let mut store = Store::open(d.path(), "boot-b", 2 * SEGMENT_BYTES).unwrap();
        let recs: Vec<Record> = (1..=1000).map(|i| rec(i, Level::Info, &big)).collect();
        assert_eq!(store.append(&recs, Some(1000)).unwrap(), 0, "all shipped");
    }

    #[test]
    fn older_boots_go_first_and_boot_directories_keep_their_order() {
        let d = tempfile::tempdir().unwrap();
        let big = "z".repeat(4000);
        for boot in ["first", "second", "third"] {
            let mut s = Store::open(d.path(), boot, 2 * SEGMENT_BYTES).unwrap();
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
        let again = Store::open(d.path(), "third", 2 * SEGMENT_BYTES).unwrap();
        assert_eq!(again.dir(), dirs.last().unwrap().as_path());
    }

    #[test]
    fn attaching_a_disk_takes_the_tmpfs_lines_along() {
        let tmp = tempfile::tempdir().unwrap();
        let disk = tempfile::tempdir().unwrap();
        let mut t = Store::open(tmp.path(), "boot-a", TMP_BYTES).unwrap();
        t.append(
            &[rec(1, Level::Info, "kernel"), rec(2, Level::Warn, "early")],
            None,
        )
        .unwrap();
        t.sync().unwrap();
        let mut on_disk = Store::open(disk.path(), "boot-a", DISK_BYTES).unwrap();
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

    #[test]
    fn a_full_queue_drops_its_oldest_lines_and_counts_them_and_push_never_waits() {
        let (_, lines_before, dropped_before) = counters();
        let line = "q".repeat(LINE_BYTES * 2);
        for _ in 0..(QUEUE_BYTES / LINE_BYTES + 50) {
            push(Source::Init, Level::Info, line.clone(), Some(1));
        }
        let (_, lines, dropped) = counters();
        assert!(lines - lines_before >= (QUEUE_BYTES / LINE_BYTES + 50) as u64);
        assert!(
            dropped > dropped_before,
            "nothing was dropped from a full queue"
        );
        let q = queue();
        assert!(q.bytes <= QUEUE_BYTES);
        assert!(
            q.recs.iter().all(|r| r.message.len() <= LINE_BYTES + 8),
            "a line is cut"
        );
    }
}

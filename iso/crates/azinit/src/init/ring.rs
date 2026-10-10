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
use std::io::Write;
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
        serde_json::json!({
            "s": self.seq,
            "t": self.at_ms,
            "k": self.boot_us,
            "src": self.source.as_str(),
            "l": self.level.as_str(),
            "m": self.message,
        })
        .to_string()
    }

    pub fn from_json(line: &str) -> Option<Record> {
        let v: serde_json::Value = serde_json::from_str(line).ok()?;
        Some(Record {
            seq: v.get("s")?.as_u64()?,
            at_ms: v.get("t")?.as_i64()?,
            boot_us: v.get("k")?.as_u64()?,
            source: Source::parse(v.get("src")?.as_str()?)?,
            level: Level::parse(v.get("l")?.as_str()?)?,
            message: v.get("m")?.as_str()?.to_string(),
        })
    }
}

/// A ring directory: `<root>/<order>-<boot>/<first seq>.ndjson` and `boot.json`. `<order>` counts
/// the boots this root has seen, so the oldest boot sorts first whatever the clock said then.
pub struct Store {
    root: PathBuf,
    dir: PathBuf,
    cap: u64,
    /// The open segment, its path and its length.
    segment: Option<(std::fs::File, PathBuf, u64)>,
}

/// The order number of a boot directory (`00000012-<boot>`).
pub fn order_of(dir: &Path) -> Option<u64> {
    let name = dir.file_name()?.to_str()?;
    let (order, _) = name.split_once('-')?;
    (order.len() == 8).then(|| order.parse().ok()).flatten()
}

pub fn boot_of(dir: &Path) -> Option<&str> {
    let name = dir.file_name()?.to_str()?;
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

/// Fails unless `p` is a directory itself (not a symlink to one): a data disk's root is s3d's, so
/// what init writes under it is checked before each new segment.
fn real_dir(p: &Path) -> std::io::Result<()> {
    if std::fs::symlink_metadata(p)?.is_dir() {
        Ok(())
    } else {
        Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{}: not a directory", p.display()),
        ))
    }
}

impl Store {
    /// The ring under `root` for `boot` (a directory made for it, or the one it had), at most `cap`
    /// bytes of segments for every boot together.
    pub fn open(root: &Path, boot: &str, cap: u64) -> std::io::Result<Store> {
        std::fs::create_dir_all(root)?;
        real_dir(root)?;
        let dirs = boot_dirs(root);
        let dir = match dirs.iter().find(|d| boot_of(d) == Some(boot)) {
            Some(d) => d.clone(),
            None => {
                let order = dirs
                    .iter()
                    .filter_map(|d| order_of(d.as_path()))
                    .max()
                    .unwrap_or(0)
                    + 1;
                let d = root.join(format!("{order:08}-{boot}"));
                std::fs::create_dir_all(&d)?;
                d
            }
        };
        real_dir(&dir)?;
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

    /// Opens a new segment for lines from `first_seq` on (syncing the one before).
    fn rotate(&mut self, first_seq: u64) -> std::io::Result<()> {
        if let Some((f, _, _)) = self.segment.take() {
            f.sync_data()?;
        }
        real_dir(&self.root)?;
        real_dir(&self.dir)?;
        let path = self.dir.join(format!("{first_seq:012}.ndjson"));
        let f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        let len = f.metadata()?.len();
        self.segment = Some((f, path, len));
        Ok(())
    }

    /// Appends `recs`; returns how many lines the cap pushed out before logship shipped them
    /// (`shipped`: the last line of this boot logship has; `None`: nothing yet).
    pub fn append(&mut self, recs: &[Record], shipped: Option<u64>) -> std::io::Result<u64> {
        let mut buf = String::new();
        for r in recs {
            let full = self
                .segment
                .as_ref()
                .is_none_or(|(_, _, len)| *len >= SEGMENT_BYTES);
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
        let all: Vec<(PathBuf, u64, PathBuf, u64)> = boot_dirs(&self.root)
            .into_iter()
            .flat_map(|d| {
                segments(&d)
                    .into_iter()
                    .map(move |(first, p, len)| (d.clone(), first, p, len))
            })
            .collect();
        let mut total: u64 = all.iter().map(|s| s.3).sum();
        let mut lost = 0u64;
        let mut left_empty = Vec::new();
        for (k, (dir, first, path, len)) in all.iter().enumerate() {
            if total <= self.cap {
                break;
            }
            if open.as_ref() == Some(path) {
                continue;
            }
            if *dir == self.dir {
                // this boot's lines first..next-1; the ones after `shipped` were never shipped
                if let Some(next) = all.get(k + 1).filter(|n| n.0 == *dir).map(|n| n.1) {
                    let last = next.saturating_sub(1);
                    let done = shipped.unwrap_or(0).max(first.saturating_sub(1));
                    lost += last.saturating_sub(done);
                }
            } else {
                left_empty.push(dir.clone());
            }
            std::fs::remove_file(path)?;
            total = total.saturating_sub(*len);
        }
        for dir in left_empty {
            if segments(&dir).is_empty() {
                // its boot.json goes with it; one that cannot go keeps a few bytes
                let _ = std::fs::remove_dir_all(&dir);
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
            let Some(name) = path.file_name() else {
                continue;
            };
            std::fs::copy(&path, self.dir.join(name))?;
            std::fs::remove_file(&path)?;
            moved += 1;
        }
        let status = other.join(STATUS_FILE);
        if status.exists() {
            std::fs::copy(&status, self.dir.join(STATUS_FILE))?;
            std::fs::remove_file(&status)?;
        }
        Ok(moved)
    }

    pub fn write_status(&self, json: &str) -> std::io::Result<()> {
        real_dir(&self.dir)?;
        safe_fs::write_atomic(&self.dir.join(STATUS_FILE), json.as_bytes())
    }
}

/// The biggest segment a reader takes (a segment is cut at [`SEGMENT_BYTES`] plus one line).
const READ_CAP: u64 = SEGMENT_BYTES + 2 * LINE_BYTES as u64 + 4096;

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

/// What the queue holds now (the tests look into it; nothing drains it there).
#[cfg(test)]
pub fn queued() -> Vec<(Source, Level, String)> {
    queue()
        .recs
        .iter()
        .map(|r| (r.source, r.level, r.message.clone()))
        .collect()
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
        crate::initwarn!("log ring: no writer thread ({e}): lines stay in RAM only");
    }
}

/// What logship says it has of `boot`: the file holds `<boot> <seq>`.
fn shipped_of(boot: &str) -> Option<u64> {
    let text = safe_fs::read_regular_string(Path::new(SHIPPED_FILE), 256).ok()?;
    let (b, seq) = text.trim().split_once(' ')?;
    (b == boot).then(|| seq.parse().ok()).flatten()
}

struct Writer {
    boot: String,
    tmp: Option<Store>,
    /// The data disk's mount point and its ring.
    disk: Option<(PathBuf, Store)>,
    last_sync: Instant,
    unsynced: bool,
    last_status: Instant,
    /// Lines lost after the queue: pushed out unshipped, or not writable anywhere.
    lost: u64,
    warned: bool,
}

impl Writer {
    fn new(boot: String) -> Writer {
        let tmp = match Store::open(Path::new(TMP_ROOT), &boot, TMP_BYTES) {
            Ok(s) => Some(s),
            Err(e) => {
                crate::initwarn!("log ring: {TMP_ROOT}: {e}: lines stay in RAM only");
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
        if batch.is_empty() {
            if self.unsynced && self.last_sync.elapsed() >= Duration::from_secs(2) {
                self.sync();
            }
            return;
        }
        let shipped = shipped_of(&self.boot);
        let result = match self.active() {
            Some(s) => s.append(batch, shipped),
            None => Err(std::io::Error::other("no ring directory")),
        };
        match result {
            Ok(lost) => {
                self.lost += lost;
                self.unsynced = true;
                self.warned = false;
            }
            Err(e) => {
                if let Some((mount, _)) = self.disk.take() {
                    crate::initwarn!("log ring: {}: {e}; back to {TMP_ROOT}", mount.display());
                    set_current(self.tmp.as_ref().map(|s| s.dir().to_path_buf()));
                    let again = match self.tmp.as_mut() {
                        Some(t) => t.append(batch, shipped),
                        None => Err(e),
                    };
                    if again.is_err() {
                        self.lost += batch.len() as u64;
                    }
                } else {
                    self.lost += batch.len() as u64;
                    if !self.warned {
                        crate::initwarn!("log ring: {e}: lines are lost");
                        self.warned = true;
                    }
                }
            }
        }
        let urgent = batch.iter().any(|r| r.level <= Level::Warn);
        if urgent || self.last_sync.elapsed() >= Duration::from_secs(2) {
            self.sync();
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
        let (_, lines, dropped) = counters();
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
                match Store::open(&mount.join(DISK_DIR), &self.boot, DISK_BYTES) {
                    Ok(mut disk) => {
                        if let Some(t) = self.tmp.as_mut() {
                            // the tmpfs segment is complete on its own: what is left moves now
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
                        self.disk = Some((mount, disk));
                        self.maybe_status(true);
                    }
                    Err(e) => crate::initwarn!(
                        "log ring: {}: {e}; staying on {TMP_ROOT}",
                        mount.display()
                    ),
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

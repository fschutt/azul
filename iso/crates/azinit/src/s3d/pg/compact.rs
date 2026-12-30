//! Maintenance compaction: a disk leaves service for a while, its volumes are rewritten at full
//! speed, and it comes back. The disk is not lost or broken, only away: no repair delay starts
//! for it, its groups are read from their other shards (any 4) and their new shards go to
//! substitutes, which move home when it is back.
//!
//! The job rewrites the disk's sealed volumes in windows, oldest first. A window is the oldest
//! volumes whose live shards fit the free space. Its live shards are copied into new
//! preallocated volumes in group order (and in their old order within a group, so a large file's
//! chunks of one group lie together again), each one's BLAKE3 and block hashes checked as it is
//! read: a deep scrub for free. Then one index transaction moves the rows, and only after it the
//! old files are deleted. Because a window is always the oldest volumes left, a tombstone in it
//! only ever kills shards in it or in volumes already gone, so tombstones never need copying.
//!
//! Safety: one disk per placement-group set at a time and only while every group is whole
//! ([`azlin_proto::pghealth::may_start_maintenance`]), started by the operator or at night when
//! users are idle, aborted at once (the disk comes back as it was) when another disk fails, and
//! resumable: the job keeps its place in `compact.json` in the disk's shard directory.

use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use azlin_proto::needle::{
    block_hashes, shard_needle_size, shard_payload_at, shard_table_len, ShardHeader,
    SHARD_HEADER_LEN,
};
use azlin_proto::pghealth::{may_start_maintenance, CompactProgress};
use azlin_proto::placement::liveness::{self, Liveness, Subject};
use azlin_proto::placement::map::DcId;
use azlin_proto::placement::{ClusterMap, DiskId, Placer, ServerId};
use azlin_proto::shard::ShardKey;
use azlin_proto::units::{NodeClock, Secs, UnixSecs};
use http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::overlay::MAINTENANCE_SECS;
use super::{my_server, PgEngine, PgHost};
use crate::s3d::map::MayDelete;
use crate::s3d::store::faults::Faults;
use crate::s3d::store::shard::index::{Index, IndexConfig, Moved, VolumeRow};
use crate::s3d::store::shard::volume::{
    advise, names, open_read, read_checked, scan, settle_unread, volume_numbers, volume_path,
    Doubt, Flaw, Hint, Patience, Repeated, Volume, TAKE_OUT_MAX,
};
use crate::s3d::store::shard::{AskDelete, DiskSpec, ShardConfig, ShardStore, INDEX_COPY};
use crate::s3d::Node;
use crate::util::exclusive::{Exclusive, Running};
use crate::util::ioclass::IoClass;
use crate::util::now;

/// Where a disk's compaction keeps its place, in its shard directory.
pub const COMPACT_FILE: &str = "compact.json";
/// The most live bytes one window moves.
const WINDOW_BYTES: u64 = 64 << 30;
/// The most shards one window moves (each costs a few hundred bytes of memory).
const WINDOW_SHARDS: usize = 200_000;
/// How long the job waits for requests that still hold the disk when it is taken out.
const CLOSE_WAIT: Duration = Duration::from_secs(600);
/// How often a running job renews the disk's maintenance flag and looks for failed disks.
const WATCH: Duration = Duration::from_secs(5);

/// What a running compaction's watch aborts on (R25): the other disks of the compacted disk's
/// groups, and the servers and datacenters they are on. The metadata group commits a powered-off
/// server as `Server` and a datacenter cut off as `Dc`, not as each of their disks (at stage 1'
/// neither is ever "out"): a watch that matched only `Disk` let the job run on while those groups
/// were at 3 of 6 (TESTREVIEW27, review27/pg.rs:268).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Partners {
    pub disks: BTreeSet<DiskId>,
    /// The servers of `disks` but this one (its own disks are watched as the store sees them).
    pub servers: BTreeSet<ServerId>,
    /// The datacenters of `servers`.
    pub dcs: BTreeSet<DcId>,
}

impl Partners {
    /// `disks` (the other disks of the compacted disk's groups) with their servers but `me`, and
    /// those servers' datacenters, under `map`.
    pub fn of(map: &ClusterMap, me: ServerId, disks: BTreeSet<DiskId>) -> Partners {
        let servers: BTreeSet<ServerId> = map
            .disks
            .iter()
            .filter(|d| disks.contains(&d.id) && d.server != me)
            .map(|d| d.server)
            .collect();
        let dcs = map
            .servers
            .iter()
            .filter(|s| servers.contains(&s.id))
            .map(|s| s.dc)
            .collect();
        Partners {
            disks,
            servers,
            dcs,
        }
    }

    /// The first subject of `entries` that is one of these partners and not up.
    pub fn down<'a>(
        &self,
        entries: impl IntoIterator<Item = &'a (Subject, Liveness)>,
    ) -> Option<Subject> {
        entries.into_iter().find_map(|(s, l)| {
            let ours = match s {
                Subject::Disk(d) => self.disks.contains(d),
                Subject::Server(n) => self.servers.contains(n),
                Subject::Dc(dc) => self.dcs.contains(dc),
            };
            (ours && !matches!(l, Liveness::Up)).then_some(*s)
        })
    }
}

/// The disks of every subject of `entries` that is not up under `map`: a disk itself, every disk
/// of a server, every disk of a datacenter's servers.
pub fn not_up_disks<'a>(
    map: &ClusterMap,
    entries: impl IntoIterator<Item = &'a (Subject, Liveness)>,
) -> BTreeSet<DiskId> {
    let mut out = BTreeSet::new();
    for (s, l) in entries {
        if matches!(l, Liveness::Up) {
            continue;
        }
        match s {
            Subject::Disk(d) => {
                out.insert(*d);
            }
            Subject::Server(n) => {
                out.extend(map.disks.iter().filter(|d| d.server == *n).map(|d| d.id));
            }
            Subject::Dc(dc) => {
                let servers: BTreeSet<ServerId> = map
                    .servers
                    .iter()
                    .filter(|x| x.dc == *dc)
                    .map(|x| x.id)
                    .collect();
                out.extend(
                    map.disks
                        .iter()
                        .filter(|d| servers.contains(&d.server))
                        .map(|d| d.id),
                );
            }
        }
    }
    out
}

/// A job's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    Running,
    Done,
    Aborted,
    Failed,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Running => "running",
            Status::Done => "done",
            Status::Aborted => "aborted",
            Status::Failed => "failed",
        }
    }
}

/// The window being rewritten.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Window {
    /// The old volumes it empties: every volume from `lo` to `hi`.
    pub lo: u32,
    pub hi: u32,
    /// The new volumes made for it so far.
    pub fresh: Vec<u32>,
    /// The index points at the new copies: the old files may go.
    pub relocated: bool,
}

/// A job's place, as kept in [`COMPACT_FILE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobFile {
    pub v: u32,
    pub started_at: i64,
    pub status: Status,
    /// Every sealed volume up to this number is rewritten; later ones were written during or
    /// after the job and are left alone.
    pub stop_at: u32,
    /// Live bytes of those volumes when the job started, and moved so far.
    pub bytes_total: u64,
    pub bytes_done: u64,
    /// Shards checked while copied, and the ones whose bytes failed or that the disk would not hand
    /// over in any look (taken out to be rebuilt).
    pub verified: u64,
    pub bad: u64,
    pub window: Option<Window>,
    pub ended_at: Option<i64>,
    /// Why it failed or was aborted.
    pub why: Option<String>,
    /// How many nights in a row a window of this disk was given up for more shards failing their checks or
    /// unread than one window may take out (X-DELTA-NODE6-4): carried from job to job, ended by a finished one. The
    /// second night is paged (a `disk_attention` event).
    #[serde(default)]
    pub abandoned: u32,
}

/// A running job as the engine sees it.
pub struct Job {
    pub started_at: i64,
    pub bytes_total: AtomicU64,
    pub bytes_done: AtomicU64,
    /// Set to stop the job; the disk comes back as it was.
    pub abort: AtomicBool,
    pub status: Mutex<(Status, Option<String>)>,
    /// The shards the windows committed so far took out of the disk's index: bytes that failed their
    /// checks and shards the disk would not hand over in any look. What the scrub's loop tells the
    /// disk's weekly count of bad needles when the job ends (X-NODE3-L-2).
    pub taken_out: AtomicU64,
    /// The shards of a window given up over the take-out cap that failed their checks or would not read when it was
    /// given up: they were not taken out, but a controller that corrupts what it hands over is what the disk's weekly
    /// count of bad needles is for. Told with [`Job::taken_out`] when the job ends (X-DELTA-NODE6-4).
    pub failed_checks: AtomicU64,
    /// A window was given up over the take-out cap: the job's file counts the night ([`JobFile::abandoned`]).
    pub over_cap: AtomicBool,
}

impl Job {
    pub fn progress(&self) -> CompactProgress {
        let total = self.bytes_total.load(Ordering::Relaxed);
        let done = self.bytes_done.load(Ordering::Relaxed);
        let permille = if total == 0 {
            0
        } else {
            u32::try_from((u128::from(done) * 1000 / u128::from(total)).min(1000)).unwrap_or(1000)
        };
        let (status, why) = self
            .status
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let mut s = status.as_str().to_string();
        if self.abort.load(Ordering::Relaxed) && status == Status::Running {
            s = "aborting".into();
        }
        if let Some(w) = why {
            s = format!("{s}: {w}");
        }
        CompactProgress {
            permille,
            started_at: self.started_at,
            status: s,
        }
    }

    fn set(&self, status: Status, why: Option<String>) {
        *self.status.lock().unwrap_or_else(|p| p.into_inner()) = (status, why);
    }
}

/// What [`PgEngine::resume_compactions`] did with the jobs a restart interrupted.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Resumed {
    /// Going on now.
    pub launched: Vec<(DiskId, Partners)>,
    /// Waiting for the gate, and why.
    pub waiting: Vec<(DiskId, String)>,
    /// Job files that do not read: no job starts on those disks until an operator looks.
    pub damaged: Vec<(DiskId, String)>,
}

/// The node's compactions: at most one runs at a time.
#[derive(Default)]
pub struct Jobs {
    jobs: Mutex<HashMap<DiskId, Arc<Job>>>,
    /// The one compaction a node runs, held by the disk it is for from before a start's slow
    /// checks until its job ends ([`Jobs::reserve`]; ARCH28 RF25, REVIEW28 B6-3). Without it the
    /// check ("none runs") and the insert of the job were separated by the gate's work (up to
    /// seconds on a big map), a job's watch took the flag only when its task started, and two
    /// starts at once both passed: two disks detached at once, or on one disk two jobs over one
    /// window, the loser's cleanup attaching the disk under the winner's copy. The guard is the
    /// job task's, so a job that panics gives the place back (a status left `Running` held every
    /// later start off for good).
    one: Exclusive<(), DiskId>,
}

impl Jobs {
    pub fn get(&self, disk: DiskId) -> Option<Arc<Job>> {
        self.jobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&disk)
            .cloned()
    }

    /// The disk whose compaction runs or is about to start.
    fn running(&self) -> Option<DiskId> {
        self.one.holder(&())
    }

    /// Takes the one place for `disk`, or names the disk that has it. The check and the take are
    /// one step under one lock; the guard ends the run when it is dropped, on every way out of a
    /// start (an error, a panic) and at the end of the job, to which a launch hands it.
    fn reserve(&self, disk: DiskId) -> Result<Running<(), DiskId>, String> {
        self.one
            .begin((), disk)
            .map_err(|held| format!("disk {} is being compacted; one disk at a time", held.who))
    }
}

fn job_path(shard_dir: &Path) -> PathBuf {
    shard_dir.join(COMPACT_FILE)
}

/// The job file of `shard_dir`: none when there is none; an error when it is there and does not
/// read. A damaged file is never taken for none: a new job over an interrupted window would forget
/// its half-written volumes (test review 3).
fn load(shard_dir: &Path) -> Result<Option<JobFile>, String> {
    let path = job_path(shard_dir);
    match crate::util::safe_fs::read_regular(&path, 1 << 20) {
        Ok(b) => serde_json::from_slice(&b)
            .map(Some)
            .map_err(|e| format!("{}: does not decode: {e}", path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn save(shard_dir: &Path, f: &JobFile) -> io::Result<()> {
    let b = serde_json::to_vec(f).map_err(io::Error::other)?;
    crate::util::durable::DurableFile::new(job_path(shard_dir)).replace(&b)
}

/// One live shard of a window.
#[derive(Debug, Clone, Copy)]
struct Item {
    key: ShardKey,
    blake3: [u8; 32],
    len: u32,
    volume: u32,
    offset: u64,
}

/// Free bytes on the file system of `dir`.
fn free_bytes(dir: &Path) -> u64 {
    let (used, total) = crate::s3d::store::fs_usage(dir);
    total.saturating_sub(used)
}

/// Replaces the disk's index copy (`index.copy.db`, what a broken index is restored from) with
/// `ix` as it is now: synced, then renamed into place, then the directory synced.
fn refresh_index_copy(ix: &Index, shard_dir: &Path) -> io::Result<()> {
    let to = shard_dir.join(INDEX_COPY);
    let tmp = shard_dir.join(format!("{INDEX_COPY}.new"));
    match std::fs::remove_file(&tmp) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    ix.copy_to(&tmp)?;
    File::open(&tmp)?.sync_all()?;
    crate::util::durable::rename_synced(&tmp, &to)
}

/// Deletes volume files and syncs their directory; a file already gone is fine.
fn remove_volumes(shard_dir: &Path, numbers: impl IntoIterator<Item = u32>) -> io::Result<()> {
    for n in numbers {
        match std::fs::remove_file(volume_path(shard_dir, n)) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    File::open(shard_dir)?.sync_all()
}

/// What the blocking part of a job needs.
pub struct Work {
    pub disk: DiskId,
    pub shard_dir: PathBuf,
    pub index_path: PathBuf,
    pub cfg: ShardConfig,
    pub job: Arc<Job>,
    /// The store's fault layer and the disk's label in it: a latency fault on the disk
    /// (`slow_io_ms`, `latency`) slows its compaction as it slows every other I/O of the disk
    /// (REVIEW28 C4-1: the job asked nobody, so no scenario could keep one running long enough to
    /// be aborted).
    pub faults: Arc<Faults>,
    pub label: String,
    /// Asked before old volumes go: while two maps are in dispute they stay ([`AskDelete`]).
    pub ask: AskDelete,
}

/// Why no old volume goes now, if two maps are in dispute. The job stops then, and says so.
fn waits(w: &Work) -> Option<String> {
    match w.ask.now() {
        MayDelete::Yes => None,
        MayDelete::No(dispute) => Some(format!("no old volume is removed now: {dispute}")),
    }
}

/// A disk's latency fault slows its compaction as it slows every other I/O of the disk (the
/// reader, the writer and the burn-in ask the same hook, once per I/O); an abort cuts the wait
/// short. One atomic load when no fault is set.
fn io_pause(w: &Work) {
    let Some(mut left) = w.faults.io_delay(&w.label) else {
        return;
    };
    while !left.is_zero() && !w.job.abort.load(Ordering::Relaxed) {
        let step = left.min(Duration::from_millis(100));
        std::thread::sleep(step);
        left = left.saturating_sub(step);
    }
}

/// Brings a window an interrupted job left behind to an end: before the index commit its new
/// volumes go (unless writes after a restart put live shards in them: those stay as normal
/// volumes); after it the old volumes go.
fn settle(w: &Work, ix: &mut Index, f: &mut JobFile) -> io::Result<()> {
    let Some(win) = f.window.take() else {
        return Ok(());
    };
    if win.relocated {
        if let Some(why) = waits(w) {
            // the index points at the copies already, so the old volumes hold nothing that is read;
            // a later job finds them without a live shard and removes them
            return Err(io::Error::other(why));
        }
        remove_volumes(&w.shard_dir, win.lo..=win.hi)?;
        let left = ix.forget_volumes(win.lo, win.hi)?;
        if left > 0 {
            crate::event!(
                log::Level::Warn,
                "compaction",
                "disk {}: {left} live rows pointed into removed volumes; they read as missing and are rebuilt",
                w.disk
            );
        }
        // the copy taken before the old files went still names them: once they are gone, it
        // names only what the disk holds (R02; a crash in between leaves a copy whose missing
        // volumes the index forgets when it opens)
        refresh_index_copy(ix, &w.shard_dir)?;
    } else {
        let rows: HashMap<u32, VolumeRow> = ix.volumes()?.into_iter().map(|v| (v.id, v)).collect();
        for n in win.fresh {
            if rows.get(&n).is_some_and(|r| r.live > 0) {
                continue;
            }
            remove_volumes(&w.shard_dir, [n])?;
            ix.forget_volumes(n, n)?;
        }
    }
    save(&w.shard_dir, f)
}

/// The live shards of `volume`: every needle whose header the index has as the live copy. Rows the
/// scan cannot reach (it stops at a header that does not decode: a broken one, or one read wrong
/// this once) come back separately in `unreached`: they are not bad on that read, the compaction
/// reads each of them whole like every other row, and only a needle that fails its checks from the
/// device too is bad (X-DELTA-NODE2-1).
fn live_items(
    ix: &Index,
    shard_dir: &Path,
    volume: u32,
    items: &mut Vec<Item>,
    unreached: &mut Vec<Item>,
) -> io::Result<()> {
    let path = volume_path(shard_dir, volume);
    let mut found = BTreeSet::new();
    scan(&path, 0, u64::MAX, |n| {
        let h = &n.header;
        if h.is_tombstone() || h.is_void() {
            return Ok(());
        }
        let key = ShardKey {
            pg: h.pg,
            chunk: h.chunk,
            pos: h.pos,
        };
        if let Some(e) = ix.live(&key)? {
            if e.volume == volume && e.offset == n.offset && e.blake3 == h.blake3 {
                found.insert(n.offset);
                items.push(Item {
                    key,
                    blake3: e.blake3,
                    len: e.len,
                    volume,
                    offset: n.offset,
                });
            }
        }
        Ok(())
    })?;
    ix.for_live_in_volume(volume, |e| {
        if !found.contains(&e.offset) {
            unreached.push(Item {
                key: e.key,
                blake3: e.blake3,
                len: e.len,
                volume,
                offset: e.offset,
            });
        }
        true
    })
}

/// How a window names a needle it gives up on: its volume file, its offset, and why.
fn named(shard_dir: &Path, volume: u32, offset: u64, why: &str) -> String {
    format!(
        "{} at offset {offset} ({why})",
        volume_path(shard_dir, volume).display()
    )
}

/// One needle read and checked: its header, its block table and its payload.
type Needle = (ShardHeader, Vec<u8>, Vec<u8>);

/// Reads one needle and checks it: its header, its block table and its payload's hashes, and that
/// it is the shard the row says. `fresh` drops its range from the page cache first, so the bytes
/// come from the device (the second look). A read that fails is [`Flaw::Io`]; bytes that do not
/// check are [`Flaw::Bytes`]: only those are the shard's fault.
fn read_needle(
    files: &mut HashMap<u32, File>,
    shard_dir: &Path,
    it: &Item,
    fresh: bool,
) -> Result<Needle, Flaw> {
    let path = volume_path(shard_dir, it.volume);
    let f = match files.entry(it.volume) {
        std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
        std::collections::hash_map::Entry::Vacant(e) => {
            e.insert(open_read(&path).map_err(Flaw::Io)?)
        }
    };
    let size = shard_needle_size(it.len);
    let mut buf = vec![0u8; usize::try_from(size).map_err(|e| Flaw::Io(io::Error::other(e)))?];
    if fresh {
        advise(f, it.offset, size, Hint::DontNeed);
    }
    read_checked(&path, f, &mut buf, it.offset).map_err(|e| {
        log::warn!(target: "azlin::compaction", "v{:08x}@{}: {e}", it.volume, it.offset);
        Flaw::Io(e)
    })?;
    let h = ShardHeader::decode(&buf).ok_or(Flaw::Bytes("the header does not decode"))?;
    let table_end = SHARD_HEADER_LEN.saturating_add(shard_table_len(h.len) as usize);
    let payload_at = shard_payload_at(h.len) as usize;
    let payload_end = payload_at.saturating_add(h.len as usize);
    let (Some(table), Some(payload)) = (
        buf.get(SHARD_HEADER_LEN..table_end),
        buf.get(payload_at..payload_end),
    ) else {
        return Err(Flaw::Bytes("the needle is shorter than its header says"));
    };
    if !names(&h, &it.key, it.len, &it.blake3) {
        return Err(Flaw::Bytes("the needle is not the shard the row names"));
    }
    if blake3::hash(payload).as_bytes() != &h.blake3 || block_hashes(payload) != table {
        return Err(Flaw::Bytes("the payload does not match its hashes"));
    }
    Ok((h, table.to_vec(), payload.to_vec()))
}

/// Gives up the window being rewritten: its half-written new volumes go and its place is forgotten,
/// so the old volumes stay exactly as they were and nothing of them is deleted. `cur` (the new
/// volume still open) is dropped first.
fn abandon_window(w: &Work, f: &mut JobFile, cur: Option<Volume>) -> Result<(), String> {
    drop(cur);
    let fresh: Vec<u32> = f
        .window
        .as_ref()
        .map(|x| x.fresh.clone())
        .unwrap_or_default();
    remove_volumes(&w.shard_dir, fresh).map_err(|e| e.to_string())?;
    f.window = None;
    save(&w.shard_dir, f).map_err(|e| e.to_string())
}

/// Gives up a window with more shards failing their checks or unread than the cap: the old volumes stay as they were
/// (`abandon_window`), the job tells the disk's weekly count of bad needles how many failed ([`Job::failed_checks`]) and
/// notes the night ([`Job::over_cap`]), and the error names the first file and the one past the cap (X-DELTA-NODE3-2,
/// X-DELTA-NODE5-3, X-DELTA-NODE6-4). `taking` is the number counted when it was given up: the 129th.
#[allow(clippy::too_many_arguments)]
fn over_cap(
    w: &Work,
    f: &mut JobFile,
    cur: Option<Volume>,
    volumes: (u32, u32),
    limit: usize,
    taking: usize,
    bad_at: &[String],
    unread: &[Doubt],
) -> Result<String, String> {
    let (lo, hi) = volumes;
    let names: Vec<String> = bad_at
        .iter()
        .cloned()
        .chain(
            unread
                .iter()
                .map(|d| named(&w.shard_dir, d.volume, d.offset, &d.why)),
        )
        .collect();
    let first = names.first().map_or("", String::as_str);
    let past = names.get(limit).map_or("", String::as_str);
    let why = format!(
        "{taking} shards of the window of volumes {lo}..={hi} fail their checks or cannot be read - more than the {limit} one window may take out - the first {first}, the one past the cap {past}: the window is left as it was and no old volume is deleted"
    );
    w.job
        .failed_checks
        .fetch_add(u64::try_from(taking).unwrap_or(u64::MAX), Ordering::Relaxed);
    w.job.over_cap.store(true, Ordering::Relaxed);
    abandon_window(w, f, cur)?;
    Ok(why)
}

/// The job's blocking part: window after window until every volume up to `stop_at` is
/// rewritten or the job is aborted.
pub fn compact(w: &Work, f: &mut JobFile) -> Result<Status, String> {
    let icfg = IndexConfig { ..w.cfg.index };
    let (mut ix, rebuilt) = Index::open(&w.index_path, icfg).map_err(|e| e.to_string())?;
    if rebuilt {
        return Err("the disk's index is missing; it is rebuilt when the disk is back".into());
    }
    settle(w, &mut ix, f).map_err(|e| format!("finishing the last window: {e}"))?;
    let mut next = volume_numbers(&w.shard_dir)
        .map_err(|e| e.to_string())?
        .last()
        .map_or(1, |n| n.saturating_add(1));
    loop {
        if w.job.abort.load(Ordering::Relaxed) {
            return Ok(Status::Aborted);
        }
        if let Some(why) = waits(w) {
            return Err(why);
        }
        let old: Vec<VolumeRow> = ix
            .volumes()
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|v| v.sealed && v.id <= f.stop_at)
            .collect();
        let Some(first) = old.first() else {
            return Ok(Status::Done);
        };
        // the oldest volumes whose live shards fit, at least one; no reserve is kept: the disk
        // is out of service while the job runs, nothing else writes to it (R11)
        let room = free_bytes(&w.shard_dir).min(WINDOW_BYTES);
        if first.live > room {
            // a full disk: the sealed volumes no live shard is left in go first, which takes no
            // room, and then the oldest fits (R11). Their tombstones go with them; after a
            // rebuild of the index from the needles, what they killed in older volumes would
            // read as garbage again (strays and orphans the engine and the GC drop), never as
            // a live shard's bytes.
            let empty: Vec<u32> = old.iter().filter(|v| v.live == 0).map(|v| v.id).collect();
            if empty.is_empty() {
                return Err(format!(
                    "no room: volume {} holds {} live bytes, {room} are free",
                    first.id, first.live
                ));
            }
            // the files first: an index that still names a missing volume forgets it when the
            // disk opens (R02), one that lost the rows of files still there would index them anew
            remove_volumes(&w.shard_dir, empty.iter().copied()).map_err(|e| e.to_string())?;
            for id in &empty {
                ix.forget_volumes(*id, *id)
                    .map_err(|e| format!("forgetting the empty volume {id}: {e}"))?;
            }
            refresh_index_copy(&ix, &w.shard_dir)
                .map_err(|e| format!("the index copy after the empty volumes went: {e}"))?;
            continue;
        }
        let mut items: Vec<Item> = Vec::new();
        let mut unreached: Vec<Item> = Vec::new();
        // the shards whose needles failed their checks on the device too: taken out to be rebuilt
        let mut bad: Vec<(ShardKey, [u8; 32])> = Vec::new();
        let (mut lo, mut hi, mut bytes) = (first.id, first.id, 0u64);
        for v in &old {
            if v.id != first.id
                && (bytes.saturating_add(v.live) > room || items.len() >= WINDOW_SHARDS)
            {
                break;
            }
            live_items(&ix, &w.shard_dir, v.id, &mut items, &mut unreached)
                .map_err(|e| e.to_string())?;
            bytes = bytes.saturating_add(v.live);
            lo = lo.min(v.id);
            hi = v.id;
        }
        // rows the scans could not reach are read whole like the others, below
        items.append(&mut unreached);
        f.window = Some(Window {
            lo,
            hi,
            fresh: Vec::new(),
            relocated: false,
        });
        save(&w.shard_dir, f).map_err(|e| e.to_string())?;
        // group order, and the old order within a group
        items.sort_by_key(|it| (it.key.pg, it.volume, it.offset));
        let mut files: HashMap<u32, File> = HashMap::new();
        let mut cur: Option<Volume> = None;
        let mut done: Vec<Volume> = Vec::new();
        let mut moved: Vec<Moved> = Vec::new();
        let mut live_in: HashMap<u32, u64> = HashMap::new();
        let mut moved_bytes = 0u64;
        // The shards the disk would not hand over on two reads (an I/O error both times) are not
        // judged on those reads: a flaky cable fails them now and not in half a minute, a bad
        // sector fails them always. Once the window's items are read they are judged together by
        // the one policy of the shard store (three looks from the device, 30 s apart): one that
        // reads whole at a later look - or comes back with wrong bytes at it, which after two errors
        // is ONE read of a disk that is not itself and no verdict - is read once more, from the device
        // (the second round) and moved like every other when it reads whole, taken out when it fails
        // its checks again, and stops the window when it does not read; and one that no look could read
        // is UNLISTED - taken out with the bad ones, so the window can finish and its group rebuilds
        // the position. Its needle goes with the old volume's file: it was not a copy of anything the
        // disk could hand over, and the window runs only while every group is whole (X-DELTA-NODE3-2,
        // X-DELTA-NODE5-3). However they come to be taken out - bytes that fail their checks on two
        // reads, or a needle no look could read - no more than [`TAKE_OUT_MAX`] go with one window: a
        // controller or a bus that corrupts transfers makes every read fail its check with the bytes
        // intact on the platter, and the writer's own cap says why (ShardStore `TAKE_OUT_CAP`)
        let mut unread: Vec<Doubt> = Vec::new();
        // where each shard of `bad` lies, in the same order: what the window names when it gives up
        let mut bad_at: Vec<String> = Vec::new();
        let cap = usize::try_from(TAKE_OUT_MAX).unwrap_or(usize::MAX);
        let mut round = std::mem::take(&mut items);
        let mut again = false;
        loop {
            for it in &round {
                // the disk's latency fault paces the job; an abort cuts the wait short and is seen
                // right after it
                io_pause(w);
                if w.job.abort.load(Ordering::Relaxed) {
                    abandon_window(w, f, cur.take())?;
                    return Ok(Status::Aborted);
                }
                // the 129th shard that failed its checks or would not read gave the window up: the rest of it is
                // not read (the loop used to read a window to its end, up to 200,000 shards and 64 GiB, before it
                // looked at the count) (X-DELTA-NODE6-4)
                let taking = bad.len().saturating_add(unread.len());
                if taking > cap {
                    return Err(over_cap(
                        w,
                        f,
                        cur.take(),
                        (lo, hi),
                        cap,
                        taking,
                        &bad_at,
                        &unread,
                    )?);
                }
                // One read is not the disk's word: a shard that fails its read - an error, a wrong
                // byte - is read again from the device. Only bytes that fail their checks there too
                // are bad (taken out, the old file deleted with them, and rebuilt from the others);
                // a disk that cannot hand a needle over on both reads is judged by the policy once
                // the window is read (X-DELTA-NODE2-1, X-DELTA-NODE3-2).
                let (h, table, payload) = match read_needle(&mut files, &w.shard_dir, it, false) {
                    Ok(n) => n,
                    Err(first) => match read_needle(&mut files, &w.shard_dir, it, true) {
                        Ok(n) => {
                            log::warn!(
                                target: "azlin::compaction",
                                "{}@{}: the first read failed ({first:?}); the second, from the device, is whole",
                                volume_path(&w.shard_dir, it.volume).display(),
                                it.offset
                            );
                            n
                        }
                        // an error at the first read and ONE wrong read from the device are not two wrong reads: a cable
                        // that fails a read and flips a bit in the next is a disk that is not itself, and the window
                        // used to take the shard out and delete its old file on that one wrong read, where the scrub
                        // asks for a second wrong read from the device before it voids. It is a doubt for one more
                        // look, as the policy's `Bad` is: the looks decide, and it is taken out only on two wrong
                        // reads that both returned bytes (the second round, `again`) (X-DELTA-NODE6-3)
                        Err(Flaw::Bytes(why)) if !again && matches!(first, Flaw::Io(_)) => {
                            unread.push(Doubt {
                                key: it.key,
                                volume: it.volume,
                                offset: it.offset,
                                len: it.len,
                                blake3: it.blake3,
                                why: format!(
                                    "the first read failed ({first:?}) and the read from the device came back with wrong bytes ({why})"
                                ),
                            });
                            continue;
                        }
                        // the second round, an error then ONE wrong read: the shard read whole at the policy's look a moment
                        // ago, so this is a flaky disk and not the second wrong read that takes a shard out (the wrong-wrong
                        // pair below is the take-out): nothing is decided, the window is given up with every old volume as
                        // it was, and the schedule asks again - as round one keeps it as a doubt (X-DELTA-NODE8-2)
                        Err(Flaw::Bytes(why)) if again && matches!(first, Flaw::Io(_)) => {
                            let why = format!(
                                "{}: the shard of group {} at offset {} was read at a later look (whole) and now fails its first read ({first:?}) and reads wrong from the device ({why}): a flaky disk, and nothing is decided on it: the window of volumes {lo}..={hi} is left as it was and no old volume is deleted",
                                volume_path(&w.shard_dir, it.volume).display(),
                                it.key.pg,
                                it.offset
                            );
                            abandon_window(w, f, cur.take())?;
                            return Err(why);
                        }
                        Err(Flaw::Bytes(why)) => {
                            crate::event!(
                                log::Level::Warn,
                                "compaction",
                                "disk {}: {}@{}: a shard of group {} fails its checks on two reads ({why}): taken out to be rebuilt",
                                w.disk,
                                volume_path(&w.shard_dir, it.volume).display(),
                                it.offset,
                                it.key.pg
                            );
                            bad.push((it.key, it.blake3));
                            bad_at.push(named(&w.shard_dir, it.volume, it.offset, why));
                            continue;
                        }
                        // the server ran short of file descriptors or memory (or a signal broke the read
                        // off): that says nothing about the needle, and a window deletes the old file
                        // with every needle it did not read - nothing is decided, the window is given up
                        // with every old volume as it was, and the schedule asks again (X-DELTA-NODE5-9)
                        Err(Flaw::Io(e)) if IoClass::of(&e).is_shortage() => {
                            let why = format!(
                                "{}: the shard of group {} at offset {} was not read: this server is short of file descriptors or memory ({e}): the window of volumes {lo}..={hi} is left as it was and no old volume is deleted",
                                volume_path(&w.shard_dir, it.volume).display(),
                                it.key.pg,
                                it.offset
                            );
                            abandon_window(w, f, cur.take())?;
                            return Err(why);
                        }
                        Err(Flaw::Io(e)) if again => {
                            // it read whole - or wrong, once - at a later look and fails again now: a
                            // flaky disk, and nothing is decided on it
                            let why = format!(
                                "{}: the shard of group {} at offset {} was read at a later look (whole, or with wrong bytes after the errors) and cannot be read again ({e}): the window of volumes {lo}..={hi} is left as it was and no old volume is deleted",
                                volume_path(&w.shard_dir, it.volume).display(),
                                it.key.pg,
                                it.offset
                            );
                            abandon_window(w, f, cur.take())?;
                            return Err(why);
                        }
                        Err(Flaw::Io(e)) => {
                            unread.push(Doubt {
                                key: it.key,
                                volume: it.volume,
                                offset: it.offset,
                                len: it.len,
                                blake3: it.blake3,
                                why: e.to_string(),
                            });
                            continue;
                        }
                    },
                };
                if !cur.as_ref().is_some_and(|v| v.fits(h.len)) {
                    if let Some(v) = cur.take() {
                        done.push(v);
                    }
                    let n = next;
                    next = next.saturating_add(1);
                    if let Some(x) = f.window.as_mut() {
                        x.fresh.push(n);
                    }
                    save(&w.shard_dir, f).map_err(|e| e.to_string())?;
                    // sized to what the window still moves (at most a volume): a full disk has
                    // room for the live bytes, not for a whole preallocated volume (R11)
                    let size = shard_needle_size(h.len)
                        .max(bytes.saturating_sub(moved_bytes))
                        .min(w.cfg.volume_bytes);
                    let v = Volume::create(&w.shard_dir, n, size, w.cfg.preallocate)
                        .map_err(|e| format!("new volume {n}: {e}"))?;
                    cur = Some(v);
                }
                let Some(v) = cur.as_mut() else {
                    return Err("no volume to write to".into());
                };
                let offset = v
                    .append(&h, &table, &payload)
                    .map_err(|e| format!("v{:08x}: {e}", v.number))?;
                moved.push(Moved {
                    key: it.key,
                    blake3: it.blake3,
                    volume: v.number,
                    offset,
                });
                let size = shard_needle_size(h.len);
                *live_in.entry(v.number).or_default() += size;
                moved_bytes = moved_bytes.saturating_add(size);
                f.verified = f.verified.saturating_add(1);
                w.job.bytes_done.fetch_add(size, Ordering::Relaxed);
            }
            // the shards this window means to take out so far: the ones whose bytes failed their checks on
            // two reads, and the ones still in doubt (which the policy may yet clear)
            let taking = bad.len().saturating_add(unread.len());
            if taking > cap {
                // a disk that will not hand over - or hands over wrong - this many needles is rotting,
                // or its cable or controller is: nothing is taken out wholesale - the window is given
                // up with every old volume as it was, and the schedule leaves the disk for a day
                // (X-DELTA-NODE3-2; the bytes that fail their checks count as the ones that do not read,
                // X-DELTA-NODE5-3). The scrub's own cap takes such shards out a window at a time. The
                // loop stops at the 129th already; the verdicts of the policy can add to the count here
                return Err(over_cap(
                    w,
                    f,
                    cur.take(),
                    (lo, hi),
                    cap,
                    taking,
                    &bad_at,
                    &unread,
                )?);
            }
            if unread.is_empty() {
                break;
            }
            // the looks wait twice half a minute: an abort that came meanwhile is not waited for
            if w.job.abort.load(Ordering::Relaxed) {
                abandon_window(w, f, cur.take())?;
                return Ok(Status::Aborted);
            }
            let verdicts = settle_unread(&w.shard_dir, &unread, Patience::Waits);
            let mut readable: Vec<Item> = Vec::new();
            for (d, verdict) in std::mem::take(&mut unread).into_iter().zip(verdicts) {
                match verdict {
                    Repeated::Whole => readable.push(Item {
                        key: d.key,
                        blake3: d.blake3,
                        len: d.len,
                        volume: d.volume,
                        offset: d.offset,
                    }),
                    // wrong bytes after two errors is ONE read of a disk that is not itself: no verdict on
                    // the shard, and a window deletes its old file with it. It is read once more, from
                    // the device, like one that read whole; the second round moves it when it reads
                    // whole, takes it out when it fails its checks again and stops the window when it
                    // does not read (the scrub asks for a further wrong read before it voids, too)
                    // (X-DELTA-NODE5-3, X-DELTA-INTEGRITY3-9)
                    Repeated::Bad => {
                        log::warn!(
                            target: "azlin::compaction",
                            "disk {}: {}@{}: a shard of group {} could not be read at first and then came back with wrong bytes: read once more before it is taken out",
                            w.disk,
                            volume_path(&w.shard_dir, d.volume).display(),
                            d.offset,
                            d.key.pg
                        );
                        readable.push(Item {
                            key: d.key,
                            blake3: d.blake3,
                            len: d.len,
                            volume: d.volume,
                            offset: d.offset,
                        });
                    }
                    // the server ran short at the policy's looks: fewer looks of the disk's than the policy
                    // asks for, so nothing is decided on the shard and the old file stays (X-DELTA-NODE5-9)
                    Repeated::Shortage(why) => {
                        let why = format!(
                            "{}: the shard of group {} at offset {} could not be looked at: this server is short of file descriptors or memory ({why}): the window of volumes {lo}..={hi} is left as it was and no old volume is deleted",
                            volume_path(&w.shard_dir, d.volume).display(),
                            d.key.pg,
                            d.offset
                        );
                        abandon_window(w, f, cur.take())?;
                        return Err(why);
                    }
                    Repeated::Unreadable(why) => {
                        crate::event!(
                            log::Level::Error,
                            "compaction",
                            "disk {}: {}@{}: a shard of group {} could not be read in {} looks ({why}): unlisted, so its group rebuilds it from the others; the compaction goes on",
                            w.disk,
                            volume_path(&w.shard_dir, d.volume).display(),
                            d.offset,
                            d.key.pg,
                            crate::s3d::store::shard::volume::UNREAD_LOOKS
                        );
                        bad.push((d.key, d.blake3));
                        bad_at.push(named(&w.shard_dir, d.volume, d.offset, &why));
                    }
                }
            }
            if readable.is_empty() {
                break;
            }
            round = readable;
            again = true;
        }
        if let Some(v) = cur.take() {
            done.push(v);
        }
        let mut fresh_rows = Vec::new();
        for v in &done {
            v.sync().map_err(|e| format!("v{:08x}: {e}", v.number))?;
            fresh_rows.push(VolumeRow {
                id: v.number,
                bytes: v.end,
                live: live_in.get(&v.number).copied().unwrap_or(0),
                dead: 0,
                sealed: true,
            });
        }
        drop(done);
        drop(files);
        // asked again after the copying, which takes hours: up to here the old volumes are what the
        // index points at, and the window can still be given up
        if let Some(why) = waits(w) {
            abandon_window(w, f, None)?;
            return Err(why);
        }
        ix.relocate(&moved, &bad, &fresh_rows, lo, hi)
            .map_err(|e| format!("the index commit of volumes {lo}..={hi}: {e}"))?;
        // taken out for good now (a window given up before this commit took none, and counted none
        // in the job's file either)
        let committed = u64::try_from(bad.len()).unwrap_or(u64::MAX);
        f.bad = f.bad.saturating_add(committed);
        w.job.taken_out.fetch_add(committed, Ordering::Relaxed);
        if let Some(x) = f.window.as_mut() {
            x.relocated = true;
        }
        save(&w.shard_dir, f).map_err(|e| e.to_string())?;
        // the index copy names the new volumes before the old files go: a restore from it
        // never points at volumes this window deleted (R02)
        refresh_index_copy(&ix, &w.shard_dir)
            .map_err(|e| format!("the index copy after volumes {lo}..={hi}: {e}"))?;
        settle(w, &mut ix, f).map_err(|e| format!("removing volumes {lo}..={hi}: {e}"))?;
        f.bytes_done = w.job.bytes_done.load(Ordering::Relaxed);
        save(&w.shard_dir, f).map_err(|e| e.to_string())?;
    }
}

impl PgEngine {
    /// The compaction of `disk` (running or the last one since start).
    pub fn compaction(&self, disk: DiskId) -> Option<CompactProgress> {
        self.compactions.get(disk).map(|j| j.progress())
    }

    /// Asks the compaction of `disk` to stop; true when one was running.
    pub fn abort_compaction(&self, disk: DiskId, why: &str) -> bool {
        let Some(j) = self.compactions.get(disk) else {
            return false;
        };
        let running = j.status.lock().unwrap_or_else(|p| p.into_inner()).0 == Status::Running;
        if running && !j.abort.swap(true, Ordering::Relaxed) {
            crate::event!(
                log::Level::Warn,
                "compaction",
                "disk {disk}: the compaction is aborted: {why}"
            );
        }
        running
    }

    /// Whether `disk` may leave service now, under `map` and the cluster's liveness: this
    /// server's own disks as it sees them, every other server's as the metadata group committed
    /// them (R25: a disk of another server that is down shares groups with this one, and taking
    /// this one out too would leave them at 4 of 6).
    pub fn may_compact(
        &self,
        store: &ShardStore,
        map: &ClusterMap,
        me: ServerId,
        disk: DiskId,
        now: i64,
    ) -> Result<(), String> {
        self.compaction_gate(store, map, me, disk, now).map(|_| ())
    }

    /// [`PgEngine::may_compact`], and the other disks of `disk`'s groups with their servers and
    /// datacenters (the job's watch aborts when one of them goes down).
    pub(super) fn compaction_gate(
        &self,
        store: &ShardStore,
        map: &ClusterMap,
        me: ServerId,
        disk: DiskId,
        now: i64,
    ) -> Result<Partners, String> {
        if !store.has_disk(disk) {
            return Err(format!("disk {disk} is not open on this server"));
        }
        if let Some(d) = self.compactions.running() {
            return Err(format!("disk {d} is being compacted; one disk at a time"));
        }
        self.compaction_gate_reserved(store, map, me, disk, now)
    }

    /// The rest of [`PgEngine::compaction_gate`], for a caller that holds the one place
    /// ([`Jobs::reserve`]) already: the survey, the groups, the maintenance rule.
    fn compaction_gate_reserved(
        &self,
        store: &ShardStore,
        map: &ClusterMap,
        me: ServerId,
        disk: DiskId,
        now: i64,
    ) -> Result<Partners, String> {
        if !store.has_disk(disk) {
            return Err(format!("disk {disk} is not open on this server"));
        }
        if let MayDelete::No(dispute) = store.may_delete() {
            return Err(format!(
                "a compaction removes old volumes, and nothing is deleted now: {dispute}"
            ));
        }
        let own = self.own_liveness(map, me, store, azlin_proto::units::UnixSecs::new(now));
        let entries = self.liveness_with(&own);
        let out = liveness::out_set(map, entries.iter(), now);
        let placements = Placer::with_out(map, &out)
            .all()
            .map_err(|e| e.to_string())?;
        // a server or datacenter down takes all its disks away, not only a disk down
        let mut away: BTreeSet<DiskId> = out.disks.clone();
        away.extend(not_up_disks(map, &entries));
        let h = self.health();
        // a survey stamped ahead of this clock is no fresh survey (K8 PATTERN)
        let age = h
            .survey_at
            .and_then(|t| azlin_proto::units::Secs::from_i64(now.saturating_sub(t)));
        may_start_maintenance(disk, &placements, &away, &h.histogram, age)?;
        let disks = placements
            .iter()
            .filter(|p| p.disks.contains(&disk))
            .flat_map(|p| p.disks.iter().copied())
            .filter(|d| *d != disk)
            .collect();
        Ok(Partners::of(map, me, disks))
    }

    /// Starts the compaction of `disk` after [`PgEngine::may_compact`] allowed it.
    pub fn start_compaction(
        self: &Arc<Self>,
        store: Arc<ShardStore>,
        map: &ClusterMap,
        me: ServerId,
        disk: DiskId,
        now: i64,
    ) -> Result<CompactProgress, String> {
        if !store.has_disk(disk) {
            return Err(format!("disk {disk} is not open on this server"));
        }
        // the one place, taken before the slow checks and kept by the job until it ends: two
        // starts at once launch one job (REVIEW28 B6-3; RF25)
        let run = self.compactions.reserve(disk)?;
        let partners = self.compaction_gate_reserved(&store, map, me, disk, now)?;
        let spec = store
            .spec(disk)
            .ok_or_else(|| format!("disk {disk} is not open on this server"))?;
        let (shard_dir, index_path) = store
            .paths(disk)
            .ok_or_else(|| format!("disk {disk} is not open on this server"))?;
        // a job a restart interrupted on this disk goes on where it stood: a new one would forget
        // its window's half-written volumes
        let kept = load(&shard_dir).map_err(|why| {
            format!(
                "{why}: the place of a compaction does not read; no new one starts over its window"
            )
        })?;
        // the nights in a row a window of this disk was given up over the cap go on from the last job's file
        let abandoned = kept.as_ref().map_or(0, |f| f.abandoned);
        if let Some(file) = kept.filter(|f| f.status == Status::Running) {
            return Ok(self.launch(run, store, spec, shard_dir, index_path, file, partners));
        }
        let stop_at = volume_numbers(&shard_dir)
            .map_err(|e| e.to_string())?
            .last()
            .copied()
            .unwrap_or(0);
        let file = JobFile {
            v: 1,
            started_at: now,
            status: Status::Running,
            stop_at,
            bytes_total: 0,
            bytes_done: 0,
            verified: 0,
            bad: 0,
            window: None,
            ended_at: None,
            why: None,
            abandoned,
        };
        save(&shard_dir, &file).map_err(|e| e.to_string())?;
        Ok(self.launch(run, store, spec, shard_dir, index_path, file, partners))
    }

    /// Resumes the compactions a restart interrupted (their file says running), each only once
    /// [`PgEngine::may_compact`]'s gate allows it under `map`, as a new job, and with the gate's
    /// partners for the watch (K4-5: a resumed job used to take the disk out with no check that
    /// the groups were whole, and the R25 watch had no partners to abort it for). A job the gate
    /// refuses stays in its file and waits; the disk serves meanwhile, the window it left is
    /// settled when the job goes on.
    pub fn resume_compactions(
        self: &Arc<Self>,
        store: &Arc<ShardStore>,
        map: &ClusterMap,
        me: ServerId,
        now: i64,
    ) -> Resumed {
        let mut r = Resumed::default();
        for disk in store.disk_ids() {
            let (Some(spec), Some((shard_dir, index_path))) = (store.spec(disk), store.paths(disk))
            else {
                continue;
            };
            let file = match load(&shard_dir) {
                Ok(Some(f)) if f.status == Status::Running => f,
                Ok(_) => continue,
                Err(why) => {
                    r.damaged.push((disk, why));
                    continue;
                }
            };
            // the one place, as a start takes it: a disk whose job runs already is skipped (not
            // "waiting"), another's runs, and this one waits
            let run = match self.compactions.reserve(disk) {
                Ok(p) => p,
                Err(why) => {
                    if self.compactions.running() != Some(disk) {
                        r.waiting.push((disk, why));
                    }
                    continue;
                }
            };
            match self.compaction_gate_reserved(store, map, me, disk, now) {
                Ok(partners) => {
                    crate::event!(
                        log::Level::Warn,
                        "compaction",
                        "disk {disk}: resuming the compaction a restart interrupted"
                    );
                    self.launch(
                        run,
                        store.clone(),
                        spec,
                        shard_dir,
                        index_path,
                        file,
                        partners.clone(),
                    );
                    r.launched.push((disk, partners));
                }
                Err(why) => r.waiting.push((disk, why)),
            }
        }
        r
    }

    #[allow(clippy::too_many_arguments)]
    fn launch(
        self: &Arc<Self>,
        run: Running<(), DiskId>,
        store: Arc<ShardStore>,
        spec: DiskSpec,
        shard_dir: PathBuf,
        index_path: PathBuf,
        file: JobFile,
        partners: Partners,
    ) -> CompactProgress {
        let job = Arc::new(Job {
            started_at: file.started_at,
            bytes_total: AtomicU64::new(file.bytes_total),
            bytes_done: AtomicU64::new(file.bytes_done),
            abort: AtomicBool::new(false),
            status: Mutex::new((Status::Running, None)),
            taken_out: AtomicU64::new(0),
            failed_checks: AtomicU64::new(0),
            over_cap: AtomicBool::new(false),
        });
        let disk = spec.id;
        self.compactions
            .jobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(disk, job.clone());
        let progress = job.progress();
        let engine = self.clone();
        // the place goes with the job into its task: held across all its awaits, given back when it
        // ends however it ends
        tokio::spawn(async move {
            engine
                .run_job(store, spec, shard_dir, index_path, file, job, partners, run)
                .await
        });
        progress
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_job(
        self: Arc<Self>,
        store: Arc<ShardStore>,
        spec: DiskSpec,
        shard_dir: PathBuf,
        index_path: PathBuf,
        mut file: JobFile,
        job: Arc<Job>,
        partners: Partners,
        run: Running<(), DiskId>,
    ) {
        let disk = spec.id;
        self.overlay
            .set_maintenance(disk, now().saturating_add(MAINTENANCE_SECS.to_i64()));
        crate::event!(
            log::Level::Warn,
            "compaction",
            "disk {disk}: out of service for a compaction; its groups are read via parity and \
             written to substitutes until it is back"
        );
        // the live bytes to move, from the index while the disk is still open
        if file.bytes_total == 0 {
            let total: u64 = store
                .volumes(disk)
                .await
                .map(|vs| {
                    vs.iter()
                        .filter(|v| v.sealed && v.id <= file.stop_at)
                        .map(|v| v.live)
                        .sum()
                })
                .unwrap_or(0);
            file.bytes_total = total;
            job.bytes_total.store(total, Ordering::Relaxed);
        }
        // dropping the disk joins its writer thread: off the async threads
        let held = store.detach(disk);
        if let Err(e) = tokio::task::spawn_blocking(move || drop(held)).await {
            log::warn!(target: "azlin::compaction", "disk {disk}: closing: {e}");
        }
        let mut waited = Duration::ZERO;
        while store.closing(disk) && waited < CLOSE_WAIT {
            tokio::time::sleep(Duration::from_millis(100)).await;
            waited += Duration::from_millis(100);
        }
        let outcome = if store.closing(disk) {
            Err("requests still held the disk after 10 minutes".to_string())
        } else {
            let work = Work {
                disk,
                shard_dir: shard_dir.clone(),
                index_path,
                cfg: store.config(),
                job: job.clone(),
                faults: store.faults().clone(),
                label: spec.label(),
                ask: store.ask().clone(),
            };
            let watcher = self.clone().watch(store.clone(), disk, partners);
            let blocking = tokio::task::spawn_blocking(move || {
                let r = compact(&work, &mut file);
                (r, file)
            });
            let (r, back) = match blocking.await {
                Ok(x) => x,
                Err(e) => (
                    Err(format!("the job's thread: {e}")),
                    JobFile::stopped(&shard_dir),
                ),
            };
            watcher.abort();
            file = back;
            r
        };
        let t = now();
        let (status, why) = match outcome {
            Ok(Status::Done) => (Status::Done, None),
            // exactly `aborted`, as `CompactProgress` documents: the reason is in the event
            // `abort_compaction` raised, and "aborted: aborted" matched no consumer's word
            // (REVIEW28 C4-1: a real abort failed the scenario that waited for the word)
            Ok(Status::Aborted) => (Status::Aborted, None),
            Ok(s) => (s, None),
            Err(e) => (Status::Failed, Some(e)),
        };
        // the nights in a row a window of this disk was given up over the take-out cap: a finished job ends the
        // run of them, a job that failed or stopped for another reason leaves the count where it was
        // (X-DELTA-NODE6-4)
        let over = job.over_cap.load(Ordering::Relaxed);
        file.abandoned = match (over, status) {
            (true, _) => file.abandoned.saturating_add(1),
            (false, Status::Done) => 0,
            (false, _) => file.abandoned,
        };
        let nights = file.abandoned;
        file.status = status;
        file.ended_at = Some(t);
        file.why = why.clone();
        if let Err(e) = save(&shard_dir, &file) {
            crate::event!(
                log::Level::Error,
                "compaction",
                "disk {disk}: the job's file was not saved: {e}"
            );
        }
        let back = tokio::task::spawn_blocking({
            let store = store.clone();
            move || store.attach(&spec)
        })
        .await
        .map_err(|e| io::Error::other(e.to_string()))
        .and_then(|r| r);
        self.overlay.clear_maintenance(disk);
        job.set(status, why.clone());
        // the shards its windows took out count toward the disk's weekly count of bad needles, which
        // the scrub's loop tells the disk's repair signal; whatever way the job ended: a window that
        // committed before a later one failed took its shards out for good (X-NODE3-L-2)
        // ... and so do the shards of a window that was given up over the cap: they failed their checks, though none
        // was taken out - a controller that corrupts what it hands over is what the count is for (X-DELTA-NODE6-4)
        self.scrub.note_bad(
            disk,
            job.taken_out
                .load(Ordering::Relaxed)
                .saturating_add(job.failed_checks.load(Ordering::Relaxed)),
        );
        // the job is over for whoever looks: the place is free as its status turns, not after the
        // events below
        drop(run);
        match (&back, status) {
            (Err(e), _) => crate::event!(
                log::Level::Error,
                "compaction",
                "disk {disk}: back from the compaction ({}) but it does not open: {e}",
                status.as_str()
            ),
            (Ok(()), Status::Done) => {
                // every shard of the disk was read and checked: a deep scrub for free
                self.scrub.deep_done(disk, &shard_dir, t);
                crate::event!(
                    log::Level::Warn,
                    "compaction",
                    "disk {disk}: the compaction is done ({} shards checked, {} bad and rebuilt); back in service",
                    file.verified,
                    file.bad
                );
            }
            (Ok(()), _) => crate::event!(
                log::Level::Warn,
                "compaction",
                "disk {disk}: the compaction stopped ({}{}); back in service as it was",
                status.as_str(),
                why.map(|w| format!(": {w}")).unwrap_or_default()
            ),
        }
        // the second night in a row a window of this disk is given up over the cap: nothing else tells the operator
        // that the disk's dead bytes are never reclaimed (the `compaction` event is Info, the retry is nightly and
        // the deep scrub clears 128 a ten-minute step), so this one is paged: a `disk_attention` event, the class
        // of "a data disk needs the operator", refreshed every night it goes on (X-DELTA-NODE6-4)
        if over && nights >= 2 {
            crate::event!(
                log::Level::Error,
                "disk_attention",
                "disk {disk}: the compaction's window was given up on {nights} nights in a row for more shards failing their checks or unread than one window may take out: the disk's dead bytes are not reclaimed and it fills; its cable or controller is the first suspect (`azctl disk life`), the deep scrub removes them a few at a time"
            );
        }
        self.kick.notify_one();
    }

    /// While a job runs: renews the disk's maintenance flag and aborts the job when another
    /// of this server's disks fails or goes missing, or when a disk of another server that
    /// shares the disk's groups, or that disk's server or datacenter (`partners`), is down or
    /// away in the committed liveness (R25).
    fn watch(
        self: Arc<Self>,
        store: Arc<ShardStore>,
        disk: DiskId,
        partners: Partners,
    ) -> tokio::task::JoinHandle<()> {
        let open_at_start: BTreeSet<DiskId> = store.disk_ids().into_iter().collect();
        tokio::spawn(async move {
            let mut renewed = now();
            loop {
                tokio::time::sleep(WATCH).await;
                let t = now();
                if t.saturating_sub(renewed) > MAINTENANCE_SECS.to_i64() / 6 {
                    self.overlay
                        .set_maintenance(disk, t.saturating_add(MAINTENANCE_SECS.to_i64()));
                    renewed = t;
                }
                if let MayDelete::No(dispute) = store.may_delete() {
                    self.abort_compaction(
                        disk,
                        &format!("nothing is deleted now: {dispute}; this disk comes back at once"),
                    );
                    return;
                }
                let failed = store.stats().into_iter().find(|s| s.failed).map(|s| s.disk);
                let gone = open_at_start
                    .iter()
                    .find(|d| **d != disk && !store.has_disk(**d))
                    .copied();
                if let Some(other) = failed.or(gone) {
                    self.abort_compaction(
                        disk,
                        &format!("disk {other} failed: this disk comes back at once"),
                    );
                    return;
                }
                let partner_down = partners.down(
                    self.cluster
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .table()
                        .iter(),
                );
                if let Some(other) = partner_down {
                    let other = match other {
                        Subject::Disk(d) => format!("disk {d}"),
                        Subject::Server(n) => format!("server {n}"),
                        Subject::Dc(dc) => format!("datacenter {dc}"),
                    };
                    self.abort_compaction(
                        disk,
                        &format!(
                            "{other}, which holds groups of this disk, is down: this disk comes back at once"
                        ),
                    );
                    return;
                }
            }
        })
    }
}

impl JobFile {
    /// What is known when the job's thread died: its file as last saved.
    fn stopped(shard_dir: &Path) -> JobFile {
        load(shard_dir).ok().flatten().unwrap_or(JobFile {
            v: 1,
            started_at: 0,
            status: Status::Failed,
            stop_at: 0,
            bytes_total: 0,
            bytes_done: 0,
            verified: 0,
            bad: 0,
            window: None,
            ended_at: None,
            why: None,
            abandoned: 0,
        })
    }
}

#[derive(Debug, Deserialize)]
struct CompactBody {
    disk: DiskId,
    action: String,
}

/// `POST /admin/pg/compact`: start or abort the compaction of a disk.
pub async fn admin(node: &Arc<Node>, body: &[u8]) -> (StatusCode, String) {
    let refuse = |status: StatusCode, why: String| (status, json!({ "error": why }).to_string());
    let b: CompactBody = match azlin_proto::admin_doc::parse_object(body) {
        Ok(b) => b,
        Err(e) => return refuse(StatusCode::BAD_REQUEST, e.to_string()),
    };
    match b.action.as_str() {
        "abort" => {
            let running = node.pg.abort_compaction(b.disk, "the operator asked");
            let p = node.pg.compaction(b.disk);
            (
                StatusCode::OK,
                json!({ "disk": b.disk, "aborting": running, "progress": p }).to_string(),
            )
        }
        "start" | "check" => {
            let Some(svc) = node.shards.get() else {
                return refuse(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "this server has no shard disks yet".into(),
                );
            };
            let Some(current) = node.control.map().and_then(|m| m.current()) else {
                return refuse(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "this server has no map yet".into(),
                );
            };
            let Some(me) = my_server(node) else {
                return refuse(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "the node id is no map id".into(),
                );
            };
            let (pg, store, disk) = (node.pg.clone(), svc.store.clone(), b.disk);
            if b.action == "check" {
                // the plan: would the node start it now, and if not, why not
                let may =
                    off_runtime(move || pg.may_compact(&store, &current.map, me, disk, now()));
                return match may.await {
                    Ok(()) => (
                        StatusCode::OK,
                        json!({ "disk": b.disk, "may_start": true }).to_string(),
                    ),
                    Err(why) => refuse(StatusCode::CONFLICT, why),
                };
            }
            let started =
                off_runtime(move || pg.start_compaction(store, &current.map, me, disk, now()));
            match started.await {
                Ok(p) => (
                    StatusCode::OK,
                    json!({ "disk": b.disk, "started": true, "progress": p }).to_string(),
                ),
                Err(why) => refuse(StatusCode::CONFLICT, why),
            }
        }
        other => refuse(
            StatusCode::BAD_REQUEST,
            format!("unknown action {other:?}: start, check or abort"),
        ),
    }
}

/// Runs `f` on the blocking pool: [`PgEngine::may_compact`] places every group of the map
/// (`Placer::all`), CPU work of up to seconds that on a runtime worker would hold up `/health`,
/// S3 requests and the cluster RPCs it serves (n33, the class of e730c06a). A panic stays the
/// caller's.
async fn off_runtime<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    match tokio::task::spawn_blocking(f).await {
        Ok(v) => v,
        Err(e) => std::panic::resume_unwind(e.into_panic()),
    }
}

/// The night window, from node_config `pg_compact_hours` (`1-5`, UTC; `off` turns the schedule
/// off).
pub(super) fn night(node: &Node) -> Option<(u8, u8)> {
    let snap = node.control.get();
    let v = snap
        .config("pg_compact_hours")
        .unwrap_or("1-5")
        .trim()
        .to_string();
    if v == "off" {
        return None;
    }
    let (a, b) = v.split_once('-')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

/// What the loop keeps from a pass that resumed the interrupted jobs.
#[derive(Debug, PartialEq, Eq)]
struct AfterResume {
    /// Another resume pass is due: a job waits for the gate to let it go on, and no new job starts
    /// before it does (K4-5).
    interrupted: bool,
    /// The disks whose job file does not read. They wait for an operator, and only they do
    /// (REVIEW28 B6-7: one damaged file held `interrupted` true for every disk, so no night
    /// compaction started anywhere, and on a full disk compaction is the way to get space back).
    damaged: BTreeSet<DiskId>,
}

fn after_resume(r: &Resumed) -> AfterResume {
    AfterResume {
        interrupted: !r.waiting.is_empty(),
        damaged: r.damaged.iter().map(|(d, _)| *d).collect(),
    }
}

/// The disk the night compaction starts: the one with the most dead bytes in its sealed volumes,
/// over [`azlin_proto::pghealth::COMPACT_DEAD_PERMILLE`] of them, that is not in `skipped`: the disks
/// whose job file does not read and the ones whose last job failed within a day ([`night_tick`]).
/// `sealed` is each serving disk's (live, dead) bytes in sealed volumes.
fn night_pick(sealed: &[(DiskId, u64, u64)], skipped: &BTreeSet<DiskId>) -> Option<DiskId> {
    let permille = u64::from(azlin_proto::pghealth::COMPACT_DEAD_PERMILLE);
    let mut best: Option<(u64, DiskId)> = None;
    for (disk, live, dead) in sealed {
        let total = live.saturating_add(*dead);
        if skipped.contains(disk) || total == 0 {
            continue;
        }
        if dead.saturating_mul(1000) / total > permille && best.is_none_or(|(b, _)| *dead > b) {
            best = Some((*dead, *disk));
        }
    }
    best.map(|(_, disk)| disk)
}

/// How long the night leaves a disk whose last compaction failed: the failure is a fact about the
/// disk (a window that cannot finish), and the same window meets it again at the next tick, ten
/// minutes later, with the disk out of service for each run - all night, every night, and no other
/// disk ever compacted (X-DELTA-NODE3-2).
const FAILED_SKIP: Secs = Secs::hours(24);

/// When the job `file` failed, if that was within [`FAILED_SKIP`] of `now`. A stamp in the future (a
/// clock that stepped back) is stale, never fresh.
fn failed_recently(file: &JobFile, now: UnixSecs<NodeClock>) -> Option<i64> {
    let ended = file.ended_at?;
    (file.status == Status::Failed
        && now
            .since(UnixSecs::new(ended))
            .is_some_and(|age| age < FAILED_SKIP))
    .then_some(ended)
}

/// Each serving disk's (live, dead) bytes in its sealed volumes: what [`night_pick`] chooses from.
async fn sealed_bytes(store: &ShardStore) -> Vec<(DiskId, u64, u64)> {
    let mut sealed: Vec<(DiskId, u64, u64)> = Vec::new();
    for disk in store.serving_ids() {
        let Ok(vs) = store.volumes(disk).await else {
            continue;
        };
        let (live, dead) = vs
            .iter()
            .filter(|v| v.sealed)
            .fold((0u64, 0u64), |(l, d), v| {
                (l.saturating_add(v.live), d.saturating_add(v.dead))
            });
        sealed.push((disk, live, dead));
    }
    sealed
}

/// The disk the night starts at one tick of its schedule: the one with the most dead bytes that the
/// night may start ([`night_pick`]). A disk whose last job failed within a day ([`failed_recently`]:
/// its job file holds the status, when it ended and why) is left for a later night and the NEXT disk
/// is taken; each failed job is told once (`told`, by disk and end time): one `compaction` Error event
/// with the job's own words, which name the file (X-DELTA-NODE3-2). `damaged` are the disks whose job
/// file does not read.
fn night_choice(
    store: &ShardStore,
    now: UnixSecs<NodeClock>,
    sealed: &[(DiskId, u64, u64)],
    damaged: &BTreeSet<DiskId>,
    told: &mut BTreeSet<(DiskId, i64)>,
) -> Option<DiskId> {
    let mut skipped = damaged.clone();
    for (disk, _, _) in sealed {
        let Some((shard_dir, _)) = store.paths(*disk) else {
            continue;
        };
        // a file that does not read is the resume pass's to say ([`after_resume`]); a disk without
        // one has never been compacted
        let Ok(Some(file)) = load(&shard_dir) else {
            continue;
        };
        let Some(ended) = failed_recently(&file, now) else {
            continue;
        };
        skipped.insert(*disk);
        if told.insert((*disk, ended)) {
            crate::event!(
                log::Level::Error,
                "compaction",
                "disk {disk}: its last compaction failed ({}); no compaction starts on it for a day and the night compacts the next disk",
                file.why.as_deref().unwrap_or("no reason kept")
            );
        }
    }
    night_pick(sealed, &skipped)
}

/// Compactions at night: every 10 minutes inside the window, while users are idle and nothing
/// else compacts, the disk with the most dead bytes in its sealed volumes (over 30 %) is started.
/// It reads its node through [`PgHost`] (the node itself; a stage with a clock of its own in the
/// tests), so the loop that runs on a node is the loop the tests drive (X-DELTA-INTEGRITY3-10).
pub async fn schedule_loop<H: PgHost>(host: Arc<H>) {
    // the jobs a restart interrupted go on first, once the gate allows them (K4-5); no new job
    // starts before
    let mut interrupted = true;
    let mut said = String::new();
    let mut said_damaged = String::new();
    // the disks whose job file does not read: no compaction starts on them until an operator looks
    let mut damaged_disks: BTreeSet<DiskId> = BTreeSet::new();
    // the failed jobs the night has told, by disk and end time: one event each
    let mut told: BTreeSet<(DiskId, i64)> = BTreeSet::new();
    loop {
        host.wait(Duration::from_secs(if interrupted { 30 } else { 600 }))
            .await;
        let Some(store) = host.store() else {
            continue;
        };
        let Some((map, me)) = host.view() else {
            continue;
        };
        if interrupted {
            let (pg, store, map, t) = (
                host.pg().clone(),
                store.clone(),
                map.clone(),
                host.now().get(),
            );
            let r = off_runtime(move || pg.resume_compactions(&store, &map, me, t)).await;
            let why: Vec<String> = r
                .waiting
                .iter()
                .map(|(d, w)| format!("disk {d}: {w}"))
                .collect();
            let why = why.join("; ");
            if !why.is_empty() && why != said {
                log::info!(target: "azlin::compaction", "an interrupted compaction waits: {why}");
            }
            said = why;
            let damaged: Vec<String> = r
                .damaged
                .iter()
                .map(|(d, w)| format!("disk {d}: {w}"))
                .collect();
            let damaged = damaged.join("; ");
            if !damaged.is_empty() && damaged != said_damaged {
                crate::event!(
                    log::Level::Error,
                    "compaction",
                    "a compaction's place does not read ({damaged}): no compaction starts until an operator looks at it"
                );
            }
            said_damaged = damaged;
            let after = after_resume(&r);
            interrupted = after.interrupted;
            damaged_disks = after.damaged;
            continue;
        }
        let t = host.now().get();
        let Some((from, to)) = host.night() else {
            continue;
        };
        if !azlin_proto::pghealth::in_window(t, from, to) || host.pg().budgets.active() {
            continue;
        }
        let sealed = sealed_bytes(&store).await;
        // the job files are read off the runtime's workers
        let (night_store, damaged, memory) = (
            store.clone(),
            damaged_disks.clone(),
            std::mem::take(&mut told),
        );
        let (memory, picked) = off_runtime(move || {
            let mut memory = memory;
            let picked = night_choice(
                &night_store,
                UnixSecs::new(t),
                &sealed,
                &damaged,
                &mut memory,
            );
            (memory, picked)
        })
        .await;
        told = memory;
        if let Some(disk) = picked {
            let (pg, store, map) = (host.pg().clone(), store.clone(), map.clone());
            match off_runtime(move || pg.start_compaction(store, &map, me, disk, t)).await {
                Ok(_) => {}
                Err(why) => {
                    log::info!(target: "azlin::compaction", "disk {disk}: no compaction tonight: {why}")
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "compact_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../review27/pg_compact.rs"]
mod review27;

//! The shard store: the shards the cluster map places on this server's disks.
//!
//! Each disk keeps its shards as needles in append-only, preallocated volume files ([`volume`]).
//! One writer thread per disk appends them in batches and syncs every batch before a receipt is
//! signed for any shard in it ([`writer`]). An index per disk, on the SSD when the server has one,
//! says where each shard is ([`index`]); it is a cache of the needle headers and is rebuilt from
//! the volumes when it is lost ([`recover`]). Reads go through a queue per disk that serves them
//! in disk order and reads exactly the bytes asked for ([`reader`]).
//!
//! A disk is named by its id in the cluster map. The id is written into the disk itself on first
//! use, so a disk that moved to another bay or another server's slot is never served under
//! another disk's id. Memory per disk is bounded: the write queue holds at most
//! [`ShardConfig::queue_bytes`], the read queue a fixed number of waiting reads and one buffer per
//! reader thread, the index a fixed page cache.

mod ask;
#[cfg(test)]
#[path = "flaky_tests.rs"]
pub(crate) mod flaky;
pub mod index;
pub mod reader;
pub mod recover;
pub mod volume;
mod writer;

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use azlin_proto::needle::{
    block_hashes, shard_needle_size, shard_payload_at, ShardHeader, ALIGN, MAX_SHARD_LEN,
};
use azlin_proto::receipt::Receipt;
use azlin_proto::shard::{
    Held, ListEntry, ListReply, PgDigest, PutShard, ShardInfo, ShardKey, MAX_DIGESTS, MAX_PEEK,
};
use bytes::Bytes;
use ed25519_dalek::SigningKey;
use tokio::sync::{oneshot, Semaphore};

#[cfg(test)]
pub(crate) use self::ask::{a_dispute, Switch};
pub use self::ask::{order_refused, AskDelete};
use self::index::{Entry, Index, IndexConfig, VolumeRow};
use self::reader::{range_plan, Check, ReadConfig, ReadError, Reader};
use self::writer::{DiskStatus, Job, WriterState};
use crate::s3d::map::MayDelete;
use crate::s3d::store::faults::Faults;
use crate::util::ioclass::IoClass;
use azlin_proto::units::ByteSize;

/// The file in a disk's shard directory that holds the disk's map id.
pub const DISK_ID_FILE: &str = "DISK";
/// The copy of the disk's index in its shard directory ([`ShardStore::copy_index`]).
pub const INDEX_COPY: &str = "index.copy.db";

/// Where a disk's index came from when the disk opened: the admin document's type.
pub use azlin_proto::admin_doc::IndexOpened as Opened;
/// A put's share of the write budget is counted in 4 KiB pages, the unit needles are made of.
const BUDGET_UNIT: u64 = ALIGN;
/// Reads of a disk's id file one liveness probe makes before it fails the disk: a single error
/// may pass, a second one right after it is a disk that stopped answering.
const PROBE_TRIES: u32 = 2;
/// The pause between those reads.
const PROBE_PAUSE: Duration = Duration::from_millis(500);
/// Probes in a row whose reads all failed with EIO before the disk is failed. A disk that answers
/// with read errors is the disk monitor's to drain while it serves; a dead one fails every read,
/// and a disk that is gone or hangs is failed at the first probe.
pub const PROBE_STREAK: u32 = 3;

/// How a liveness probe's reads failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Miss {
    /// Every failed read was a read error (EIO): counted toward [`PROBE_STREAK`].
    ReadErrors,
    /// Every failed read met a shortage of the server's ([`IoClass::Shortage`]): not the disk's
    /// fault, nothing is counted.
    Short,
    /// Anything else (the disk is gone, its id file vanished, it did not answer): fails it.
    Dead,
}
/// Jobs that may wait for a disk's writer. The byte budget is what bounds a disk's queue; this
/// bounds the count of tiny ones, and past it a put is answered busy.
const JOB_QUEUE: usize = 1024;
/// How long the node's open of its shard disks ([`ShardStore::open_shared`]) waits for all of
/// them before it starts with the ones that are open: a disk whose index is rebuilt from its
/// volumes takes about a day when full, and joins when it is done.
const OPEN_READY: Duration = Duration::from_secs(60);
/// How long a lookup in a disk's index may take, the wait for the disk's lookup connection
/// included: an index on a disk that hangs must not hold every read that asks it.
const LOOKUP_WAIT: Duration = Duration::from_secs(5);

/// How long a scan of the index (a digest, a listing, a peek, the volumes) waits for the lookup
/// connection and for its answer ([`ShardDisk::on_index`]). Longer than [`LOOKUP_WAIT`]: it reads
/// a placement group or a batch, not one row. A disk that hangs on a page-in holds its connection
/// and a blocking thread; the engine's loop and the scrub's passes are told after this, not after
/// as long as the kernel retries (REVIEW28 B6-10).
const INDEX_WAIT: Duration = Duration::from_secs(30);

/// One data disk as the map knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskSpec {
    /// The map's id of the disk.
    pub id: u32,
    /// The disk's mount point (`/data/azlin-data3`; a plain directory in process mode). Its
    /// shards are in `shards/` under it.
    pub dir: PathBuf,
    /// Where the disk's index lives: a file on the SSD when the server has one; none for
    /// `shards/index.db` on the disk itself.
    pub index: Option<PathBuf>,
    /// The disk's tag in the map: the burn-in marker on the disk must name it (see
    /// [`BurnInGate`]).
    pub tag: String,
}

/// Which disks may take shards. A disk the node never burned in takes none, even when a map
/// signed by mistake lists it `In`: the marker a passed burn-in leaves on the disk must be this
/// node's, for this disk's tag, signed with the node key (`s3d::burnin`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BurnInGate {
    /// Every disk needs a passed burn-in marker of this node (its id).
    Node(u64),
    /// The node's id is not known yet: no disk takes shards.
    #[default]
    Closed,
    /// No check: for tests of the store alone.
    Off,
}

/// How the shard store keeps its disks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShardConfig {
    /// The size of a volume, preallocated when it is created.
    pub volume_bytes: u64,
    /// Preallocate new volumes (fallocate). Off only where the "disks" are directories on a
    /// developer's machine.
    pub preallocate: bool,
    /// Bytes of puts one disk takes at once (waiting and being written); past it a put waits
    /// [`ShardConfig::queue_wait`] and is then answered busy.
    pub queue_bytes: u64,
    /// How long a put waits for room in a disk's queue.
    pub queue_wait: Duration,
    /// How each disk reads.
    pub read: ReadConfig,
    /// How each disk's index is kept.
    pub index: IndexConfig,
    /// Which disks may take shards.
    pub burnin: BurnInGate,
}

impl Default for ShardConfig {
    fn default() -> ShardConfig {
        ShardConfig {
            volume_bytes: crate::s3d::store::DEFAULT_MAX_VOLUME,
            preallocate: true,
            queue_bytes: 64 << 20,
            queue_wait: Duration::from_secs(2),
            read: ReadConfig::default(),
            index: IndexConfig::default(),
            burnin: BurnInGate::Closed,
        }
    }
}

/// Why a put was not stored.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PutError {
    /// The server has no disk with that map id.
    #[error("no such disk on this server")]
    UnknownDisk,
    /// The request does not hold together: its bytes against its hash, its code, its position.
    #[error("bad shard: {0}")]
    Bad(String),
    /// Not now: the disk's queue is full, the disk failed, its index is behind. Retry later or
    /// use the next candidate.
    #[error("busy: {0}")]
    Busy(String),
    /// The disk has no room for a new volume.
    #[error("the disk is full")]
    Full,
    /// The disk holds the chunk and position with other bytes (this hash).
    #[error("the disk holds other bytes under this chunk and position")]
    Conflict([u8; 32]),
    /// This node never burned the disk in (or its marker is not valid): it takes no shards.
    #[error("the disk is not burned in: {0}")]
    NotBurnedIn(String),
}

/// Why a get returned no shard.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GetError {
    /// No disk asked about holds it.
    #[error("missing")]
    Missing,
    /// A disk holds it, but its bytes fail their check: count it as missing.
    #[error("corrupt")]
    Corrupt,
    /// Not now: retry, or read another position.
    #[error("busy: {0}")]
    Busy(String),
    /// The disk could not read it: an I/O error (a bad sector, a failing disk). One failed read
    /// says nothing about the shard, so the copy stays and the read answers this. A shard that no
    /// look of a scrub could read (three from the device, half a minute apart) is unlisted by the
    /// scrub ([`ShardStore::unlist_at`]) and rebuilt from the other five; a read never waits for that
    /// (X-DELTA-NODE3-1).
    #[error("unreadable: {0}")]
    Unreadable(String),
    /// The request does not fit the shard (a range past its end).
    #[error("bad request: {0}")]
    Bad(String),
}

/// A shard a read could not get from its disk - an I/O error - and what the scrub's next step looks at
/// again with the policy of [`volume::settle_unread`] (X-NODE3-L-1): a latent sector error is found by
/// the deep scrub every four weeks, by a compaction or by the next open, and the read that meets it
/// first only answered `Unreadable`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
    /// The shard.
    pub key: ShardKey,
    /// The volume its needle is in, where it starts and its payload's length and hash, as its row said.
    pub volume: u32,
    pub offset: u64,
    pub len: u32,
    pub blake3: [u8; 32],
    /// What the read said.
    pub why: String,
}

/// How many shards per disk wait for the scrub's next look: a disk that fails every read is not waited
/// on shard by shard - its deep run takes the rest - and this bounds what a flood of failing reads keeps.
const UNREAD_HINTS_MAX: usize = 128;

/// What one disk did and how it is, for `/admin/status` `store_v1.disks` and the tests: the
/// admin document's type.
pub use azlin_proto::admin_doc::ShardDiskStats as DiskStats;

/// One open shard disk.
pub struct ShardDisk {
    /// The map's id of the disk.
    pub id: u32,
    /// The directory's name (`azlin-data3`): its faults and log lines go by it.
    pub label: String,
    /// The disk's shard directory.
    shard_dir: PathBuf,
    /// Hands jobs to the writer thread. Taken on drop, which ends the thread.
    jobs: Mutex<Option<SyncSender<Job>>>,
    /// The writer thread, joined on drop.
    writer: Mutex<Option<JoinHandle<()>>>,
    /// The disk's write budget in 4 KiB units; a put holds its needle's units until answered.
    budget: Arc<Semaphore>,
    /// All the units of the budget.
    budget_total: u32,
    /// The read queue.
    reader: Reader,
    /// A second connection to the index, for lookups; one at a time, on the blocking pool.
    lookup: Arc<tokio::sync::Mutex<Index>>,
    /// Shared with the writer thread.
    status: Arc<DiskStatus>,
    /// The index lies on a rotating disk; none where that cannot be told.
    index_on_hdd: Option<bool>,
    /// Where the index came from when the disk opened.
    opened: Opened,
    /// Where the index file is (on the SSD when the server has one).
    index_path: PathBuf,
    /// The disk's mount point, where its burn-in marker lies.
    dir: PathBuf,
    /// The disk's tag in the map, which its marker must name.
    tag: String,
    /// Why the disk takes no shards (see [`BurnInGate`]); None when it may. Set when the store
    /// opens the disk and on [`ShardStore::recheck_burnin`].
    burnin: RwLock<Option<String>>,
    /// What the disk was opened from, so a disk taken out of service (a compaction) can be
    /// opened again the same way.
    spec: DiskSpec,
    /// A liveness probe's read is still running on the blocking pool. A read that hangs on a
    /// dead disk outlives its probe; this keeps the next probes from piling more threads on it.
    probing: Arc<AtomicBool>,
    /// Probes in a row that could not read the id file for read errors ([`PROBE_STREAK`]).
    probe_misses: AtomicU32,
    /// The live shards at the last count, plus one; 0 before the first count. Read by the
    /// status without touching the index.
    shards: AtomicU64,
}

impl DiskSpec {
    /// The directory's name (`azlin-data3`): the disk's faults and log lines go by it. The one
    /// derivation: the disk's fault layer, its readers and writers, and a compaction's pause for
    /// its latency fault ask for the same label.
    pub fn label(&self) -> String {
        self.dir
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("disk{}", self.id))
    }
}

impl ShardDisk {
    fn open(
        spec: &DiskSpec,
        cfg: &ShardConfig,
        faults: Arc<Faults>,
        ask: AskDelete,
    ) -> io::Result<ShardDisk> {
        let label = spec.label();
        let shard_dir = volume::shard_dir(&spec.dir);
        std::fs::create_dir_all(&shard_dir)?;
        check_identity(&shard_dir, spec.id)?;
        let index_path = spec
            .index
            .clone()
            .unwrap_or_else(|| shard_dir.join("index.db"));
        let index_dir = index_path
            .parent()
            .unwrap_or(shard_dir.as_path())
            .to_path_buf();
        std::fs::create_dir_all(&index_dir)?;
        let index_on_hdd = index::on_rotational(&index_dir);
        let icfg = cfg.index;
        if index_on_hdd == Some(true) {
            crate::event!(
                log::Level::Warn,
                "shard_index_on_hdd",
                "{label}: the index of map disk {} lies on a rotating disk (the server has no \
                 SSD for it); it is kept in RAM through the page cache, and a lookup that misses \
                 it costs a seek",
                spec.id
            );
        }
        let (mut ix, mut rebuild) = Index::open(&index_path, icfg)?;
        let mut opened = if rebuild {
            Opened::Rebuilt
        } else {
            Opened::Kept
        };
        let copy_path = shard_dir.join(INDEX_COPY);
        #[expect(
            clippy::disallowed_methods,
            reason = "X-DELTA-INTEGRITY3-12 B: a stat that fails skips the index COPY and the index is rebuilt from the volumes, which are the truth (slower, not different)"
        )]
        if rebuild && copy_path != index_path && copy_path.is_file() {
            let (restored, usable) = from_copy(ix, &copy_path, &index_path, icfg, &label)?;
            ix = restored;
            if usable {
                rebuild = false;
                opened = Opened::FromCopy;
            }
        }
        // the open may wait to judge a needle the disk will not hand over: it is not the writer's
        // thread, and the disk serves nothing until it is open (X-DELTA-NODE3-1)
        let found = recover::recover(
            &mut ix,
            &shard_dir,
            rebuild,
            true,
            cfg.volume_bytes,
            &label,
            &faults,
            volume::Patience::Waits,
        )?;
        if rebuild {
            log::info!(target: "azlin::shard_index", "{label}: index rebuilt from {} needles ({} marked void)", found.needles, found.voided);
        }
        if let Some(note) = recovery_note(rebuild, &found) {
            crate::event!(log::Level::Warn, "store_recovered", "{label}: {note}");
        }
        let current = match found.append {
            Some((n, end)) => {
                let v = volume::Volume::open(&shard_dir, n, end, cfg.volume_bytes)?;
                match cfg.preallocate.then(|| v.preallocate_rest()) {
                    Some(Err(e)) => {
                        // no room for its preallocation: the next put makes a new volume, and a
                        // disk without room for that is full, not failed
                        crate::event!(
                            log::Level::Warn,
                            "shard_volume",
                            "{label}: v{n:08x} lacks its preallocation and cannot get it ({e}); \
                             new shards go to a new volume"
                        );
                        None
                    }
                    _ => Some(v),
                }
            }
            None => None,
        };
        let lookup = Index::open_reader(&index_path, icfg)?;
        let status = Arc::new(DiskStatus::default());
        let budget_total = budget_units(cfg.queue_bytes);
        let state = WriterState {
            label: label.clone(),
            dir: shard_dir.clone(),
            index: ix,
            current,
            next: found.next,
            capacity: cfg.volume_bytes,
            preallocate: cfg.preallocate,
            faults: faults.clone(),
            status: status.clone(),
            behind: false,
            taken_out: azlin_proto::retry::CapWindow::new(),
            looked: azlin_proto::retry::CapWindow::new(),
            up: Instant::now(),
            cap_told: false,
            ask,
        };
        let queue = JOB_QUEUE.min(budget_total as usize);
        let (jobs, handle) = writer::spawn(state, queue)?;
        let reader = Reader::spawn(shard_dir.clone(), label.clone(), cfg.read, faults)?;
        Ok(ShardDisk {
            id: spec.id,
            label,
            shard_dir,
            jobs: Mutex::new(Some(jobs)),
            writer: Mutex::new(Some(handle)),
            budget: Arc::new(Semaphore::new(budget_total as usize)),
            budget_total,
            reader,
            lookup: Arc::new(tokio::sync::Mutex::new(lookup)),
            status,
            index_on_hdd,
            opened,
            index_path,
            dir: spec.dir.clone(),
            tag: spec.tag.clone(),
            burnin: RwLock::new(Some("the burn-in marker was not checked yet".into())),
            spec: spec.clone(),
            probing: Arc::new(AtomicBool::new(false)),
            probe_misses: AtomicU32::new(0),
            shards: AtomicU64::new(0),
        })
    }

    /// One liveness check: the disk's id file read from the device, [`PROBE_TRIES`] times at
    /// most, within `wait` for all of them. The chaos faults act on it as on every other read.
    /// Read errors (EIO) fail it only on the [`PROBE_STREAK`]th probe in a row that met nothing
    /// else; a shortage of the server's (no file descriptor, no memory) fails nothing; anything
    /// else that kept the reads from working fails it at once.
    async fn probe(&self, faults: Arc<Faults>, wait: Duration) -> Result<(), String> {
        let res = self.probe_reads(faults, wait).await;
        match res {
            Ok(()) => {
                self.probe_misses.store(0, Ordering::Relaxed);
                Ok(())
            }
            Err((why, Miss::ReadErrors)) => {
                let misses = self.probe_misses.fetch_add(1, Ordering::Relaxed) + 1;
                if misses >= PROBE_STREAK {
                    Err(format!("{why} ({misses} probes in a row)"))
                } else {
                    Ok(())
                }
            }
            Err((why, Miss::Short)) => {
                log::warn!(target: "azlin::disk", "{}: the liveness probe could not read: {why}; the server is short of file descriptors or memory, the disk is not failed for it", self.label);
                Ok(())
            }
            Err((why, Miss::Dead)) => Err(why),
        }
    }

    /// The probe's reads, and how they failed.
    async fn probe_reads(&self, faults: Arc<Faults>, wait: Duration) -> Result<(), (String, Miss)> {
        if self.probing.swap(true, Ordering::Relaxed) {
            return Err((
                "an earlier probe still waits for the disk".into(),
                Miss::Dead,
            ));
        }
        let probing = self.probing.clone();
        let path = self.shard_dir.join(DISK_ID_FILE);
        let label = self.label.clone();
        let task = tokio::task::spawn_blocking(move || {
            let mut last = String::new();
            let mut read_errors = true;
            let mut short = true;
            for i in 0..PROBE_TRIES {
                if i > 0 {
                    std::thread::sleep(PROBE_PAUSE);
                }
                match probe_read(&faults, &label, &path) {
                    Ok(()) => {
                        last.clear();
                        break;
                    }
                    Err(e) => {
                        // a shortage of the server's next to read errors counts as neither
                        let class = IoClass::of(&e);
                        read_errors &= matches!(class, IoClass::Shortage | IoClass::Media);
                        short &= class.is_shortage();
                        last = format!("{}: {e}", path.display());
                    }
                }
            }
            probing.store(false, Ordering::Relaxed);
            let miss = if short {
                Miss::Short
            } else if read_errors {
                Miss::ReadErrors
            } else {
                Miss::Dead
            };
            (last, miss)
        });
        match tokio::time::timeout(wait, task).await {
            Ok(Ok((last, _))) if last.is_empty() => Ok(()),
            Ok(Ok(failed)) => Err(failed),
            Ok(Err(e)) => Err((format!("the probe's thread: {e}"), Miss::Dead)),
            Err(_) => Err((
                format!("no answer to a one-page read in {} ms", wait.as_millis()),
                Miss::Dead,
            )),
        }
    }

    fn burnin_refusal(&self) -> Option<String> {
        self.burnin
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Checks the disk's marker against `gate` and keeps the answer.
    fn check_burnin(&self, gate: BurnInGate, sign_pubkey: &str) -> Option<String> {
        let refusal = match gate {
            BurnInGate::Off => None,
            BurnInGate::Closed => {
                Some("the shard store does not know this node's id, so no disk takes shards".into())
            }
            BurnInGate::Node(node) => {
                crate::s3d::burnin::marker_refusal(&self.dir, node, &self.tag, sign_pubkey)
            }
        };
        *self.burnin.write().unwrap_or_else(|p| p.into_inner()) = refusal.clone();
        refusal
    }

    /// Hands a job to the writer thread.
    fn send(&self, job: Job) -> Result<(), &'static str> {
        let jobs = self.jobs.lock().unwrap_or_else(|p| p.into_inner());
        let Some(tx) = jobs.as_ref() else {
            return Err("the disk is closing");
        };
        match tx.try_send(job) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => Err("the disk's write queue is full"),
            Err(TrySendError::Disconnected(_)) => Err("the disk's writer stopped"),
        }
    }

    /// Takes `units` of the write budget, waiting at most `wait`.
    async fn take_budget(
        &self,
        units: u32,
        wait: Duration,
    ) -> Result<tokio::sync::OwnedSemaphorePermit, String> {
        let take = self.budget.clone().acquire_many_owned(units);
        match tokio::time::timeout(wait, take).await {
            Ok(Ok(p)) => {
                // the high-water mark, kept by the disk itself (TESTREVIEW27 shard/tests.rs:415)
                let free = self.budget.available_permits() as u64;
                let used = u64::from(self.budget_total).saturating_sub(free);
                self.status
                    .queued_peak_bytes
                    .fetch_max(used.saturating_mul(BUDGET_UNIT), Ordering::Relaxed);
                Ok(p)
            }
            Ok(Err(_)) => Err("the disk is closing".into()),
            Err(_) => Err("the disk's write queue is full".into()),
        }
    }

    /// The live shard under `key`, from the index, within [`LOOKUP_WAIT`]. A lookup that hangs
    /// on its disk keeps its blocking thread and the lookup connection; the ones after it time
    /// out waiting for the connection.
    async fn lookup(&self, key: &ShardKey) -> io::Result<Option<Entry>> {
        let conn = self.lookup.clone();
        let key = *key;
        let run = async move {
            let ix = conn.lock_owned().await;
            tokio::task::spawn_blocking(move || ix.live(&key))
                .await
                .map_err(io::Error::other)?
        };
        match tokio::time::timeout(LOOKUP_WAIT, run).await {
            Ok(r) => r,
            Err(_) => Err(self.index_timeout(LOOKUP_WAIT)),
        }
    }

    /// The error of an index that did not answer within `wait`.
    fn index_timeout(&self, wait: Duration) -> io::Error {
        io::Error::new(
            io::ErrorKind::TimedOut,
            format!(
                "{} (map disk {}): the index did not answer within {} ms",
                self.label,
                self.id,
                wait.as_millis()
            ),
        )
    }

    /// The error of an index that is not read because its disk failed.
    fn index_failed(&self) -> io::Error {
        io::Error::other(format!(
            "{} (map disk {}) failed: its index is not read",
            self.label, self.id
        ))
    }

    /// Runs `f` on the disk's index, off the async runtime. A failed disk's index is not read:
    /// on a pulled disk its file system is gone and every read of it fails, and what a failed
    /// disk holds is rebuilt from the others anyway.
    ///
    /// Within [`INDEX_WAIT`], as [`ShardDisk::lookup`] is within its own: a disk that hangs on a
    /// page-in keeps the connection, and a pass that waits for it is told after that long, not
    /// after as long as the kernel retries. The disk is looked at again once the connection is
    /// won: the probe may have failed it while this waited.
    async fn on_index<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Index) -> io::Result<T> + Send + 'static,
    ) -> io::Result<T> {
        if self.status.failed.load(Ordering::Relaxed) {
            return Err(self.index_failed());
        }
        let run = async move {
            let ix = self.lookup.clone().lock_owned().await;
            if self.status.failed.load(Ordering::Relaxed) {
                return Err(self.index_failed());
            }
            tokio::task::spawn_blocking(move || f(&ix))
                .await
                .map_err(io::Error::other)?
        };
        match tokio::time::timeout(INDEX_WAIT, run).await {
            Ok(r) => r,
            Err(_) => Err(self.index_timeout(INDEX_WAIT)),
        }
    }

    fn stats(&self) -> DiskStats {
        let s = &self.status;
        let free = self.budget.available_permits() as u64;
        let used = u64::from(self.budget_total).saturating_sub(free);
        DiskStats {
            disk: self.id,
            label: self.label.clone(),
            failed: s.failed.load(Ordering::Relaxed),
            full: s.full.load(Ordering::Relaxed),
            queued_bytes: ByteSize::new(used.saturating_mul(BUDGET_UNIT)),
            queued_peak_bytes: ByteSize::new(s.queued_peak_bytes.load(Ordering::Relaxed)),
            puts: s.puts.load(Ordering::Relaxed),
            written_bytes: ByteSize::new(s.bytes.load(Ordering::Relaxed)),
            batches: s.batches.load(Ordering::Relaxed),
            index_on_hdd: self.index_on_hdd,
            opened: self.opened,
            read: self.reader.stats(),
            burnin: self.burnin_refusal(),
            shards: self.shards.load(Ordering::Relaxed).checked_sub(1),
        }
    }
}

impl Drop for ShardDisk {
    fn drop(&mut self) {
        // without a sender the writer thread ends after the batch it is on
        drop(self.jobs.lock().unwrap_or_else(|p| p.into_inner()).take());
        let handle = self.writer.lock().unwrap_or_else(|p| p.into_inner()).take();
        if let Some(h) = handle {
            if h.join().is_err() {
                log::error!(target: "azlin::disk", "{}: the writer thread panicked", self.label);
            }
        }
    }
}

/// The disk's budget in units: at least one, at most what a semaphore holds.
fn budget_units(queue_bytes: u64) -> u32 {
    let units = (queue_bytes / BUDGET_UNIT).max(1);
    u32::try_from(units).unwrap_or(u32::MAX >> 4)
}

/// A needle's units of the budget, at most all of them (a budget smaller than one needle still
/// lets one through at a time).
fn needle_units(len: u32, total: u32) -> u32 {
    let units = shard_needle_size(len).div_ceil(BUDGET_UNIT);
    u32::try_from(units)
        .unwrap_or(u32::MAX)
        .clamp(1, total.max(1))
}

/// Writes the copy of the index at `from` to `to`: into a new file through a connection of its
/// own, synced, then renamed over the old copy, so a crash leaves the old copy or the new one.
fn copy_index_file(from: &Path, to: &Path, cfg: IndexConfig) -> io::Result<u64> {
    let tmp = to.with_file_name(format!("{INDEX_COPY}.new"));
    index::remove(&tmp)?;
    let ix = Index::open_reader(from, cfg)?;
    ix.copy_to(&tmp)?;
    drop(ix);
    std::fs::File::open(&tmp)?.sync_all()?;
    crate::util::durable::rename_synced(&tmp, to)?;
    Ok(std::fs::metadata(to)?.len())
}

/// Puts the disk's index copy at `copy` in place of the lost or broken index at `path` (which
/// [`Index::open`] has just replaced with an empty one, `fresh`). Returns the index and whether
/// the copy was usable; when it was not, the index is empty and is rebuilt from the volumes.
fn from_copy(
    fresh: Index,
    copy: &Path,
    path: &Path,
    cfg: IndexConfig,
    label: &str,
) -> io::Result<(Index, bool)> {
    drop(fresh);
    index::remove(path)?;
    crate::util::durable::DurableFile::new(path).replace_with_copy_of(copy)?;
    let (ix, rebuild) = Index::open(path, cfg)?;
    if rebuild {
        crate::event!(
            log::Level::Error,
            "shard_index",
            "{label}: the index copy {} is broken too; rebuilding the index from the volumes",
            copy.display()
        );
        return Ok((ix, false));
    }
    crate::event!(
        log::Level::Warn,
        "shard_index",
        "{label}: the index was lost or broken; restored from its copy, catching up with the \
         volumes written since"
    );
    Ok((ix, true))
}

/// One read of the probe: what the chaos faults say about the disk, then the file itself.
fn probe_read(faults: &Faults, label: &str, path: &Path) -> io::Result<()> {
    if let Some(e) = faults.read_error(label) {
        return Err(e);
    }
    if let Some(wait) = faults.io_delay(label) {
        std::thread::sleep(wait);
    }
    if let Some(e) = faults.read_fault(label, path, 0, ALIGN) {
        return Err(e);
    }
    volume::read_uncached(path).map(|_| ())
}

/// Checks that the disk in `shard_dir` is map disk `id`, or makes it so on first use.
fn check_identity(shard_dir: &Path, id: u32) -> io::Result<()> {
    let path = shard_dir.join(DISK_ID_FILE);
    match crate::util::safe_fs::read_regular_string(&path, 64) {
        Ok(text) => {
            let held: u32 = text.trim().parse().map_err(|_| {
                io::Error::other(format!("{}: {text:?} is not a disk id", path.display()))
            })?;
            if held != id {
                return Err(io::Error::other(format!(
                    "{} holds the shards of map disk {held}, not of disk {id}",
                    shard_dir.display()
                )));
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            crate::util::durable::DurableFile::new(&path).replace(id.to_string().as_bytes())
        }
        Err(e) => Err(e),
    }
}

/// The node's shard disks.
pub struct ShardStore {
    /// The open disks by map id.
    disks: RwLock<BTreeMap<u32, Arc<ShardDisk>>>,
    /// The node key: it signs the receipts. The map lists its public half for this server.
    key: SigningKey,
    /// The chaos test hooks, shared with every disk's writer and reader.
    faults: Arc<Faults>,
    /// How the disks are kept.
    cfg: ShardConfig,
    /// Asked before a shard is removed; every disk's writer has it too.
    ask: AskDelete,
    /// Disks taken out of service, until their last holder dropped them: a disk is never opened
    /// again while its old writer thread may still append to the same files.
    detached: Mutex<BTreeMap<u32, Weak<ShardDisk>>>,
    /// One [`ShardStore::attach`] at a time, so two never open the same disk at once.
    attaching: Mutex<()>,
    /// Failed disks a rejoin took out of service and could not open again, with their spec, so
    /// the next rejoin can try; the overlay counts them failed.
    lost: Mutex<BTreeMap<u32, DiskSpec>>,
    /// Disks whose open still runs on a thread of its own ([`ShardStore::open_shared`]): known,
    /// so no second open of them starts, and served once their open ends.
    opening: Mutex<BTreeSet<u32>>,
    /// Disks whose open FAILED (at the start, in a late open or in an attach) and that are not open
    /// now, with why: a map disk the store was given and does not serve. Not [`ShardStore::known`]
    /// (the node's look for map disks goes on opening them) but away for the delete queues'
    /// sweeps ([`ShardStore::not_serving`], X-DELTA-NODE-DATA-8).
    unopened: Mutex<BTreeMap<u32, String>>,
    /// Notified when a read took out a shard it found bad: the PG engine's run waits on it, so
    /// the group is rebuilt (or its chunk fetched from the off-site copy) at once instead of at
    /// the next pass.
    pub damaged: tokio::sync::Notify,
    /// The shards reads met I/O errors on, by disk, until the scrub's next step takes them
    /// ([`ShardStore::take_unread`], X-NODE3-L-1).
    unread: Mutex<BTreeMap<u32, Vec<Unread>>>,
}

impl ShardStore {
    /// Opens every disk of `specs`. A disk that cannot be opened (another map id, a broken file
    /// system) is left out with a `shard_disk` event; when none of several opens, that is an
    /// error. No disks at all is fine: the map lists none for this server yet. `ask` is asked before
    /// any shard is removed.
    pub fn open_asking(
        specs: Vec<DiskSpec>,
        key: SigningKey,
        faults: Arc<Faults>,
        cfg: ShardConfig,
        ask: AskDelete,
    ) -> io::Result<ShardStore> {
        let mut disks = BTreeMap::new();
        let mut errors = Vec::new();
        let mut unopened = BTreeMap::new();
        let sign_pubkey = azlin_proto::b64(key.verifying_key().as_bytes());
        for spec in &specs {
            match ShardDisk::open(spec, &cfg, faults.clone(), ask.clone()) {
                Ok(d) => {
                    if let Some(why) = d.check_burnin(cfg.burnin, &sign_pubkey) {
                        log::warn!(target: "azlin::shard_disk", "map disk {} ({}) takes no shards: {why}", spec.id, d.label);
                    }
                    disks.insert(spec.id, Arc::new(d));
                }
                Err(e) => {
                    crate::event!(
                        log::Level::Error,
                        "shard_disk",
                        "map disk {} at {}: {e}; left out",
                        spec.id,
                        spec.dir.display()
                    );
                    errors.push(format!("disk {}: {e}", spec.id));
                    unopened.insert(spec.id, e.to_string());
                }
            }
        }
        if disks.is_empty() && !specs.is_empty() {
            return Err(io::Error::other(format!(
                "no shard disk could be opened: {}",
                errors.join("; ")
            )));
        }
        Ok(ShardStore {
            disks: RwLock::new(disks),
            key,
            faults,
            cfg,
            ask,
            detached: Mutex::new(BTreeMap::new()),
            attaching: Mutex::new(()),
            lost: Mutex::new(BTreeMap::new()),
            opening: Mutex::new(BTreeSet::new()),
            unopened: Mutex::new(unopened),
            damaged: tokio::sync::Notify::new(),
            unread: Mutex::new(BTreeMap::new()),
        })
    }

    /// [`ShardStore::open_asking`] for a store without a cluster map. Only the tests have one: a node
    /// that opened its disks this way would delete during a dispute.
    #[cfg(test)]
    pub fn open(
        specs: Vec<DiskSpec>,
        key: SigningKey,
        faults: Arc<Faults>,
        cfg: ShardConfig,
    ) -> io::Result<ShardStore> {
        Self::open_asking(specs, key, faults, cfg, AskDelete::always())
    }

    /// Whether something may be deleted now ([`AskDelete`]). The writers ask by themselves; this is for
    /// what removes files beside them, and for a caller that can save itself the work.
    pub fn may_delete(&self) -> MayDelete {
        self.ask.now()
    }

    /// The question itself, for a job that works on a disk while the store has it closed.
    pub fn ask(&self) -> &AskDelete {
        &self.ask
    }

    /// [`ShardStore::open_asking`] for the node: every disk opens on a thread of its own, side by side.
    /// The store starts with the disks that are open within [`OPEN_READY`]; each slower one (an
    /// index rebuilt from its volumes) joins it when its open ends, and until then it is
    /// [`ShardStore::known`], so nothing opens it a second time. One slow disk no longer keeps
    /// every disk of the server closed, and the caller's thread is the only one that waits.
    pub fn open_shared(
        specs: Vec<DiskSpec>,
        key: SigningKey,
        faults: Arc<Faults>,
        cfg: ShardConfig,
        ask: AskDelete,
    ) -> io::Result<Arc<ShardStore>> {
        Self::open_shared_within(specs, key, faults, cfg, ask, OPEN_READY)
    }

    /// [`ShardStore::open_shared`], waiting `ready` (instead of [`OPEN_READY`]) for the slow
    /// disks before it starts with the open ones.
    pub fn open_shared_within(
        specs: Vec<DiskSpec>,
        key: SigningKey,
        faults: Arc<Faults>,
        cfg: ShardConfig,
        ask: AskDelete,
        ready: Duration,
    ) -> io::Result<Arc<ShardStore>> {
        let (tx, rx) = std::sync::mpsc::channel::<(DiskSpec, io::Result<ShardDisk>)>();
        for spec in &specs {
            let (tx, spec, faults, ask) = (tx.clone(), spec.clone(), faults.clone(), ask.clone());
            std::thread::Builder::new()
                .name(format!("open-disk{}", spec.id))
                .spawn(move || {
                    let opened = ShardDisk::open(&spec, &cfg, faults, ask);
                    // the receiver is gone only when the node is: nothing waits for the disk
                    let _ = tx.send((spec, opened));
                })?;
        }
        drop(tx);
        let mut waiting: BTreeSet<u32> = specs.iter().map(|s| s.id).collect();
        let mut ended = Vec::new();
        let until = Instant::now() + ready;
        while !waiting.is_empty() {
            match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok((spec, opened)) => {
                    waiting.remove(&spec.id);
                    ended.push((spec, opened));
                }
                Err(_) => break,
            }
        }
        let store = Arc::new(ShardStore::open_asking(Vec::new(), key, faults, cfg, ask)?);
        let mut errors = Vec::new();
        for (spec, opened) in ended {
            if let Err(e) = store.take_opened(&spec, opened) {
                errors.push(e);
            }
        }
        if waiting.is_empty() {
            if store.disk_ids().is_empty() && !specs.is_empty() {
                return Err(io::Error::other(format!(
                    "no shard disk could be opened: {}",
                    errors.join("; ")
                )));
            }
            return Ok(store);
        }
        crate::event!(
            log::Level::Warn,
            "shard_disk",
            "map disks {waiting:?} are still opening after {} s (an index rebuilt from its \
             volumes); the store starts with the {} open ones, and each joins when it is ready",
            ready.as_secs(),
            store.disk_ids().len()
        );
        *store.opening.lock().unwrap_or_else(|p| p.into_inner()) = waiting;
        let late = store.clone();
        std::thread::Builder::new()
            .name("open-disks-late".into())
            .spawn(move || {
                // ends once the last open's thread has sent its disk
                for (spec, opened) in rx {
                    if late.take_opened(&spec, opened).is_ok() {
                        crate::event!(
                            log::Level::Warn,
                            "shard_disk",
                            "map disk {} ({}) is open after all and serves",
                            spec.id,
                            spec.dir.display()
                        );
                    }
                    late.opening
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .remove(&spec.id);
                }
            })?;
        Ok(store)
    }

    /// Serves a disk whose open ended, judged by its burn-in marker, or leaves it out with a
    /// `shard_disk` event; the error names the disk that did not open.
    fn take_opened(&self, spec: &DiskSpec, opened: io::Result<ShardDisk>) -> Result<(), String> {
        match opened {
            Ok(d) => {
                let sign_pubkey = azlin_proto::b64(self.key.verifying_key().as_bytes());
                if let Some(why) = d.check_burnin(self.cfg.burnin, &sign_pubkey) {
                    log::warn!(target: "azlin::shard_disk", "map disk {} ({}) takes no shards: {why}", spec.id, d.label);
                }
                self.disks
                    .write()
                    .unwrap_or_else(|p| p.into_inner())
                    .insert(spec.id, Arc::new(d));
                self.unopened
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(&spec.id);
                Ok(())
            }
            Err(e) => {
                crate::event!(
                    log::Level::Error,
                    "shard_disk",
                    "map disk {} at {}: {e}; left out",
                    spec.id,
                    spec.dir.display()
                );
                self.unopened
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .insert(spec.id, e.to_string());
                Err(format!("disk {}: {e}", spec.id))
            }
        }
    }

    pub fn faults(&self) -> &Arc<Faults> {
        &self.faults
    }

    /// The map ids of the open disks.
    pub fn disk_ids(&self) -> Vec<u32> {
        self.disks
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .keys()
            .copied()
            .collect()
    }

    /// The map ids of the open disks that have not failed: the ones the repair, the scrub and
    /// the index copies work on.
    pub fn serving_ids(&self) -> Vec<u32> {
        self.disks
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .filter(|d| !d.status.failed.load(Ordering::Relaxed))
            .map(|d| d.id)
            .collect()
    }

    /// The map ids of the disks the store knows and does not serve now: detached, being opened,
    /// lost on a failed rejoin, or whose open failed and has not been retried successfully, of
    /// those the map still has on this server (`placed`: the disks in or draining,
    /// [`crate::s3d::disks::placed_on`]; none while there is no map, and then every one counts). A
    /// disk the map has taken out is not away: a replaced disk gets a new id, and the old one stayed
    /// in `lost` for the life of the process, so every sweep of the delete queues was a dirty one and
    /// its rows were held for the full 30 days (X-DELTA-NODE-DATA-7). A disk that is open and failed
    /// is not among them (the pass over it fails and makes the sweep dirty by itself); one whose open
    /// failed IS: it was in none of the sets, so a sweep that ran while a placed disk was not there at
    /// all counted as a whole one, its queue rows ended 24 hours later, and the shards of everything
    /// deleted meanwhile stayed on the disk when it came back (X-DELTA-NODE-DATA-8). A sweep of the
    /// delete queues that ran while any was away is not a whole one (REVIEW28 B3-3 step 2).
    pub fn not_serving(&self, placed: Option<&[u32]>) -> Vec<u32> {
        let mut ids: BTreeSet<u32> = BTreeSet::new();
        ids.extend(
            self.detached
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .keys()
                .copied(),
        );
        ids.extend(
            self.lost
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .keys()
                .copied(),
        );
        ids.extend(
            self.opening
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .iter()
                .copied(),
        );
        ids.extend(
            self.unopened
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .keys()
                .copied(),
        );
        ids.into_iter()
            .filter(|id| !self.has_disk(*id) && placed.is_none_or(|p| p.contains(id)))
            .collect()
    }

    /// Whether map disk `id` is open and failed.
    pub fn is_failed(&self, id: u32) -> bool {
        self.disk(id)
            .is_some_and(|d| d.status.failed.load(Ordering::Relaxed))
    }

    /// Whether the store has map disk `id`: open, or taken out of service on purpose until it
    /// is opened again (a compaction's disk, a returning disk being opened, one whose rejoin
    /// failed). A disk closed for good (out of the map, wiped for a burn-in) is not.
    pub fn known(&self, id: u32) -> bool {
        self.has_disk(id)
            || self
                .detached
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains_key(&id)
            || self
                .lost
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains_key(&id)
            || self
                .opening
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains(&id)
    }

    /// Whether map disk `id` is one of the open disks.
    pub fn has_disk(&self, id: u32) -> bool {
        self.disks
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .contains_key(&id)
    }

    fn disk(&self, id: u32) -> Option<Arc<ShardDisk>> {
        self.disks
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(&id)
            .cloned()
    }

    /// The disk `id`, or every disk when none is named.
    fn disks_for(&self, id: Option<u32>) -> Vec<Arc<ShardDisk>> {
        let disks = self.disks.read().unwrap_or_else(|p| p.into_inner());
        match id {
            Some(id) => disks.get(&id).cloned().into_iter().collect(),
            None => disks.values().cloned().collect(),
        }
    }

    /// The disks a read of `id` asks: that disk even when it failed (what it holds is read as
    /// long as it can be), or, when none is named, every disk that has not failed: a failed
    /// disk may hang, and the shard is read from the other positions instead.
    fn readable_for(&self, id: Option<u32>) -> Vec<Arc<ShardDisk>> {
        let mut disks = self.disks_for(id);
        if id.is_none() {
            disks.retain(|d| !d.status.failed.load(Ordering::Relaxed));
        }
        disks
    }

    /// Stores one shard on the disk the request names and returns its receipt, signed after the
    /// shard is synced. A repeat of a stored shard with the same bytes gets the receipt again.
    pub async fn put(&self, req: &PutShard, payload: Bytes) -> Result<Receipt, PutError> {
        let disk = self.disk(req.disk).ok_or(PutError::UnknownDisk)?;
        if let Some(why) = disk.burnin_refusal() {
            return Err(PutError::NotBurnedIn(why));
        }
        if let Some(e) = self.faults.refused_write() {
            return Err(PutError::Busy(e.to_string()));
        }
        let len = u32::try_from(payload.len())
            .ok()
            .filter(|l| *l <= MAX_SHARD_LEN)
            .ok_or_else(|| PutError::Bad("the shard is longer than a chunk".into()))?;
        let header = ShardHeader {
            flags: 0,
            pos: req.key.pos,
            k: req.k,
            m: req.m,
            len,
            bucket: req.bucket,
            chunk: req.key.chunk,
            chunk_len: req.chunk_len,
            epoch: req.epoch,
            pg: req.key.pg,
            written_at: crate::util::now(),
            blake3: req.blake3,
            chunk_blake3: req.chunk_blake3,
        };
        if let Some(why) = header.problem() {
            return Err(PutError::Bad(why.into()));
        }
        if disk.status.failed.load(Ordering::Relaxed) {
            return Err(PutError::Busy("the disk failed".into()));
        }
        // hashing a shard takes a while; it runs on the blocking pool, off the async runtime
        let bytes = payload.clone();
        let (hash, table) = tokio::task::spawn_blocking(move || {
            (*blake3::hash(&bytes).as_bytes(), block_hashes(&bytes))
        })
        .await
        .map_err(|e| PutError::Busy(e.to_string()))?;
        if hash != req.blake3 {
            return Err(PutError::Bad("the bytes do not match their BLAKE3".into()));
        }
        let units = needle_units(len, disk.budget_total);
        let permit = disk
            .take_budget(units, self.cfg.queue_wait)
            .await
            .map_err(PutError::Busy)?;
        let (reply, answer) = oneshot::channel();
        let job = Job::Put {
            header,
            table,
            payload,
            permit,
            reply,
        };
        disk.send(job).map_err(|e| PutError::Busy(e.into()))?;
        let entry = answer
            .await
            .map_err(|_| PutError::Busy("the disk's writer stopped".into()))??;
        let receipt = self.receipt(disk.id, &entry);
        // signed and not yet sent: a crash here leaves a durable shard nobody has a receipt for
        self.faults
            .crash_point("after_receipt")
            .map_err(|e| PutError::Busy(e.to_string()))?;
        Ok(receipt)
    }

    /// The receipt for a stored shard, signed now.
    fn receipt(&self, disk: u32, e: &Entry) -> Receipt {
        Receipt {
            epoch: e.epoch,
            bucket: e.bucket,
            chunk: e.key.chunk,
            pos: e.key.pos,
            disk,
            len: e.len,
            blake3: e.blake3,
            sig: [0; 64],
        }
        .signed(&self.key)
    }

    /// Reads a shard, or `range` (offset, length) of it, from disk `disk` or from any disk.
    pub async fn get(
        &self,
        disk: Option<u32>,
        key: &ShardKey,
        range: Option<(u32, u32)>,
    ) -> Result<(ShardInfo, Bytes), GetError> {
        let mut busy = None;
        let mut unreadable = None;
        let mut corrupt = false;
        for d in self.readable_for(disk) {
            let entry = match d.lookup(key).await {
                Ok(Some(e)) => e,
                Ok(None) => continue,
                Err(e) => {
                    busy = Some(format!("the index of disk {}: {e}", d.id));
                    continue;
                }
            };
            let (at, len, check) = match range {
                None => {
                    let len = shard_payload_at(entry.len) + u64::from(entry.len);
                    let check = Check::Whole {
                        chunk: key.chunk,
                        pos: key.pos,
                        len: entry.len,
                        blake3: entry.blake3,
                    };
                    (entry.offset, len, check)
                }
                Some((off, 0)) if off <= entry.len => {
                    return Ok((info(d.id, &entry, None), Bytes::new()));
                }
                Some((off, n)) => {
                    let Some(plan) = range_plan(entry.offset, entry.len, &entry.blocks, off, n)
                    else {
                        return Err(GetError::Bad(format!(
                            "{n} bytes at {off} of a shard of {}",
                            entry.len
                        )));
                    };
                    plan
                }
            };
            let mut read = d
                .reader
                .read_full(entry.volume, at, len, check.clone())
                .await;
            if matches!(read, Err(ReadError::Corrupt(_))) {
                // once more, from the device: bytes that fail their check twice are bad on the
                // disk, not in passing. A second buffered read of the same cached pages could not
                // tell (REVIEW28 B6-6): the pages are dropped first.
                read = d.reader.read_full_fresh(entry.volume, at, len, check).await;
                if matches!(read, Err(ReadError::Corrupt(_))) {
                    self.take_out(&d, key, &entry).await;
                }
            }
            match read {
                Ok(r) => return Ok((info(d.id, &entry, r.header.as_ref()), r.bytes)),
                Err(ReadError::Corrupt(_)) => corrupt = true,
                Err(ReadError::Io(e)) => {
                    unreadable = Some(format!("disk {}: {e}", d.id));
                    // one failed read is nobody's verdict (the copy stays), but it is a doubt the scrub's next
                    // step settles - three looks from the device, then unlisted when they all fail - not
                    // one that waits for the next deep run, up to four weeks off (X-NODE3-L-1)
                    self.note_unread(&d, key, &entry, &e);
                }
                Err(e) => busy = Some(format!("disk {}: {e}", d.id)),
            }
        }
        if corrupt {
            Err(GetError::Corrupt)
        } else if let Some(why) = unreadable {
            Err(GetError::Unreadable(why))
        } else if let Some(why) = busy {
            Err(GetError::Busy(why))
        } else {
            Err(GetError::Missing)
        }
    }

    /// A read of the shard `key` (the row `entry`) on `d` met the I/O error `why`: kept for the scrub's next step
    /// ([`ShardStore::take_unread`]), once per place, at most [`UNREAD_HINTS_MAX`] a disk.
    fn note_unread(&self, d: &ShardDisk, key: &ShardKey, entry: &Entry, why: &io::Error) {
        let mut all = self.unread.lock().unwrap_or_else(|p| p.into_inner());
        let hints = all.entry(d.id).or_default();
        let known = hints
            .iter()
            .any(|h| h.key == *key && h.volume == entry.volume && h.offset == entry.offset);
        if known || hints.len() >= UNREAD_HINTS_MAX {
            return;
        }
        hints.push(Unread {
            key: *key,
            volume: entry.volume,
            offset: entry.offset,
            len: entry.len,
            blake3: entry.blake3,
            why: why.to_string(),
        });
    }

    /// The shards reads met I/O errors on, from disk `disk`, since the last call: the scrub's next step
    /// looks at them (X-NODE3-L-1). They are forgotten here.
    pub fn take_unread(&self, disk: u32) -> Vec<Unread> {
        self.unread
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&disk)
            .unwrap_or_default()
    }

    /// Takes out a shard a read found bad twice ([`ShardStore::forget`]: its needle void, its
    /// row gone), so it reads as missing and its group's digest drops it, and wakes the PG
    /// engine ([`ShardStore::damaged`]) to rebuild it.
    async fn take_out(&self, d: &ShardDisk, key: &ShardKey, entry: &Entry) {
        let place = (entry.volume, entry.offset);
        match self
            .forget_at(d.id, key, Some(entry.blake3), place)
            .await
        {
            Ok(true) => self.damaged.notify_one(),
            Ok(false) => {}
            // the cap on bad-shard take-outs is used up: the writer's event said so once, the read
            // answers Corrupt and is served from the other shards
            Err(e) if e.kind() == io::ErrorKind::QuotaExceeded => {
                log::debug!(target: "azlin::shard_corrupt", "{}: {e}", d.label);
            }
            Err(e) => crate::event!(
                log::Level::Error,
                "shard_corrupt",
                "{}: shard {} of chunk {} in group {} fails its check and could not be taken out:                  {e}",
                d.label,
                key.pos,
                azlin_proto::hex(&key.chunk),
                key.pg
            ),
        }
    }

    /// A fresh receipt for the shard under `key` if disk `disk` (or any disk that has not
    /// failed) holds it. An index that cannot answer does not stop the others from being asked;
    /// its error comes back only when no disk had the shard.
    pub async fn has(&self, disk: Option<u32>, key: &ShardKey) -> io::Result<Option<Receipt>> {
        let mut failed = None;
        for d in self.readable_for(disk) {
            match d.lookup(key).await {
                Ok(Some(e)) => return Ok(Some(self.receipt(d.id, &e))),
                Ok(None) => {}
                Err(e) => failed = Some(e),
            }
        }
        match failed {
            Some(e) => Err(e),
            None => Ok(None),
        }
    }

    /// A page of the live shards of `pg` on disk `disk`, in (chunk, position) order.
    pub async fn list_pg(
        &self,
        disk: u32,
        pg: u32,
        after: Option<([u8; 16], u8)>,
        limit: u32,
    ) -> io::Result<ListReply> {
        let d = self
            .disk(disk)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such disk"))?;
        let (entries, more) = d.on_index(move |ix| ix.list_pg(pg, after, limit)).await?;
        let entries = entries
            .into_iter()
            .map(|e| ListEntry {
                chunk: e.key.chunk,
                pos: e.key.pos,
                bucket: e.bucket,
                len: e.len,
                blake3: e.blake3,
                epoch: e.epoch,
            })
            .collect();
        Ok(ListReply { entries, more })
    }

    /// The digest of `pg`'s live shards on disk `disk`.
    pub async fn digest(&self, disk: u32, pg: u32) -> io::Result<PgDigest> {
        let d = self
            .disk(disk)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such disk"))?;
        d.on_index(move |ix| ix.digest(pg)).await
    }

    /// Deletes the live shard under `key` on disk `disk` (a tombstone, synced); false when there
    /// was none.
    pub async fn delete(&self, disk: u32, key: &ShardKey) -> io::Result<bool> {
        let d = self
            .disk(disk)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such disk"))?;
        let permit = d
            .take_budget(1, self.cfg.queue_wait)
            .await
            .map_err(io::Error::other)?;
        let (reply, answer) = oneshot::channel();
        d.send(Job::Delete {
            key: *key,
            permit,
            reply,
        })
        .map_err(io::Error::other)?;
        answer
            .await
            .map_err(|_| io::Error::other("the disk's writer stopped"))?
    }

    /// The live shard under `key` on disk `disk` is bad (a scrub or a check found its bytes
    /// wrong): its needle is marked void and its row dropped, so it reads as absent and the
    /// repair rebuilds it. With `blake3`, only a shard with those bytes is forgotten. False when
    /// no such shard was live.
    pub async fn forget(
        &self,
        disk: u32,
        key: &ShardKey,
        blake3: Option<[u8; 32]>,
    ) -> io::Result<bool> {
        self.take_shard_out(disk, key, blake3, false, None).await
    }

    /// [`ShardStore::forget`] for a shard found bad at a place: `needle` is its (volume, offset),
    /// as the scrub's finding and the read that failed know them. Only the needle there
    /// is voided. A late forget used to find a live row under the same key and hash and void it,
    /// though it was the good copy a rebuild had written meanwhile (REVIEW28 B6-5); it finds the
    /// row has moved now and answers false. The caller's read is one read: the writer reads the
    /// needle again from the device before it voids it, answers false when that read is whole
    /// and an error (the shard is kept) when it cannot be made (X-DELTA-NODE2-1).
    pub async fn forget_at(
        &self,
        disk: u32,
        key: &ShardKey,
        blake3: Option<[u8; 32]>,
        needle: (u32, u64),
    ) -> io::Result<bool> {
        self.take_shard_out(disk, key, blake3, false, Some(needle))
            .await
    }

    /// A stray copy of the shard under `key` on disk `disk` whose home holds the same bytes now
    /// (`blake3`): taken out as [`ShardStore::forget`] does, but as the normal end of a move, not
    /// as a bad shard (no event, nothing to rebuild).
    pub async fn drop_moved(
        &self,
        disk: u32,
        key: &ShardKey,
        blake3: [u8; 32],
    ) -> io::Result<bool> {
        self.take_shard_out(disk, key, Some(blake3), true, None)
            .await
    }

    async fn take_shard_out(
        &self,
        disk: u32,
        key: &ShardKey,
        blake3: Option<[u8; 32]>,
        moved: bool,
        needle: Option<(u32, u64)>,
    ) -> io::Result<bool> {
        let key = *key;
        self.ask_writer(disk, move |permit, reply| Job::Forget {
            key,
            blake3,
            moved,
            at: needle,
            permit,
            reply,
        })
        .await
    }

    /// The shard under `key` on disk `disk`, whose needle lies at `needle` (volume, offset) with hash
    /// `blake3`, could not be read in all the looks of [`volume::settle_unread`] (X-DELTA-NODE3-1):
    /// its row is dropped, so it reads as absent, its group's digest drops it and the repair rebuilds
    /// the position at its home from the other five; the PG engine is woken for it
    /// ([`ShardStore::damaged`]). The needle is NOT voided - its header and its bytes stay, so a disk
    /// that answers again loses nothing by it. True when the row was dropped; false when no such row
    /// was live (it moved, or was deleted, meanwhile); an error of kind `QuotaExceeded` when the
    /// disk's cap on shards taken out is used up (the caller's next round finds the shard again).
    pub async fn unlist_at(
        &self,
        disk: u32,
        key: &ShardKey,
        blake3: [u8; 32],
        needle: (u32, u64),
    ) -> io::Result<bool> {
        let key = *key;
        let unlisted = self
            .ask_writer(disk, move |permit, reply| Job::Unlist {
                key,
                blake3,
                place: needle,
                permit,
                reply,
            })
            .await?;
        if unlisted {
            self.damaged.notify_one();
        }
        Ok(unlisted)
    }

    /// Hands the job `make` builds (given the budget it holds and where its answer goes) to disk
    /// `disk`'s writer thread and waits for its answer: the one way a take-out of a shard reaches it.
    async fn ask_writer(
        &self,
        disk: u32,
        make: impl FnOnce(tokio::sync::OwnedSemaphorePermit, oneshot::Sender<io::Result<bool>>) -> Job,
    ) -> io::Result<bool> {
        let d = self
            .disk(disk)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such disk"))?;
        let permit = d
            .take_budget(1, self.cfg.queue_wait)
            .await
            .map_err(io::Error::other)?;
        let (reply, answer) = oneshot::channel();
        d.send(make(permit, reply)).map_err(io::Error::other)?;
        answer
            .await
            .map_err(|_| io::Error::other("the disk's writer stopped"))?
    }

    /// Forgets the rows of volume `volume` of disk `disk` when its file is gone from the disk, so
    /// its shards read as missing and their groups rebuild them; returns how many live shards
    /// were there (0 when the file is there after all).
    pub async fn forget_volume(&self, disk: u32, volume: u32) -> io::Result<u64> {
        let d = self
            .disk(disk)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such disk"))?;
        let permit = d
            .take_budget(1, self.cfg.queue_wait)
            .await
            .map_err(io::Error::other)?;
        let (reply, answer) = oneshot::channel();
        d.send(Job::ForgetVolume {
            volume,
            permit,
            reply,
        })
        .map_err(io::Error::other)?;
        answer
            .await
            .map_err(|_| io::Error::other("the disk's writer stopped"))?
    }

    /// Asks the kernel to read the shard under `key` into the page cache now: an object read
    /// that streams calls it for the chunks after the one it reads.
    pub async fn prefetch(&self, disk: u32, key: &ShardKey) {
        // only a hint: never worth a failed disk's time
        let Some(d) = self
            .disk(disk)
            .filter(|d| !d.status.failed.load(Ordering::Relaxed))
        else {
            return;
        };
        match d.lookup(key).await {
            Ok(Some(e)) => {
                let len = shard_payload_at(e.len) + u64::from(e.len);
                d.reader.prefetch(e.volume, e.offset, len);
            }
            Ok(None) => {}
            Err(e) => log::debug!(target: "azlin::disk", "{}: prefetch: {e}", d.label),
        }
    }

    /// Writes a copy of disk `disk`'s index into the disk's shard directory and returns its size.
    ///
    /// The indexes of a server's disks share its one SSD. When it fails, each index comes back
    /// from this copy and the volumes written since, in minutes, instead of from a walk over every
    /// needle of the disk (about a day for a full 16 TB disk). The node takes a copy every hour;
    /// it costs a sequential write of the index (about 2 GB for a full disk).
    pub async fn copy_index(&self, disk: u32) -> io::Result<u64> {
        let d = self
            .disk(disk)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such disk"))?;
        let from = d.index_path.clone();
        let to = d.shard_dir.join(INDEX_COPY);
        let cfg = IndexConfig { ..self.cfg.index };
        tokio::task::spawn_blocking(move || copy_index_file(&from, &to, cfg))
            .await
            .map_err(io::Error::other)?
    }

    /// [`ShardStore::copy_index`] for every disk, one after the other; a failure is an event and
    /// the next disk goes on.
    pub async fn copy_indexes(&self) {
        for id in self.serving_ids() {
            if let Err(e) = self.copy_index(id).await {
                crate::event!(
                    log::Level::Error,
                    "shard_index",
                    "map disk {id}: the index copy failed: {e}"
                );
            }
        }
    }

    /// Why disk `id` takes no shards (no valid burn-in marker of this node); None when it may.
    pub fn burnin_refusal(&self, id: u32) -> Option<String> {
        match self.disk(id) {
            Some(d) => d.burnin_refusal(),
            None => Some("no such disk on this server".into()),
        }
    }

    /// Marks the disk under `label` failed, as a failed write or sync does: it takes no more
    /// shards, still serves what it holds, and the PG engine's overlay takes it out. A chaos
    /// test's `mark_disk_failed` comes here. False when no open disk has that label.
    pub fn mark_failed(&self, label: &str) -> bool {
        let found = self
            .disks
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .find(|d| d.label == label)
            .cloned();
        match found {
            Some(d) => {
                d.status.fail(&d.label, "marked failed by a test");
                true
            }
            None => false,
        }
    }

    /// Fails disk `id` for `why` and reports it ([`DiskStatus::fail`]); true when this call
    /// failed it, false when it had failed already or is not open.
    pub fn fail_disk(&self, id: u32, why: &str) -> bool {
        self.disk(id).is_some_and(|d| d.status.fail(&d.label, why))
    }

    /// Probes every open disk that has not failed, in parallel, each within `wait`, and fails
    /// the ones that cannot be read or do not answer in time. Returns the disks this probe failed,
    /// with why. A disk that dies while nothing writes to it is noticed here; the writer notices
    /// one only at its next write.
    pub async fn probe(&self, wait: Duration) -> Vec<(u32, String)> {
        let disks: Vec<Arc<ShardDisk>> = self
            .disks_for(None)
            .into_iter()
            .filter(|d| !d.status.failed.load(Ordering::Relaxed))
            .collect();
        let probes = disks.iter().map(|d| d.probe(self.faults.clone(), wait));
        let results = futures::future::join_all(probes).await;
        let mut out = Vec::new();
        for (d, res) in disks.iter().zip(results) {
            if let Err(why) = res {
                if d.status
                    .fail(&d.label, &format!("the liveness probe failed: {why}"))
                {
                    out.push((d.id, why));
                }
            }
        }
        out
    }

    /// Reads disk `id`'s burn-in marker again (a burn-in passed, or a new one removed it) and
    /// returns the refusal that holds now.
    pub fn recheck_burnin(&self, id: u32) -> Option<String> {
        let Some(d) = self.disk(id) else {
            return Some("no such disk on this server".into());
        };
        let sign_pubkey = azlin_proto::b64(self.key.verifying_key().as_bytes());
        d.check_burnin(self.cfg.burnin, &sign_pubkey)
    }

    /// Counts the live shards of every disk that serves, for the status (`disks[].shards`). A
    /// disk whose index cannot be read keeps its last count.
    pub async fn count_shards(&self) {
        for d in self.disks_for(None) {
            match d.on_index(|ix| ix.live_shards()).await {
                Ok(n) => d.shards.store(n.saturating_add(1), Ordering::Relaxed),
                Err(e) => log::debug!(target: "azlin::shard_disk", "{}: not counted: {e}", d.label),
            }
        }
    }

    /// Disk `id`'s live shards, counted now (and kept for the status).
    pub async fn live_shards(&self, id: u32) -> io::Result<u64> {
        let d = self
            .disk(id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such disk"))?;
        let n = d.on_index(|ix| ix.live_shards()).await?;
        d.shards.store(n.saturating_add(1), Ordering::Relaxed);
        Ok(n)
    }

    /// Bytes of live shards on disk `id`: what a drain must still move before the disk is empty.
    pub async fn live_bytes(&self, id: u32) -> io::Result<u64> {
        let d = self
            .disk(id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such disk"))?;
        d.on_index(|ix| {
            Ok(ix
                .volumes()?
                .iter()
                .fold(0u64, |sum, v| sum.saturating_add(v.live)))
        })
        .await
    }

    /// Stops serving disk `id` (its writer and readers end once the last request on it is
    /// answered); false when it was not open. A drained disk that goes out, or one a burn-in
    /// wipes, is closed first.
    pub fn close(&self, id: u32) -> bool {
        self.disks
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&id)
            .is_some()
    }

    pub fn stats(&self) -> Vec<DiskStats> {
        self.disks
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .map(|d| d.stats())
            .collect()
    }

    /// Disk `disk`'s index as text, row by row ([`Index::dump`]): a rebuild is checked against it.
    pub async fn index_dump(&self, disk: u32) -> io::Result<Vec<u8>> {
        let d = self
            .disk(disk)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such disk"))?;
        d.on_index(|ix| ix.dump()).await
    }

    /// Disk `disk`'s index in short: the rows of its dump ([`Index::dump`]) and the BLAKE3
    /// (hex) of it. An index rebuilt from the needles has the same; it reads the whole index,
    /// so it is asked for on demand (`POST /admin/pg/index`), never by the status.
    ///
    /// The dump streams into the hash through a reader connection of its own: nothing holds it
    /// whole, and the disk's lookups never wait for it (K7-7: one Vec of 4-6 GB for 10M shards,
    /// built under the lookup mutex).
    pub async fn index_digest(&self, disk: u32) -> io::Result<(u64, String)> {
        let d = self
            .disk(disk)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such disk"))?;
        if d.status.failed.load(Ordering::Relaxed) {
            return Err(io::Error::other(format!(
                "{} (map disk {}) failed: its index is not read",
                d.label, d.id
            )));
        }
        let (path, cfg) = (d.index_path.clone(), IndexConfig { ..self.cfg.index });
        tokio::task::spawn_blocking(move || {
            let ix = Index::open_reader(&path, cfg)?;
            let mut out = DigestWriter::default();
            ix.dump_to(&mut out)?;
            Ok((out.lines, azlin_proto::hex(out.hash.finalize().as_bytes())))
        })
        .await
        .map_err(io::Error::other)?
    }

    /// The digests of many placement groups on disk `disk`, in the order asked (at most
    /// [`MAX_DIGESTS`]).
    pub async fn digests(&self, disk: u32, pgs: Vec<u32>) -> io::Result<Vec<PgDigest>> {
        if pgs.len() > MAX_DIGESTS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} placement groups, at most {MAX_DIGESTS}", pgs.len()),
            ));
        }
        let d = self
            .disk(disk)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such disk"))?;
        d.on_index(move |ix| pgs.iter().map(|pg| ix.digest(*pg)).collect())
            .await
    }

    /// What disk `disk` holds under each key, in the order asked (at most [`MAX_PEEK`]): a live
    /// shard, a deleted one, or nothing.
    pub async fn peek(&self, disk: u32, keys: Vec<ShardKey>) -> io::Result<Vec<Held>> {
        if keys.len() > MAX_PEEK {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} keys, at most {MAX_PEEK}", keys.len()),
            ));
        }
        let d = self
            .disk(disk)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such disk"))?;
        d.on_index(move |ix| {
            keys.iter()
                .map(|k| {
                    Ok(match ix.get(k)? {
                        None => Held::Absent,
                        Some(e) if e.dead => Held::Dead { blake3: e.blake3 },
                        Some(e) => Held::Live {
                            len: e.len,
                            blake3: e.blake3,
                            epoch: e.epoch,
                            written_at: e.written_at,
                        },
                    })
                })
                .collect()
        })
        .await
    }

    /// Disk `disk`'s volumes as its index knows them.
    pub async fn volumes(&self, disk: u32) -> io::Result<Vec<VolumeRow>> {
        let d = self
            .disk(disk)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such disk"))?;
        d.on_index(|ix| ix.volumes()).await
    }

    /// What disk `disk` was opened from.
    pub fn spec(&self, disk: u32) -> Option<DiskSpec> {
        self.disk(disk).map(|d| d.spec.clone())
    }

    /// Disk `disk`'s shard directory and index file, for the scrub's own read-only scans.
    pub fn paths(&self, disk: u32) -> Option<(PathBuf, PathBuf)> {
        self.disk(disk)
            .map(|d| (d.shard_dir.clone(), d.index_path.clone()))
    }

    /// How the disks are kept.
    pub fn config(&self) -> ShardConfig {
        self.cfg
    }

    /// Takes disk `disk` out of service: from now on it is not found by puts, gets, lists or
    /// digests. The caller gets the open disk back; requests still running hold it until they
    /// end, and its writer thread stops when the last holder drops it. None when the disk is not
    /// open.
    pub fn detach(&self, disk: u32) -> Option<Arc<ShardDisk>> {
        let d = self
            .disks
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&disk)?;
        self.detached
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(disk, Arc::downgrade(&d));
        Some(d)
    }

    /// Whether disk `disk`, taken out of service, is still held by a request or its writer.
    pub fn closing(&self, disk: u32) -> bool {
        self.detached
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&disk)
            .is_some_and(|w| w.strong_count() > 0)
    }

    /// Opens a disk again after [`ShardStore::detach`] (or a new one): it catches up with its
    /// volumes as on start. A disk that is open already is refused.
    pub fn attach(&self, spec: &DiskSpec) -> io::Result<()> {
        let _one = self.attaching.lock().unwrap_or_else(|p| p.into_inner());
        if self.closing(spec.id) {
            return Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                format!("map disk {} is still closing", spec.id),
            ));
        }
        if self.has_disk(spec.id) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("map disk {} is open already", spec.id),
            ));
        }
        if self
            .opening
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(&spec.id)
        {
            return Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                format!("map disk {} is still opening", spec.id),
            ));
        }
        let d = match ShardDisk::open(spec, &self.cfg, self.faults.clone(), self.ask.clone()) {
            Ok(d) => d,
            Err(e) => {
                // away for the sweeps of the delete queues until an attach opens it
                // (X-DELTA-NODE-DATA-8)
                self.unopened
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .insert(spec.id, e.to_string());
                return Err(e);
            }
        };
        // judged by its marker as when the store opened, or it would refuse every shard
        let sign_pubkey = azlin_proto::b64(self.key.verifying_key().as_bytes());
        if let Some(why) = d.check_burnin(self.cfg.burnin, &sign_pubkey) {
            log::warn!(target: "azlin::shard_disk", "map disk {} ({}) takes no shards: {why}", spec.id, d.label);
        }
        let mut disks = self.disks.write().unwrap_or_else(|p| p.into_inner());
        if disks.contains_key(&spec.id) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("map disk {} was opened meanwhile", spec.id),
            ));
        }
        disks.insert(spec.id, Arc::new(d));
        drop(disks);
        self.detached
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&spec.id);
        self.unopened
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&spec.id);
        Ok(())
    }

    /// Takes back failed disk `id` once it answers again: the same disk, re-seated or its cable
    /// fixed. Its id file must read (through the fault layer, as the probe's read) and name this
    /// map disk, so a mount point left empty is never adopted and no id is written into it.
    /// Then the failed instance is taken out of service and the disk opened again from the same
    /// spec, as at start: its burn-in marker judged, its index kept, taken from its copy or
    /// rebuilt from the needles, a torn tail cut. `wait` bounds the check and the wait for the
    /// failed instance's last request; the open itself runs to its end on the blocking pool (a
    /// rebuilt index takes a while on a full disk). A disk whose open failed is not open and is
    /// tried again by the next call.
    pub async fn rejoin(self: &Arc<Self>, id: u32, wait: Duration) -> Result<(), String> {
        let spec = match self.disk(id) {
            Some(d) if d.status.failed.load(Ordering::Relaxed) => d.spec.clone(),
            Some(_) => return Err(format!("map disk {id} has not failed")),
            None => self
                .lost
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(&id)
                .cloned()
                .ok_or_else(|| format!("map disk {id} is not a disk of this store"))?,
        };
        let label = spec
            .dir
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("disk{id}"));
        let id_file = volume::shard_dir(&spec.dir).join(DISK_ID_FILE);
        let faults = self.faults.clone();
        let check = tokio::task::spawn_blocking(move || -> Result<(), String> {
            let at = id_file.display().to_string();
            probe_read(&faults, &label, &id_file).map_err(|e| format!("{at}: {e}"))?;
            let text = crate::util::safe_fs::read_regular_string(&id_file, 64)
                .map_err(|e| format!("{at}: {e}"))?;
            match text.trim().parse::<u32>() {
                Ok(held) if held == id => Ok(()),
                Ok(held) => Err(format!(
                    "{at} names map disk {held}: this is another disk, not disk {id}"
                )),
                Err(_) => Err(format!("{at}: {text:?} is not a disk id")),
            }
        });
        match tokio::time::timeout(wait, check).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(why))) => return Err(why),
            Ok(Err(e)) => return Err(format!("map disk {id}: the check's thread: {e}")),
            Err(_) => {
                return Err(format!(
                    "map disk {id} did not answer within {} ms",
                    wait.as_millis()
                ))
            }
        }
        // dropping the disk joins its writer thread: off the async threads
        let held = self.detach(id);
        if let Err(e) = tokio::task::spawn_blocking(move || drop(held)).await {
            log::warn!(target: "azlin::shard_disk", "map disk {id}: closing: {e}");
        }
        let until = tokio::time::Instant::now() + wait;
        while self.closing(id) {
            if tokio::time::Instant::now() >= until {
                self.lost
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .insert(id, spec);
                return Err(format!(
                    "map disk {id}: its failed instance is still in use after {} ms; the next \
                     rescan opens it",
                    wait.as_millis()
                ));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let store = self.clone();
        let again = spec.clone();
        let opened = tokio::task::spawn_blocking(move || store.attach(&again))
            .await
            .map_err(|e| format!("map disk {id}: the open's thread: {e}"))
            .and_then(|r| r.map_err(|e| format!("map disk {id}: {e}")));
        let mut lost = self.lost.lock().unwrap_or_else(|p| p.into_inner());
        match opened {
            Ok(()) => {
                lost.remove(&id);
                Ok(())
            }
            Err(why) => {
                lost.insert(id, spec);
                Err(why)
            }
        }
    }

    /// Lets go of failed disk `id`: takes it out of service and waits (at most `wait`) until its
    /// last request and its writer have dropped every file they held on it, so the file system
    /// under a pulled disk can go and the returning disk be mounted in its place. It stays as
    /// good as failed for the overlay, and [`ShardStore::rejoin`] opens it again. A disk that has
    /// not failed is refused.
    pub async fn release(&self, id: u32, wait: Duration) -> Result<(), String> {
        let spec = match self.disk(id) {
            Some(d) if d.status.failed.load(Ordering::Relaxed) => d.spec.clone(),
            Some(_) => return Err(format!("map disk {id} has not failed")),
            None => return Ok(()),
        };
        self.lost
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(id, spec);
        // dropping the disk joins its writer thread: off the async threads
        let held = self.detach(id);
        if let Err(e) = tokio::task::spawn_blocking(move || drop(held)).await {
            log::warn!(target: "azlin::shard_disk", "map disk {id}: closing: {e}");
        }
        let until = tokio::time::Instant::now() + wait;
        while self.closing(id) {
            if tokio::time::Instant::now() >= until {
                return Err(format!(
                    "map disk {id}: requests still hold it after {} ms",
                    wait.as_millis()
                ));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Ok(())
    }

    /// Failed disks out of service ([`ShardStore::release`], or a [`ShardStore::rejoin`] whose
    /// open failed): as good as failed for the overlay until a rejoin opens them.
    pub fn lost_ids(&self) -> Vec<u32> {
        self.lost
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .keys()
            .copied()
            .collect()
    }

    /// Where the shard under `key` is on disk `disk`: its volume file, offset and length.
    #[cfg(test)]
    pub async fn locate(&self, disk: u32, key: &ShardKey) -> io::Result<(PathBuf, u64, u32)> {
        let d = self
            .disk(disk)
            .ok_or_else(|| io::Error::other("no such disk"))?;
        let e = d
            .lookup(key)
            .await?
            .ok_or_else(|| io::Error::other("no such shard"))?;
        Ok((volume::volume_path(&d.shard_dir, e.volume), e.offset, e.len))
    }
}

/// What a get tells about the shard it read; the chunk's length and hash come from the header,
/// which only a whole-shard read reads.
fn info(disk: u32, e: &Entry, header: Option<&ShardHeader>) -> ShardInfo {
    ShardInfo {
        disk,
        bucket: e.bucket,
        epoch: e.epoch,
        k: e.k,
        m: e.m,
        len: e.len,
        blake3: e.blake3,
        chunk_len: header.map(|h| h.chunk_len),
        chunk_blake3: header.map(|h| h.chunk_blake3),
        written_at: azlin_proto::units::UnixSecs::new(e.written_at),
        header_epoch: header.map(|h| h.epoch),
    }
}

#[cfg(test)]
#[path = "pg_tests.rs"]
mod pg_tests;

#[cfg(test)]
#[path = "ask_test.rs"]
mod ask_test;

/// What opening a disk recovered, for the `store_recovered` event: needles a crash left past the
/// index's end, torn ones marked void, volumes closed at a break; none after a clean stop or for
/// a new, empty disk.
fn recovery_note(rebuild: bool, found: &recover::Recovered) -> Option<String> {
    if found.needles == 0
        && found.voided == 0
        && found.unreadable == 0
        && found.short == 0
        && found.left_out.get() == 0
        && found.dirty.is_empty()
        && !found.torn_tail
        && found.forgotten == 0
    {
        return None;
    }
    let what = if rebuild {
        "the index was rebuilt from the volumes"
    } else {
        "the index caught up with the volumes after an unclean stop"
    };
    Some(format!(
        "{what}: {} needles indexed, {} torn ones marked void, {} volumes closed at a break{}{}{}{}{}",
        found.needles,
        found.voided,
        found.dirty.len(),
        if found.torn_tail {
            ", a torn tail cleared"
        } else {
            ""
        },
        if found.forgotten > 0 {
            format!(
                ", {} shards the index named were gone from their volumes (forgotten; the \
                 placement groups rebuild them)",
                found.forgotten
            )
        } else {
            String::new()
        },
        if found.unreadable > 0 {
            format!(
                ", {} needles the disk would not hand over left out of the index (their bytes \
                 stay; the placement groups rebuild them)",
                found.unreadable
            )
        } else {
            String::new()
        },
        if found.short > 0 {
            format!(
                ", {} needles that failed their first check and that this server was too short of \
                 file descriptors or memory to look at again left out of the index (nothing is marked \
                 on the disk: the retry of a put writes a fresh needle, and the placement groups \
                 rebuild them)",
                found.short
            )
        } else {
            String::new()
        },
        if found.left_out.get() > 0 {
            format!(
                ", up to {} bytes of volumes past a header the disk would not hand over are not \
                 indexed (those volumes are not sealed: the next open reads them from the break \
                 again)",
                found.left_out.get()
            )
        } else {
            String::new()
        }
    ))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "../../review27/shard.rs"]
mod review27;

/// What [`ShardStore::index_digest`] writes the dump into: its BLAKE3 and its lines (one row
/// each, none empty).
#[derive(Default)]
struct DigestWriter {
    hash: blake3::Hasher,
    lines: u64,
}

impl io::Write for DigestWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.hash.update(buf);
        self.lines += buf.iter().filter(|b| **b == b'\n').count() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

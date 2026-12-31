//! openraft's `RaftStateMachine` over `MetaDb`. Entries are applied in log order; snapshots are
//! made with `VACUUM INTO` and streamed as files. A node that lost its `meta.db` rejoins by
//! installing one.
//!
//! Every snapshot file is kept with its BLAKE3, the newest two of them, so a snapshot is only
//! used (served to a follower, copied off-site, restored from) when its bytes still match. When
//! meta.db does not open, fails SQLite's quick check, or was marked for recovery, it is put
//! aside and the newest verified snapshot takes its place; Raft then replays the log entries
//! after the snapshot, from whichever log copy still holds them.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use azlin_proto::outcome::{Read, ReadFailed};
use azlin_proto::raft::{RaftRequest, RaftResponse};
use azlin_regbase::MetaGroupId;
use azlin_registry::keys::KeyRows;
use openraft::storage::{RaftSnapshotBuilder, RaftStateMachine, Snapshot, SnapshotMeta};
use openraft::{EntryPayload, LogId, StorageError, StorageIOError, StoredMembership};
use rusqlite::params;

use super::db::{MetaDb, MetaError};
use super::registry::checks::Checker;
use super::registry::SqlRegistry;
use crate::s3d::keyholder::pins::Remembers;
use crate::s3d::map::MapState;
use crate::s3d::memory::cache::ObjectCache;
use crate::s3d::raft::stops::{Halt, Stops};
use crate::s3d::raft::{room, Room, TypeConfig, META_FREE_MIN};

type Entry = openraft::Entry<TypeConfig>;

#[derive(Clone)]
pub struct StateMachine {
    /// The open meta.db. Applies and reads share it; an installed snapshot replaces it under the
    /// lock.
    pub db: Arc<Mutex<MetaDb>>,
    /// meta.db's path, for the snapshot copy and for the replacement on install.
    pub db_path: PathBuf,
    /// Where the current snapshot file and its `current.json` live.
    pub snap_dir: PathBuf,
    /// A second copy of the snapshots on another device (the Raft log's mirror): with the SSD
    /// lost, meta.db comes back from here and the mirrored log replays after it.
    pub snap_mirror: Option<PathBuf>,
    /// The object cache, told of every applied entry so a name that now points elsewhere gives
    /// its blocks back ([`ObjectCache::on_applied`]); none where no cache runs (tools, tests).
    pub cache: Option<Arc<ObjectCache>>,
    /// The clones' shared fence, and this clone's place behind it: a clone the fence has passed
    /// changes meta.db no more ([`StateMachine::fenced`]).
    fence: Arc<AtomicU64>,
    epoch: u64,
    /// The connections every read goes through ([`StateMachine::read`]), never the apply's.
    readers: Arc<Readers>,
    /// One copy of a snapshot to the mirror device at a time ([`mirror_snapshot`]), whichever
    /// clone makes it.
    mirror_lock: Arc<Mutex<()>>,
    /// What keeps one entry from stopping this server for ever ([`Stops`]); none in tools and tests.
    stops: Option<Arc<Stops>>,
    /// The numbers of the metadata group's keys, on the disks of the server ([`Remembers`]): raised there before an entry
    /// or a snapshot that raises them counts here; none in tools and tests.
    pins: Option<Arc<dyn Remembers>>,
    /// What the orders of the registry are checked with. Every connection to meta.db has this one, so
    /// a team that one of them has read is there for the others.
    checker: Arc<Checker>,
}

/// How long one read of meta.db may run before SQLite stops it ([`StateMachine::read`]). The
/// reads answer requests and rounds; none may hold a worker for longer (K7).
pub const READ_BUDGET: std::time::Duration = std::time::Duration::from_secs(2);

/// How many reads of meta.db run at once; more wait for a free connection.
const READERS: usize = 4;

/// The reader connections of one meta.db, opened when first used. An installed snapshot
/// closes them all while it replaces meta.db, so no reader keeps reading the replaced file.
struct Readers {
    slots: Vec<Mutex<Option<MetaDb>>>,
    next: std::sync::atomic::AtomicUsize,
}

impl Readers {
    fn new() -> Readers {
        Readers {
            slots: (0..READERS).map(|_| Mutex::new(None)).collect(),
            next: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// A free reader connection: the first slot, from a rotating start, that nobody holds. When
    /// all are held the wait is bounded by `budget`, never by the longest read ahead on one slot
    /// (REVIEW28 B1-6: a read took the slot its counter named and waited behind a scan that ran
    /// its two seconds while the other three sat idle).
    fn acquire(
        &self,
        budget: std::time::Duration,
    ) -> Option<std::sync::MutexGuard<'_, Option<MetaDb>>> {
        let n = self.slots.len().max(1);
        let start = self.next.fetch_add(1, Ordering::Relaxed) % n;
        let until = std::time::Instant::now() + budget;
        loop {
            for i in 0..n {
                match self.slots.get((start + i) % n)?.try_lock() {
                    Ok(g) => return Some(g),
                    Err(std::sync::TryLockError::Poisoned(p)) => return Some(p.into_inner()),
                    Err(std::sync::TryLockError::WouldBlock) => {}
                }
            }
            if std::time::Instant::now() >= until {
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// Every slot locked and emptied; the guards keep any reader from opening meta.db again
    /// until they drop.
    fn close_all(&self) -> Vec<std::sync::MutexGuard<'_, Option<MetaDb>>> {
        self.slots
            .iter()
            .map(|s| {
                let mut g = s.lock().unwrap_or_else(|p| p.into_inner());
                *g = None;
                g
            })
            .collect()
    }
}

/// A read's answer when meta.db could not be read at all (no reader connection opened): the
/// failure in the read's own error type, never a default (RF2).
pub trait Unread {
    fn unread(why: String) -> Self;
}

impl<T> Unread for Read<T> {
    fn unread(why: String) -> Self {
        Read::Failed(why)
    }
}

impl<T> Unread for Result<T, MetaError> {
    fn unread(why: String) -> Self {
        Err(MetaError::Unread(why))
    }
}

impl<T> Unread for Result<T, ReadFailed> {
    fn unread(why: String) -> Self {
        Err(ReadFailed(why))
    }
}

impl<T> Unread for Result<T, String> {
    fn unread(why: String) -> Self {
        Err(why)
    }
}

use crate::util::durable::{rename_synced, DurableFile};

/// Tests: the meta.db whose next snapshot install fails at its rename over meta.db (R35, as root
/// too, where a read-only directory does not stop the rename). Keyed by the path, so a test
/// running beside it never sees the fault.
#[cfg(test)]
pub(crate) static FAIL_INSTALL_AT: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Tests: the mirror directory whose next snapshot copy waits for the test (REVIEW28 B5-2: the
/// copy of an installed snapshot must not hold the readers and the apply). The copy blocks until
/// a message arrives, the sender is dropped, or 30 s have passed. Keyed by the mirror path; fires
/// once.
#[cfg(test)]
pub(crate) static MIRROR_GATE: Mutex<Option<(PathBuf, std::sync::mpsc::Receiver<()>)>> =
    Mutex::new(None);

/// Blocks at the gate [`MIRROR_GATE`] holds for `mirror`, if it holds one.
#[cfg(test)]
fn wait_at_mirror_gate(mirror: &Path) {
    let gate = {
        let mut g = MIRROR_GATE.lock().unwrap_or_else(|p| p.into_inner());
        if g.as_ref().is_some_and(|(p, _)| p == mirror) {
            g.take()
        } else {
            None
        }
    };
    if let Some((_, rx)) = gate {
        let _ = rx.recv_timeout(std::time::Duration::from_secs(30));
    }
}

/// Whether the install over `db_path` fails now (taking the fault: it fires once).
#[cfg(test)]
fn fail_install_here(db_path: &Path) -> bool {
    let mut at = FAIL_INSTALL_AT.lock().unwrap_or_else(|p| p.into_inner());
    if at.as_deref() == Some(db_path) {
        *at = None;
        return true;
    }
    false
}

/// Tests: the meta.db whose next snapshot install renames the received file into place and then
/// fails to open it (ENOSPC on its first write, R35's last case). Keyed by the path; fires once.
#[cfg(test)]
pub(crate) static FAIL_OPEN_AFTER_INSTALL_AT: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Whether the open after the install's rename over `db_path` fails now (taking the fault).
#[cfg(test)]
fn fail_open_after_install_here(db_path: &Path) -> bool {
    let mut at = FAIL_OPEN_AFTER_INSTALL_AT
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if at.as_deref() == Some(db_path) {
        *at = None;
        return true;
    }
    false
}

fn io_err<E: std::fmt::Display>(e: E) -> std::io::Error {
    std::io::Error::other(e.to_string())
}

fn enc<T: serde::Serialize>(v: &T) -> std::io::Result<Vec<u8>> {
    postcard::to_allocvec(v).map_err(io_err)
}

fn dec<T: for<'a> serde::Deserialize<'a>>(b: &[u8]) -> std::io::Result<T> {
    postcard::from_bytes(b).map_err(io_err)
}

/// A snapshot id as this code makes them (`<leader id>-<index>`, `empty`): letters, digits and
/// dashes, at most 64, not starting with a dash. The id comes from the leader, so it is checked and
/// kept in `current.json`, and never used as a path.
pub fn valid_snapshot_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('-')
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The file a snapshot is kept in, named from its last log index alone (never from the leader's
/// id).
pub fn snapshot_file(meta: &SnapshotMeta<u64, openraft::BasicNode>) -> String {
    match &meta.last_log_id {
        Some(l) => format!("snap-{}.db", l.index),
        None => "snap-empty.db".into(),
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct SnapInfo {
    /// The snapshot's log id, membership and id.
    meta: SnapshotMeta<u64, openraft::BasicNode>,
    /// Its file name in `snap_dir` ([`snapshot_file`]).
    file: String,
    /// Hex BLAKE3 of the file when it was made; none for snapshots from before hashes (they are
    /// never counted as verified).
    #[serde(default)]
    blake3: Option<String>,
    /// When this node cut the snapshot, by its clock: what the off-site copy ages it by, never the
    /// time it went up (X-DELTA-OFFSITE4-3). None for one from before the field and for one
    /// installed from the leader, whose cut this node did not see.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cut_at: Option<azlin_proto::units::UnixSecs<azlin_proto::units::NodeClock>>,
}

/// What an installed snapshot leaves for the copy to the mirror: the file it was kept in and its info.
type Kept = (PathBuf, SnapInfo);

/// The newest snapshot's info in `snap_dir`.
const CURRENT: &str = "current.json";
/// The one before it, kept as a second copy.
const PREVIOUS: &str = "previous.json";
/// A file in meta.db's directory that asks the next start to restore meta.db from the newest
/// verified snapshot (`/admin/meta/recover` writes it; it is removed when used).
pub const RECOVER_FILE: &str = "RECOVER";

/// How meta.db came up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetaOpened {
    /// It opened and passed the quick check.
    Kept,
    /// It was broken or marked, and this verified snapshot took its place.
    Restored {
        snapshot: String,
        index: Option<u64>,
    },
    /// It was broken and no verified snapshot was there: it starts empty, and the broken file is
    /// kept aside. Raft replays the whole log if it still holds it; otherwise restore meta from
    /// the off-site copy.
    Fresh { kept_aside: Option<PathBuf> },
}

/// A snapshot whose bytes still match their hash: what the off-site copy uploads and a restore
/// starts from.
#[derive(Debug, Clone)]
pub struct VerifiedSnapshot {
    /// The file.
    pub path: PathBuf,
    /// The last log index it holds.
    pub index: Option<u64>,
    /// Hex BLAKE3 of the file.
    pub blake3: String,
    /// When this node cut it ([`SnapInfo::cut_at`]); none when it did not see the cut.
    pub cut_at: Option<azlin_proto::units::UnixSecs<azlin_proto::units::NodeClock>>,
}

/// Hex BLAKE3 of a file, read in 1 MiB pieces. Each piece is progress of the start's step, when the
/// hash is made at start (`start_progress`): the hash of a snapshot of tens of GB takes minutes,
/// and the step's budget counts from the last piece (X-DELTA-NODE-INIT-2).
pub fn file_blake3(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(buf.get(..n).unwrap_or_default());
        crate::s3d::status::start_progress();
    }
    Ok(azlin_proto::hex(h.finalize().as_bytes()))
}

/// How many steps SQLite takes between two reports of progress while it checks a database
/// ([`quick_check_file`]): its check calls the progress handler once per page it walks (and the
/// interpreter once per instruction where it does not), so a thousand is a few MB of the file, a
/// report every few hundredths of a second on a disk that reads 100 MB/s.
const CHECK_PROGRESS_EVERY_OPS: std::ffi::c_int = 1_000;

/// What SQLite's quick check says about a database file: empty when it is sound, the problems
/// otherwise (a file that does not open is one problem). The check of a big file is one statement
/// that runs for minutes: it reports progress to the start's step every
/// [`CHECK_PROGRESS_EVERY_OPS`] steps (X-DELTA-NODE-INIT-2).
pub fn quick_check_file(path: &Path) -> Vec<String> {
    quick_check_file_every(path, CHECK_PROGRESS_EVERY_OPS)
}

/// [`quick_check_file`] reporting progress every `every_ops` steps (a test's own).
fn quick_check_file_every(path: &Path, every_ops: std::ffi::c_int) -> Vec<String> {
    let run = || -> rusqlite::Result<Vec<String>> {
        // read and write, as the node opens it: a read-only open cannot read a WAL database
        // without its WAL index
        let mut c = crate::util::sqlite::open(path)?;
        // never interrupts (returns false): it only says the check is getting somewhere
        c.progress_handler(
            every_ops,
            Some(|| {
                crate::s3d::status::start_progress();
                false
            }),
        )?;
        let mut st = c.prepare("pragma quick_check")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect()
    };
    match run() {
        Ok(rows) => rows.into_iter().filter(|r| r != "ok").collect(),
        Err(e) => vec![e.to_string()],
    }
}

fn read_info(p: &Path) -> Option<SnapInfo> {
    let bytes = std::fs::read(p).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Records a new snapshot as current; the current one becomes the previous, and snapshot files
/// neither names are removed.
fn rotate_snapshots(snap_dir: &Path, info: &SnapInfo) -> std::io::Result<()> {
    if let Some(old) = read_info(&snap_dir.join(CURRENT)) {
        if old.file != info.file {
            crate::util::durable::DurableFile::new(snap_dir.join(PREVIOUS))
                .replace(&serde_json::to_vec(&old).map_err(io_err)?)?;
        }
    }
    crate::util::durable::DurableFile::new(snap_dir.join(CURRENT))
        .replace(&serde_json::to_vec(info).map_err(io_err)?)?;
    let keep: Vec<String> = [CURRENT, PREVIOUS]
        .iter()
        .filter_map(|f| read_info(&snap_dir.join(f)))
        .map(|i| i.file)
        .collect();
    for e in std::fs::read_dir(snap_dir)?.flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if n.starts_with("snap-") && !keep.contains(&n) {
            if let Err(err) = std::fs::remove_file(e.path()) {
                log::warn!(target: "azlin::raft_snapshot", "an old snapshot {n} stays: {err}");
            }
        }
    }
    Ok(())
}

/// Copies a new snapshot to the mirror device and records it there as current. A failure is an
/// event, not an error: the snapshot on the SSD stands, the mirror catches up with the next one.
/// One copy at a time (`one`): each rotates the mirror's pointers and deletes the snapshot files
/// they do not name, so two together could delete the file the other is about to name. An
/// installed snapshot is copied after the answer of its chunk ([`StateMachine::install_snapshot`]),
/// where a snapshot being built can meet it.
fn mirror_snapshot(mirror: Option<&Path>, file: &Path, info: &SnapInfo, one: &Mutex<()>) {
    let Some(m) = mirror else {
        return;
    };
    let _one = one.lock().unwrap_or_else(|p| p.into_inner());
    #[cfg(test)]
    wait_at_mirror_gate(m);
    let res = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(m)?;
        DurableFile::new(m.join(&info.file)).replace_with_copy_of(file)?;
        rotate_snapshots(m, info)
    })();
    if let Err(e) = res {
        crate::event!(
            log::Level::Error,
            "meta_corrupt",
            "the snapshot {} was not copied to the mirror {}: {e}",
            info.file,
            m.display()
        );
    }
}

/// The last log index a meta.db file applied, read without opening it for the state machine.
fn applied_index(db_path: &Path) -> Option<u64> {
    let c = crate::util::sqlite::open(db_path).ok()?;
    let b: Vec<u8> = c
        .query_row(
            "select value from sm_meta where key = 'last_applied'",
            [],
            |r| r.get(0),
        )
        .ok()?;
    let id: Option<LogId<u64>> = postcard::from_bytes(&b).ok()?;
    id.map(|l| l.index)
}

/// The snapshot `info_file` names, if its file is there and matches its hash.
fn verify_info(snap_dir: &Path, info_file: &str) -> Option<(SnapInfo, VerifiedSnapshot)> {
    let info = read_info(&snap_dir.join(info_file))?;
    let want = info.blake3.clone()?;
    let path = snap_dir.join(&info.file);
    match file_blake3(&path) {
        Ok(got) if got == want => Some((
            info.clone(),
            VerifiedSnapshot {
                path,
                index: info.meta.last_log_id.map(|l| l.index),
                blake3: got,
                cut_at: info.cut_at,
            },
        )),
        Ok(_) => {
            crate::event!(
                log::Level::Error,
                "meta_corrupt",
                "snapshot {} no longer matches its hash; it is not used",
                path.display()
            );
            None
        }
        Err(_) => None,
    }
}

impl StateMachine {
    pub fn open(db_path: &Path, snap_dir: &Path) -> std::io::Result<StateMachine> {
        // a full disk keeps its kind: the start says so ([`open_error`])
        let db = MetaDb::open(db_path).map_err(meta_io)?;
        std::fs::create_dir_all(snap_dir)?;
        Ok(StateMachine {
            checker: db.checker.clone(),
            db: Arc::new(Mutex::new(db)),
            db_path: db_path.to_path_buf(),
            snap_dir: snap_dir.to_path_buf(),
            snap_mirror: None,
            cache: None,
            fence: Arc::new(AtomicU64::new(0)),
            epoch: 0,
            readers: Arc::new(Readers::new()),
            mirror_lock: Arc::new(Mutex::new(())),
            stops: None,
            pins: None,
        })
    }

    /// The clone a new Raft core gets after the old one stopped: every clone before it applies
    /// and installs nothing more (a batch the old core's worker still had queued would otherwise
    /// apply after the new core read where meta.db stands: twice), and one that is applying now
    /// ends before this returns.
    pub async fn fenced(&self) -> StateMachine {
        let epoch = self.fence.fetch_add(1, Ordering::SeqCst).saturating_add(1);
        let db = self.db.clone();
        // an apply holding the lock ends first; any after it sees the new epoch
        let _ = tokio::task::spawn_blocking(move || {
            drop(db.lock().unwrap_or_else(|p| p.into_inner()));
        })
        .await;
        StateMachine {
            epoch,
            ..self.clone()
        }
    }

    /// Why this clone may not change meta.db: a newer one took its place ([`Self::fenced`]).
    fn fenced_off(&self) -> Option<std::io::Error> {
        (self.fence.load(Ordering::SeqCst) != self.epoch).then(|| {
            io_err("this state machine was replaced when the Raft core started again; it changes nothing more")
        })
    }

    /// Tells `cache` of every entry this state machine applies.
    pub fn with_cache(mut self, cache: Arc<ObjectCache>) -> StateMachine {
        self.cache = Some(cache);
        self
    }

    /// Asks `stops` before each entry: one that stopped this server three times is left alone.
    pub fn with_stops(mut self, stops: Arc<Stops>) -> StateMachine {
        self.stops = Some(stops);
        self
    }

    /// What this server knows about entries that stopped it. `None` in tools and tests, which have no files beside meta.db.
    #[must_use]
    pub fn stops(&self) -> Option<&Stops> {
        self.stops.as_deref()
    }

    /// Has `pins` write the numbers of the group's keys down before the entry that raised them counts.
    pub fn with_pins(mut self, pins: Arc<impl Remembers + 'static>) -> StateMachine {
        self.pins = Some(pins);
        self
    }

    /// Believes the registry only while it follows the root key that `maps` starts from. A server is opened with it
    /// ([`StateMachine::open_checked`]), so that no server can forget it.
    pub(super) fn with_maps(self, maps: Arc<MapState>) -> StateMachine {
        self.checker.compare_with(maps);
        self
    }

    /// Keeps every new snapshot also in `dir` (another device).
    pub fn with_snapshot_mirror(mut self, dir: &Path) -> StateMachine {
        self.snap_mirror = Some(dir.to_path_buf());
        self
    }

    /// The apply's own connection, for tests. Everything else reads through
    /// [`StateMachine::read`]: a read under this mutex held up every apply for its length (K7-1,
    /// K7-3, K7-8: elections at scale).
    #[cfg(test)]
    pub fn lock(&self) -> std::sync::MutexGuard<'_, MetaDb> {
        self.db.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// `f` over one consistent state of meta.db, on the blocking pool, through a reader
    /// connection (never the apply's mutex), stopped after [`READ_BUDGET`] (RF9).
    pub async fn read<T: Unread + Send + 'static>(
        &self,
        f: impl FnOnce(&MetaDb) -> T + Send + 'static,
    ) -> T {
        self.read_within(READ_BUDGET, f).await
    }

    /// [`StateMachine::read`] with its own budget (a scan an operator asked for).
    pub async fn read_within<T: Unread + Send + 'static>(
        &self,
        budget: std::time::Duration,
        f: impl FnOnce(&MetaDb) -> T + Send + 'static,
    ) -> T {
        let me = self.clone();
        match tokio::task::spawn_blocking(move || me.read_blocking(budget, f)).await {
            Ok(v) => v,
            Err(e) => T::unread(format!("the read of meta.db did not finish: {e}")),
        }
    }

    /// [`StateMachine::read`] for code on the blocking pool already (never on a runtime worker).
    pub fn read_blocking<T: Unread>(
        &self,
        budget: std::time::Duration,
        f: impl FnOnce(&MetaDb) -> T,
    ) -> T {
        let Some(mut conn) = self.readers.acquire(budget) else {
            return T::unread(format!(
                "every reader connection of meta.db stayed busy for {} ms",
                budget.as_millis()
            ));
        };
        if conn.is_none() {
            match MetaDb::open_query_only(&self.db_path, budget) {
                Ok(db) => {
                    let checker = self.checker.clone();
                    *conn = Some(MetaDb { checker, ..db });
                }
                Err(e) => return T::unread(format!("meta.db did not open to read: {e}")),
            }
        }
        let Some(db) = conn.as_mut() else {
            return T::unread("no reader connection".into());
        };
        match db.read_within(budget, f) {
            Ok((v, stopped)) => {
                if stopped {
                    crate::event!(
                        log::Level::Warn,
                        "meta_read_budget",
                        "a read of meta.db ran past its {} ms and was stopped",
                        budget.as_millis()
                    );
                }
                v
            }
            Err(e) => {
                // a connection that cannot take the budget is not used again
                *conn = None;
                T::unread(format!("the read of meta.db could not be bounded: {e}"))
            }
        }
    }

    async fn blocking<T: Send + 'static>(
        &self,
        f: impl FnOnce(&MetaDb) -> std::io::Result<T> + Send + 'static,
    ) -> std::io::Result<T> {
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            let d = db.lock().unwrap_or_else(|p| p.into_inner());
            f(&d)
        })
        .await
        .map_err(io_err)?
    }

    fn read_applied(
        db: &MetaDb,
    ) -> std::io::Result<(
        Option<LogId<u64>>,
        StoredMembership<u64, openraft::BasicNode>,
    )> {
        let applied = db
            .meta_get("last_applied")
            .map_err(io_err)?
            .map(|b| dec::<Option<LogId<u64>>>(&b))
            .transpose()?
            .flatten();
        let membership = db
            .meta_get("membership")
            .map_err(io_err)?
            .map(|b| dec::<StoredMembership<u64, openraft::BasicNode>>(&b))
            .transpose()?
            .unwrap_or_default();
        Ok((applied, membership))
    }

    /// The current snapshot when its file still matches its hash.
    fn snapshot_info(&self) -> std::io::Result<Option<SnapInfo>> {
        Ok(verify_info(&self.snap_dir, CURRENT).map(|(info, _)| info))
    }

    /// The newest snapshot whose bytes still match their hash: the current one, else the
    /// previous one.
    pub fn verified_snapshot(&self) -> Option<VerifiedSnapshot> {
        verify_info(&self.snap_dir, CURRENT)
            .or_else(|| verify_info(&self.snap_dir, PREVIOUS))
            .map(|(_, v)| v)
    }

    /// Brings a snapshot damaged or lost on one device back from the other device's copy: each
    /// snapshot the SSD's or the mirror's info files name whose file is gone or no longer matches
    /// its hash is reported (`meta_corrupt`) and copied from the other device when that one's
    /// copy still matches (synced, then renamed into place), with a `meta_restored` event.
    /// Without a good copy it stays refused until the next snapshot replaces it. Runs at start
    /// and every hour. Returns what came back, a sentence each.
    pub fn heal_snapshots(&self) -> Vec<String> {
        let Some(mirror) = self.snap_mirror.as_deref() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        // a mirror that holds no snapshot yet (new: the files moved to another disk, or a
        // second data disk came, R01) gets the newest verified one now, not with the next
        // snapshot 50 000 entries later
        if read_info(&mirror.join(CURRENT)).is_none() {
            if let Some((info, v)) = verify_info(&self.snap_dir, CURRENT) {
                mirror_snapshot(Some(mirror), &v.path, &info, &self.mirror_lock);
                if read_info(&mirror.join(CURRENT)).is_some() {
                    let what = format!(
                        "snapshot {} copied to the new mirror {}",
                        info.file,
                        mirror.display()
                    );
                    crate::event!(log::Level::Warn, "meta_restored", "{what}");
                    out.push(what);
                }
            }
        }
        for (to, from) in [
            (self.snap_dir.as_path(), mirror),
            (mirror, self.snap_dir.as_path()),
        ] {
            for name in [CURRENT, PREVIOUS] {
                let Some(info) = read_info(&to.join(name)) else {
                    continue;
                };
                let Some(want) = info.blake3.clone() else {
                    continue;
                };
                let target = to.join(&info.file);
                let state = match file_blake3(&target) {
                    Ok(got) if got == want => continue,
                    Ok(_) => "damaged",
                    Err(_) => "missing",
                };
                // damage to a copy is found and said, whether or not it comes back: the device
                // under it may be failing
                crate::event!(
                    log::Level::Error,
                    "meta_corrupt",
                    "snapshot {} in {} is {state}",
                    info.file,
                    to.display()
                );
                let source = from.join(&info.file);
                if file_blake3(&source).ok().as_deref() != Some(want.as_str()) {
                    continue;
                }
                let copied = DurableFile::new(&target)
                    .replace_with_copy_of_marking(&source, &mut crate::s3d::status::start_progress);
                match copied {
                    Ok(()) => {
                        let what = format!(
                            "snapshot {} in {} was {state}; restored from the copy in {}",
                            info.file,
                            to.display(),
                            from.display()
                        );
                        crate::event!(log::Level::Warn, "meta_restored", "{what}");
                        out.push(what);
                    }
                    Err(e) => crate::event!(
                        log::Level::Error,
                        "meta_corrupt",
                        "snapshot {} in {} is {state} and its good copy in {} could not be put back: {e}",
                        info.file,
                        to.display(),
                        from.display()
                    ),
                }
            }
        }
        out
    }

    /// The current snapshot's last log index as its info file records it (no hashing).
    pub fn snapshot_index(&self) -> Option<u64> {
        read_info(&self.snap_dir.join(CURRENT))
            .and_then(|i| i.meta.last_log_id)
            .map(|l| l.index)
    }

    /// When this node cut the current snapshot, by its info file (no hashing). None: it came from the leader, or from an older release.
    pub fn snapshot_cut_at(&self) -> Option<azlin_proto::units::UnixSecs> {
        let info = read_info(&self.snap_dir.join(CURRENT))?;
        info.cut_at.map(azlin_proto::units::UnixSecs::on)
    }

    /// The snapshots as their info files record them (no hashing: `/admin/status` reads it).
    pub fn snapshots(&self) -> azlin_proto::admin_doc::Snapshots {
        let one = |f: &str| {
            read_info(&self.snap_dir.join(f)).map(|i| azlin_proto::admin_doc::SnapshotInfo {
                file: i.file,
                index: i.meta.last_log_id.map(|l| l.index),
                blake3: i.blake3,
            })
        };
        azlin_proto::admin_doc::Snapshots {
            current: one(CURRENT),
            previous: one(PREVIOUS),
        }
    }

    /// SQLite's quick check of meta.db through a reader of its own (the state machine keeps
    /// applying meanwhile): empty when sound.
    pub fn quick_check(&self) -> std::io::Result<Vec<String>> {
        Ok(quick_check_file(&self.db_path))
    }

    /// Opens meta.db and checks it first. One that does not open, fails the quick check, or was
    /// marked with [`RECOVER_FILE`] is put aside (`meta.db.broken-<time>`) and replaced by the
    /// newest verified snapshot.
    ///
    /// `maps` knows the root key of this server. A registry that follows another one answers no question here.
    pub fn open_checked(
        db_path: &Path,
        snap_dir: &Path,
        snap_mirror: Option<&Path>,
        log_purged: Option<u64>,
        maps: &Arc<MapState>,
    ) -> std::io::Result<(StateMachine, MetaOpened)> {
        std::fs::create_dir_all(snap_dir)?;
        let dir = db_path.parent().map(Path::to_path_buf).unwrap_or_default();
        std::fs::create_dir_all(&dir)?;
        let marker = dir.join(RECOVER_FILE);
        // a file whose stat fails is not "not there": the start refuses rather than skip a recovery the
        // operator asked for, open a meta.db unchecked, or replace one it could not look at
        // (X-DELTA-INTEGRITY3-12: `exists()` read every failed stat as absent)
        let look = |p: &Path| {
            crate::util::present::present(p).map_err(|e| {
                std::io::Error::new(
                    e.kind(),
                    format!(
                        "{}: whether it is there is not known: {e}; meta.db is neither kept nor replaced on a guess",
                        p.display()
                    ),
                )
            })
        };
        let marked = look(&marker)?;
        let db_there = look(db_path)?;
        let problems = if db_there {
            quick_check_file(db_path)
        } else {
            Vec::new()
        };
        // the log no longer holds the entries up to its purge point: a meta.db that has not
        // applied them (missing, new, or older) can only come back from a snapshot
        let applied = if db_there && problems.is_empty() {
            applied_index(db_path)
        } else {
            None
        };
        let behind = log_purged.is_some_and(|p| applied.is_none_or(|a| a < p));
        let finish = |sm: StateMachine| {
            let sm = sm.with_maps(Arc::clone(maps));
            match snap_mirror {
                Some(m) => sm.with_snapshot_mirror(m),
                None => sm,
            }
        };
        if !marked && problems.is_empty() && !behind {
            return Ok((
                finish(StateMachine::open(db_path, snap_dir)?),
                MetaOpened::Kept,
            ));
        }
        let why = if marked {
            "marked for recovery".to_string()
        } else if !problems.is_empty() {
            format!("it fails its check: {}", problems.join("; "))
        } else {
            format!(
                "behind the Raft log's purge point (applied {applied:?}, purged to {log_purged:?})"
            )
        };
        // the newest verified snapshot of either device: up to four hashes and four checks, each
        // reporting progress, and named for the status and the log (X-DELTA-NODE-INIT-2)
        crate::s3d::status::start_step("recovering meta.db: choosing a snapshot");
        let mut dirs = vec![snap_dir.to_path_buf()];
        dirs.extend(snap_mirror.map(Path::to_path_buf));
        let found = dirs
            .iter()
            .flat_map(|d| [verify_info(d, CURRENT), verify_info(d, PREVIOUS)])
            .flatten()
            .filter(|(_, v)| quick_check_file(&v.path).is_empty())
            .max_by_key(|(_, v)| v.index);
        if found.is_none() && !marked && problems.is_empty() {
            // a sound meta.db behind the log, and no snapshot: keep it; only the off-site copy's
            // snapshot can bring the entries back
            crate::event!(
                log::Level::Error,
                "meta_corrupt",
                "meta.db is {why} and no verified snapshot is here: restore meta from the off-site copy"
            );
            return Ok((
                finish(StateMachine::open(db_path, snap_dir)?),
                MetaOpened::Kept,
            ));
        }
        // put the broken file and its WAL aside: never replayed onto the restored file
        crate::s3d::status::start_step("recovering meta.db: putting the snapshot in place");
        let kept_aside = if db_there {
            let aside = dir.join(format!("meta.db.broken-{}", crate::util::now()));
            // which of the WAL and the shared memory are there is known BEFORE anything moves: a stale
            // WAL left beside the restored file would be replayed onto it, so a sidecar that cannot
            // be looked at stops the recovery with meta.db where it is, never after it was moved
            let mut sidecars = Vec::new();
            for suffix in ["-wal", "-shm"] {
                let from = PathBuf::from(format!("{}{suffix}", db_path.display()));
                if look(&from)? {
                    let to = PathBuf::from(format!("{}{suffix}", aside.display()));
                    sidecars.push((from, to));
                }
            }
            rename_synced(db_path, &aside)?;
            for (from, to) in sidecars {
                rename_synced(&from, &to)?;
            }
            Some(aside)
        } else {
            None
        };

        let opened = match found {
            Some((info, v)) => {
                DurableFile::new(db_path).replace_with_copy_of_marking(
                    &v.path,
                    &mut crate::s3d::status::start_progress,
                )?;
                crate::event!(
                    log::Level::Warn,
                    "meta_restored",
                    "meta.db was {why}; restored from snapshot {} (log index {:?}), Raft replays the entries after it",
                    info.file,
                    v.index
                );
                MetaOpened::Restored {
                    snapshot: info.file,
                    index: v.index,
                }
            }
            None => {
                crate::event!(
                    log::Level::Error,
                    "meta_corrupt",
                    "meta.db was {why} and no verified snapshot is here: it starts empty (the broken file is kept as {:?}); restore meta from the off-site copy if the log no longer holds every entry",
                    kept_aside
                );
                MetaOpened::Fresh {
                    kept_aside: kept_aside.clone(),
                }
            }
        };
        if marked {
            std::fs::remove_file(&marker)?;
        }
        Ok((finish(StateMachine::open(db_path, snap_dir)?), opened))
    }
}

/// A meta.db error as an I/O error; a full disk keeps its kind (`StorageFull`), so a snapshot
/// build waits for room instead of stopping the core.
fn meta_io(e: MetaError) -> std::io::Error {
    match &e {
        MetaError::Sql(rusqlite::Error::SqliteFailure(f, _))
            if f.code == rusqlite::ErrorCode::DiskFull =>
        {
            std::io::Error::new(std::io::ErrorKind::StorageFull, e.to_string())
        }
        _ => io_err(e),
    }
}

/// The start's open of meta.db failed with `e`: when the disk under `dir` has no room - SQLite said
/// so, or the filesystem has less than [`META_FREE_MIN`] ([`classify`]) - the error says what it is
/// and the way out. A release that adds a table to meta.db writes at its first start (SQLite needs a
/// free page for it), so on a full SSD that start fails; the node goes back to the previous release
/// (a release not promoted yet is rolled back after a few failed starts), and the upgrade can come
/// again once there is room (X-DELTA-NODE-INIT-28). Any other error is returned as it came.
pub fn open_error(dir: &Path, e: std::io::Error) -> std::io::Error {
    let e = classify(e, room(dir));
    if e.kind() != std::io::ErrorKind::StorageFull {
        return e;
    }
    std::io::Error::new(
        std::io::ErrorKind::StorageFull,
        format!(
            "{e}: the metadata disk at {} has no room for what this start writes (a release that adds a table to meta.db writes at its first start); free space there and the start goes on",
            dir.display()
        ),
    )
}

/// Whether a snapshot of `db_len` bytes fits where the snapshots go, before a byte of it is
/// written: the file's size and [`META_FREE_MIN`] in bytes, and a handful of inodes. A snapshot
/// that did not fit wrote until the disk was full, removed what it had written, waited ten
/// seconds and did it again, and each attempt took the last free bytes from meta.db's own
/// applies and the Raft log's appends (REVIEW28 B5-3). Fits where the room cannot be told.
fn snapshot_room(db_len: u64, room: Option<Room>) -> std::io::Result<()> {
    let Some(r) = room else {
        return Ok(());
    };
    let need = db_len.saturating_add(META_FREE_MIN);
    if r.bytes.get() < need || r.inodes.is_some_and(|i| i < 16) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::StorageFull,
            format!(
                "{} bytes and {} inodes free where the snapshots go, a snapshot of {db_len} bytes needs {need}",
                r.bytes.get(),
                r.inodes.map_or_else(|| "unknown".to_string(), |i| i.to_string())
            ),
        ));
    }
    Ok(())
}

/// A snapshot build's failure, as a full disk when the filesystem says it has no room: XFS (the
/// nodes' file system) answers a create on a filesystem with no free blocks with ENOSPC even
/// with inodes free, and SQLite reports that as `CannotOpen`, not `DiskFull`; the build then
/// stopped the core instead of waiting (the TR29 `building.db` failure). With room left the error
/// stays what it is: a permissions fault must not read as "disk full" for ever.
fn classify(e: std::io::Error, room: Option<Room>) -> std::io::Error {
    if e.kind() == std::io::ErrorKind::StorageFull {
        return e;
    }
    match room {
        Some(r) if r.bytes.get() < META_FREE_MIN || r.inodes == Some(0) => std::io::Error::new(
            std::io::ErrorKind::StorageFull,
            format!(
                "{e} ({} bytes and {} inodes free where the snapshots go)",
                r.bytes.get(),
                r.inodes
                    .map_or_else(|| "unknown".to_string(), |i| i.to_string())
            ),
        ),
        _ => e,
    }
}

/// One snapshot of meta.db as a file in `snap_dir`, recorded as the current one. Nothing is
/// written when it cannot fit ([`snapshot_room`]).
fn build_snapshot_file(me: &StateMachine) -> std::io::Result<SnapInfo> {
    build_snapshot_file_with(me, room)
}

/// [`build_snapshot_file`] with the room of a directory told by `room_of`: the filesystem's, or a
/// test's own (the full disk and the missing inodes of a unit test).
fn build_snapshot_file_with(
    me: &StateMachine,
    room_of: impl Fn(&Path) -> Option<Room>,
) -> std::io::Result<SnapInfo> {
    let db_len = std::fs::metadata(&me.db_path).map(|m| m.len()).unwrap_or(0);
    snapshot_room(db_len, room_of(&me.snap_dir))?;
    build_snapshot_file_in(me).map_err(|e| classify(e, room_of(&me.snap_dir)))
}

fn build_snapshot_file_in(me: &StateMachine) -> std::io::Result<SnapInfo> {
    let building = me.snap_dir.join("building.db");
    {
        let reader = MetaDb::open_reader(&me.db_path).map_err(io_err)?;
        if let Err(e) = reader.vacuum_into(&building) {
            // a cut-off copy gives its space back at once: the disk may be full
            let _ = std::fs::remove_file(&building);
            return Err(meta_io(e));
        }
    }
    let (last_log_id, last_membership) = {
        let copy = MetaDb::open_reader(&building).map_err(io_err)?;
        StateMachine::read_applied(&copy)?
    };
    let snapshot_id = match &last_log_id {
        Some(l) => format!("{}-{}", l.leader_id, l.index),
        None => "empty".into(),
    };
    let meta = SnapshotMeta {
        last_log_id,
        last_membership,
        snapshot_id,
    };
    let file = snapshot_file(&meta);
    std::fs::File::open(&building)?.sync_all()?;
    let problems = quick_check_file(&building);
    if !problems.is_empty() {
        crate::event!(
            log::Level::Error,
            "meta_corrupt",
            "a new snapshot fails its quick check ({}); meta.db itself may be damaged",
            problems.join("; ")
        );
        return Err(io_err("the snapshot fails its quick check"));
    }
    let target = me.snap_dir.join(&file);
    rename_synced(&building, &target)?;
    let info = SnapInfo {
        meta,
        file,
        blake3: Some(file_blake3(&target)?),
        cut_at: Some(azlin_proto::units::UnixSecs::new(crate::util::now())),
    };
    rotate_snapshots(&me.snap_dir, &info)?;
    mirror_snapshot(me.snap_mirror.as_deref(), &target, &info, &me.mirror_lock);
    Ok(info)
}

/// How long a snapshot that met a full disk waits before it is tried again the first time; the
/// wait doubles up to [`SNAPSHOT_FULL_WAIT_MAX`] (a try costs a `statvfs` now, not a disk-sized
/// write, but a disk that stays full is not asked every ten seconds for ever).
const SNAPSHOT_FULL_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
/// The longest wait between two tries of a snapshot that meets a full disk.
const SNAPSHOT_FULL_WAIT_MAX: std::time::Duration = std::time::Duration::from_secs(300);

/// The wait after the `tries`-th failed try (0 for the first): 10 s, 20 s, 40 s ... up to 5 min.
fn snapshot_full_wait(tries: u32) -> std::time::Duration {
    SNAPSHOT_FULL_WAIT
        .saturating_mul(2u32.saturating_pow(tries.min(16)))
        .min(SNAPSHOT_FULL_WAIT_MAX)
}

impl RaftSnapshotBuilder<TypeConfig> for StateMachine {
    /// `VACUUM INTO` through a second connection: a consistent read of the WAL database, while the
    /// apply loop goes on. The snapshot's log id and membership are read back from the copy itself.
    /// A full disk is waited out (tried again every 10 s, said once): openraft stops the core on
    /// a failed build, and the node would stop serving reads for a snapshot (M57).
    async fn build_snapshot(&mut self) -> Result<Snapshot<TypeConfig>, StorageError<u64>> {
        let mut said = false;
        let mut tries = 0u32;
        let info = loop {
            if let Some(e) = self.fenced_off() {
                return Err(StorageIOError::write_snapshot(None, &e).into());
            }
            let me = self.clone();
            let built = tokio::task::spawn_blocking(move || build_snapshot_file(&me))
                .await
                .map_err(|e| StorageIOError::write_snapshot(None, &io_err(e)))?;
            match built {
                Ok(info) => break info,
                Err(e) if e.kind() == std::io::ErrorKind::StorageFull => {
                    if !said {
                        said = true;
                        crate::event!(
                            log::Level::Error,
                            "disk_full",
                            "a snapshot of meta.db waits for room on {}: {e}; tried again after {} s, then at longer intervals up to {} s, the node goes on meanwhile",
                            self.snap_dir.display(),
                            SNAPSHOT_FULL_WAIT.as_secs(),
                            SNAPSHOT_FULL_WAIT_MAX.as_secs()
                        );
                    }
                    tokio::time::sleep(snapshot_full_wait(tries)).await;
                    tries = tries.saturating_add(1);
                }
                Err(e) => return Err(StorageIOError::write_snapshot(None, &e).into()),
            }
        };
        let file = tokio::fs::File::open(self.snap_dir.join(&info.file))
            .await
            .map_err(|e| StorageIOError::read_snapshot(None, &e))?;
        Ok(Snapshot {
            meta: info.meta,
            snapshot: Box::new(file),
        })
    }
}

impl RaftStateMachine<TypeConfig> for StateMachine {
    type SnapshotBuilder = Self;

    async fn applied_state(
        &mut self,
    ) -> Result<
        (
            Option<LogId<u64>>,
            StoredMembership<u64, openraft::BasicNode>,
        ),
        StorageError<u64>,
    > {
        self.blocking(StateMachine::read_applied)
            .await
            .map_err(|e| StorageIOError::read_state_machine(&e).into())
    }

    /// Each entry in a transaction of its own, `last_applied` with it: all of the entry or
    /// nothing of it. An entry that fails is rolled back, `applied` stays before it, and the
    /// state machine stops there (a `meta_corrupt` event and openraft's storage error): it never
    /// skips an entry the other replicas applied, so it can stop but never diverge (B02).
    async fn apply<I>(&mut self, entries: I) -> Result<Vec<RaftResponse>, StorageError<u64>>
    where
        I: IntoIterator<Item = Entry> + Send,
        I::IntoIter: Send,
    {
        let entries: Vec<Entry> = entries.into_iter().collect();
        let cache = self.cache.clone();
        let me = self.clone();
        let (out, stopped) = self
            .blocking(move |db| match me.fenced_off() {
                Some(e) => Err(e),
                None => Ok(apply_entries(
                    db,
                    &entries,
                    cache.as_deref(),
                    me.stops.as_deref(),
                    me.pins.as_deref(),
                )),
            })
            .await
            .map_err(|e| StorageIOError::write_state_machine(&e))?;
        match stopped {
            None => Ok(out),
            Some(s) => {
                let why = s.alert();
                crate::event!(log::Level::Error, "meta_corrupt", "{why}");
                Err(StorageIOError::apply(s.log_id, &io_err(why)).into())
            }
        }
    }

    async fn get_snapshot_builder(&mut self) -> Self::SnapshotBuilder {
        self.clone()
    }

    async fn begin_receiving_snapshot(
        &mut self,
    ) -> Result<Box<tokio::fs::File>, StorageError<u64>> {
        let path = self.snap_dir.join("incoming.db");
        let f = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .read(true)
            .truncate(true)
            .open(&path)
            .await
            .map_err(|e| StorageIOError::write_snapshot(None, &e))?;
        Ok(Box::new(f))
    }

    async fn install_snapshot(
        &mut self,
        meta: &SnapshotMeta<u64, openraft::BasicNode>,
        snapshot: Box<tokio::fs::File>,
    ) -> Result<(), StorageError<u64>> {
        drop(snapshot);
        // The id is the leader's: it never becomes a path, and a malformed one is refused.
        if !valid_snapshot_id(&meta.snapshot_id) {
            let shown: String = meta.snapshot_id.chars().take(80).collect();
            crate::event!(
                log::Level::Error,
                "raft_snapshot",
                "a snapshot with a malformed id was refused: {shown:?}"
            );
            let e = std::io::Error::other("malformed snapshot id");
            return Err(StorageError::from(StorageIOError::<u64>::write_snapshot(
                None, &e,
            )));
        }
        let me = self.clone();
        let meta = meta.clone();
        let installed = tokio::task::spawn_blocking(move || -> std::io::Result<Kept> {
            let incoming = me.snap_dir.join("incoming.db");
            // the received bytes on disk before the rename below, or a power cut can leave an
            // empty meta.db under the new name
            std::fs::File::open(&incoming)?.sync_all()?;
            let problems = quick_check_file(&incoming);
            if !problems.is_empty() {
                crate::event!(
                    log::Level::Error,
                    "meta_corrupt",
                    "a received snapshot fails its quick check ({}); refused",
                    problems.join("; ")
                );
                return Err(io_err("the received snapshot fails its quick check"));
            }
            let file = snapshot_file(&meta);
            let kept = me.snap_dir.join(&file);
            // the kept snapshot is what current.json names: on the disk whole before it is named
            DurableFile::new(&kept).replace_with_copy_of(&incoming)?;
            let kept_hash = file_blake3(&kept)?;
            if let Some(pins) = &me.pins {
                remember_keys_of(&**pins, &incoming)?;
            }
            // Replace the state machine under the lock: close it, drop the old WAL (it must never
            // be replayed onto the new file), then one rename over meta.db, so a crash leaves the
            // old database or the new one, never none. Then reopen.
            // no reader keeps the replaced file open, or opens it again, until the new meta.db
            // is in place (the readers are taken before the apply's lock, as nothing takes
            // them the other way round)
            let readers = me.readers.close_all();
            let mut guard = me.db.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(e) = me.fenced_off() {
                return Err(e);
            }
            let placeholder = MetaDb::open_memory().map_err(io_err)?;
            let old = std::mem::replace(&mut *guard, placeholder);
            drop(old);
            let installed = (|| -> std::io::Result<MetaDb> {
                for suffix in ["-wal", "-shm"] {
                    let path = format!("{}{suffix}", me.db_path.display());
                    match std::fs::remove_file(&path) {
                        Ok(()) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => return Err(e),
                    }
                }
                #[cfg(test)]
                if fail_install_here(&me.db_path) {
                    return Err(io_err("injected: the rename over meta.db failed"));
                }
                rename_synced(&incoming, &me.db_path)?;
                #[cfg(test)]
                if fail_open_after_install_here(&me.db_path) {
                    return Err(io_err("injected: meta.db did not open after the rename"));
                }
                let db = MetaDb::open(&me.db_path).map_err(io_err)?;
                db.meta_set("last_applied", &enc(&meta.last_log_id)?)
                    .map_err(io_err)?;
                db.meta_set("membership", &enc(&meta.last_membership)?)
                    .map_err(io_err)?;
                Ok(db)
            })();
            let checker = me.checker.clone();
            match installed {
                Ok(db) => *guard = MetaDb { checker, ..db },
                Err(e) => {
                    // never an empty database in memory in meta.db's place, where the next core
                    // (it starts again after this error) would apply the log: the file as it is
                    // now (the old meta.db, or the new one once renamed) opens again (R35)
                    match MetaDb::open(&me.db_path) {
                        Ok(db) => *guard = MetaDb { checker, ..db },
                        Err(again) => crate::event!(
                            log::Level::Error,
                            "meta_corrupt",
                            "meta.db did not open again after a failed snapshot install: {again}"
                        ),
                    }
                    return Err(e);
                }
            }
            if let (Some(stops), Some(last)) = (&me.stops, &meta.last_log_id) {
                // the snapshot counts all the same: the next start takes the note away
                if let Err(e) = stops.snapshot(last.index) {
                    log::warn!(target: "azlin::raft", "the note about the last entry is still there: {e}");
                }
            }
            // the names the cache filed its blocks under come from the replaced meta.db
            if let Some(cache) = &me.cache {
                cache.clear();
            }
            // meta.db is in place and open: reads and applies go on while the snapshot's files
            // are rotated (a copy of a large meta.db takes tens of seconds, with every read of
            // the block parked on a slot and the apply behind the lock: REVIEW28 B5-2). That only
            // touches the snapshot directory and is repeatable.
            drop(guard);
            drop(readers);
            let info = SnapInfo {
                meta: meta.clone(),
                file,
                blake3: Some(kept_hash),
                // the leader cut it, some time before it came: this node cannot say when
                cut_at: None,
            };
            rotate_snapshots(&me.snap_dir, &info)?;
            log::info!(
                "installed snapshot {} ({})",
                meta.snapshot_id,
                meta.last_log_id
                    .as_ref()
                    .map(|l| l.to_string())
                    .unwrap_or_default()
            );
            Ok((kept, info))
        })
        .await
        .map_err(|e| StorageIOError::write_snapshot(None, &io_err(e)))?
        .map_err(|e| StorageIOError::write_snapshot(None, &e))?;
        // openraft answers the leader's last chunk only once this returns, under the leader's
        // `install_snapshot_timeout`, so what runs before it grows with meta.db (a sync, a quick
        // check, a copy and a hash of the file, each a pass over it). The copy to the mirror device
        // is the pass on the slowest device (a data disk) and nothing of this node waits for it:
        // it is started here and not waited for. The next snapshot or the hourly look at the
        // snapshots (`heal_snapshots`) makes up for one that never finishes (X-DELTA-EDGE-6).
        if let Some(mirror) = self.snap_mirror.clone() {
            let (kept, info) = installed;
            let one = self.mirror_lock.clone();
            drop(tokio::task::spawn_blocking(move || {
                mirror_snapshot(Some(&mirror), &kept, &info, &one)
            }));
        }
        Ok(())
    }

    async fn get_current_snapshot(
        &mut self,
    ) -> Result<Option<Snapshot<TypeConfig>>, StorageError<u64>> {
        let Some(info) = self
            .snapshot_info()
            .map_err(|e| StorageIOError::read_snapshot(None, &e))?
        else {
            return Ok(None);
        };
        let file = tokio::fs::File::open(self.snap_dir.join(&info.file))
            .await
            .map_err(|e| StorageIOError::read_snapshot(None, &e))?;
        Ok(Some(Snapshot {
            meta: info.meta,
            snapshot: Box::new(file),
        }))
    }
}

fn short(req: &RaftRequest) -> String {
    match req {
        RaftRequest::Put { bucket, key, .. } => format!("Put {bucket}/{key}"),
        RaftRequest::Delete { bucket, key, .. } => format!("Delete {bucket}/{key}"),
        RaftRequest::DeleteMoved { bucket, key, .. } => format!("DeleteMoved {bucket}/{key}"),
        RaftRequest::Charged { share, inner, .. } => format!("{} (share {share})", short(inner)),
        RaftRequest::PutIfMoved { inner } => format!("{} (if moved)", short(inner)),
        RaftRequest::PutIfAbsent { inner } => format!("{} (if absent)", short(inner)),
        RaftRequest::Proposed { inner, from, .. } => format!("{} (from n{from})", short(inner)),
        RaftRequest::Batch { requests } => format!("a batch of {}", requests.len()),
        RaftRequest::Asked { inner, .. } => format!("{} (asked for)", short(inner)),
        RaftRequest::Registry { objects, .. } => match objects {
            Some(objects) => format!("an order of the registry with {}", short(objects)),
            None => "an order of the registry".into(),
        },
        other => format!("{:?}", std::mem::discriminant(other)),
    }
}

/// The entry a state machine stopped at, and why.
struct Stopped {
    log_id: LogId<u64>,
    /// What the entry is ([`short`]).
    what: String,
    error: Halt,
}

impl Stopped {
    /// The event's text: what stopped, where, and what to do.
    fn alert(&self) -> String {
        let error = match &self.error {
            Halt::Failed(error) => error,
            // it says itself which entry it is, and what to do
            Halt::LeftAlone(_) | Halt::NotKnown(_) => return self.error.to_string(),
        };
        let cause = match error {
            MetaError::Sql(rusqlite::Error::SqliteFailure(f, _)) => match f.code {
                rusqlite::ErrorCode::DiskFull => {
                    "meta.db's disk is full: free space there and the node goes on from this entry"
                }
                rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase => {
                    "meta.db is damaged: restart the node (meta.db is checked and restored from the newest verified snapshot) or ask for that with /admin/meta/recover"
                }
                rusqlite::ErrorCode::SystemIoFailure => {
                    "the meta disk failed a read or write: check the device, then restart the node"
                }
                _ => STOP_ELSE,
            },
            _ => STOP_ELSE,
        };
        format!(
            "Raft entry {} ({}) did not apply: {}. Nothing of it was kept and this node's state machine stopped before it (it never skips an entry, so it never diverges from the other replicas); {cause}",
            self.log_id, self.what, self.error
        )
    }
}

/// [`Stopped::alert`] for a failure that is not the disk's.
const STOP_ELSE: &str = "if every replica of the group stopped at this entry, applying it fails the same way everywhere (a bug: the group stays stopped until a release that applies it); if only this one did, its meta.db or disk is at fault (check `/admin/status` store_v1.meta, then restart the node)";

/// Writes down which keys the database of `conn` has given out and which of them may sign. Example: this entry revokes
/// key 5. The file says "from 6 on" before the entry counts, so after a power cut in between this server has applied the
/// entry again and still opens key 5 for nobody.
fn remember_keys(pins: &dyn Remembers, conn: &rusqlite::Connection) -> Result<(), MetaError> {
    let registry = SqlRegistry::new(conn);
    let rows = KeyRows::read(&registry, MetaGroupId::FIRST).map_err(|why| registry.why(why))?;
    // a full disk under the file is no fault of the entry: it is tried again
    let kept = pins.remember(&rows);
    kept.map_err(|why| MetaError::Unread(why.to_string()))
}

/// The same for a snapshot in the file `incoming`, before it takes meta.db's place.
fn remember_keys_of(pins: &dyn Remembers, incoming: &Path) -> std::io::Result<()> {
    let db = MetaDb::open(incoming).map_err(meta_io)?;
    remember_keys(pins, &db.conn).map_err(meta_io)?;
    drop(db);
    // the open may have written a table that the snapshot did not have
    std::fs::File::open(incoming)?.sync_all()
}

/// Applies one entry in a transaction of its own, `last_applied` with it. On an error the
/// transaction is dropped uncommitted: nothing of the entry stays.
fn apply_entry(
    db: &MetaDb,
    e: &Entry,
    pins: Option<&dyn Remembers>,
) -> Result<RaftResponse, MetaError> {
    let enc_err = |e: std::io::Error| MetaError::Encoding(e.to_string());
    let tx = db.conn.unchecked_transaction()?;
    let resp = match &e.payload {
        EntryPayload::Blank => RaftResponse::Ok,
        EntryPayload::Normal(RaftRequest::Batch { requests }) => {
            RaftResponse::Batch(apply_batch(&tx, &e.log_id, requests, &db.checker)?)
        }
        // the leader that logged it: an entry only the leader proposes must be its own (RF4)
        EntryPayload::Normal(req) => {
            let leader = Some(e.log_id.leader_id.node_id);
            MetaDb::apply_logged(&tx, e.log_id.index, leader, req, &db.checker)?
        }
        EntryPayload::Membership(m) => {
            let sm = StoredMembership::new(Some(e.log_id), m.clone());
            tx.execute(
                "insert or replace into sm_meta(key, value) values('membership', ?1)",
                params![enc(&sm).map_err(enc_err)?],
            )?;
            RaftResponse::Ok
        }
    };
    tx.execute(
        "insert or replace into sm_meta(key, value) values('last_applied', ?1)",
        params![enc(&Some(e.log_id)).map_err(enc_err)?],
    )?;
    if let (Some(pins), EntryPayload::Normal(req)) = (pins, &e.payload) {
        if req.each().iter().any(changes_the_registry) {
            remember_keys(pins, &tx)?;
        }
    }
    tx.commit()?;
    Ok(resp)
}

/// Applies the entries of a batch in the transaction of the batch, each as if it were logged alone:
/// one that is refused gets its answer, and the next one goes on. What stops one of them stops the
/// batch, and nothing of it stays.
pub(super) fn apply_batch(
    tx: &rusqlite::Transaction<'_>,
    log_id: &LogId<u64>,
    requests: &[RaftRequest],
    checker: &Checker,
) -> Result<Vec<RaftResponse>, MetaError> {
    let mut written = std::collections::BTreeSet::new();
    let mut answers = Vec::with_capacity(requests.len());
    for req in requests {
        // the version of an object is the number of its entry, so an entry has room for one. With
        // two the database would refuse the second as a row that exists, on every server of the
        // group, and all of them would stop here. The leader puts no two together
        let again = object_written(req).is_some_and(|object| !written.insert(object));
        answers.push(if again {
            RaftResponse::Error("the second write of one object in one batch".into())
        } else {
            let leader = Some(log_id.leader_id.node_id);
            MetaDb::apply_logged(tx, log_id.index, leader, req, checker)?
        });
    }
    Ok(answers)
}

/// Whether this entry can change a row of the registry, and so the keys of the group.
fn changes_the_registry(req: &RaftRequest) -> bool {
    match req {
        RaftRequest::Registry { .. } => true,
        RaftRequest::Proposed { inner, .. }
        | RaftRequest::Asked { inner, .. }
        | RaftRequest::Charged { inner, .. }
        | RaftRequest::PutIfMoved { inner }
        | RaftRequest::PutIfAbsent { inner } => changes_the_registry(inner),
        // no other entry has one inside it
        _ => false,
    }
}

/// The object that gets a new version by this entry, as (bucket, key).
fn object_written(req: &RaftRequest) -> Option<(&str, &str)> {
    match req.uncharged() {
        RaftRequest::Put { bucket, key, .. }
        | RaftRequest::Commit { bucket, key, .. }
        | RaftRequest::MultipartComplete { bucket, key, .. } => {
            Some((bucket.as_str(), key.as_str()))
        }
        _ => None,
    }
}

/// Applies `entries` in order up to the first that fails: the answers of those before it, and
/// where it stopped.
fn apply_entries(
    db: &MetaDb,
    entries: &[Entry],
    cache: Option<&ObjectCache>,
    stops: Option<&Stops>,
    pins: Option<&dyn Remembers>,
) -> (Vec<RaftResponse>, Option<Stopped>) {
    let mut out = Vec::with_capacity(entries.len());
    for e in entries {
        let applied = match stops {
            Some(stops) => stops.apply(db, e, |db, e| apply_entry(db, e, pins)),
            None => apply_entry(db, e, pins).map_err(Halt::Failed),
        };
        match applied {
            Ok(resp) => {
                // after the commit: a read that sees the new meta finds the old blocks gone (the
                // keys alone already keep it from old bytes; this gives their memory back)
                if let (Some(cache), EntryPayload::Normal(req)) = (cache, &e.payload) {
                    req.each().iter().for_each(|req| cache.on_applied(req));
                }
                out.push(resp);
            }
            Err(error) => {
                let what = match &e.payload {
                    EntryPayload::Normal(req) => short(req),
                    EntryPayload::Blank => "blank".into(),
                    EntryPayload::Membership(_) => "membership".into(),
                };
                return (
                    out,
                    Some(Stopped {
                        log_id: e.log_id,
                        what,
                        error,
                    }),
                );
            }
        }
    }
    (out, None)
}

/// What a meta.db that started empty comes back as: with a log never purged (`purged` none),
/// Raft replays every entry into it, a restore worth its `meta_restored` event; after a purge
/// the entries before it are gone (None: the empty start stays the loss already reported).
pub fn replay_restores(opened: &MetaOpened, purged: Option<u64>) -> Option<&'static str> {
    match (opened, purged) {
        (MetaOpened::Fresh { .. }, None) => Some(
            "meta.db started empty and Raft replays the whole log into it (the log was never purged)",
        ),
        _ => None,
    }
}

#[cfg(test)]
#[path = "sm_batch_test.rs"]
mod batch_tests;

#[cfg(test)]
#[path = "sm_pins_test.rs"]
mod pins_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::s3d::raft::RaftNode;

    /// A meta.db that started empty is whole again once Raft replays the log into it, as long as
    /// the log was never purged: that is a restore (meta_restored), not a loss. After a purge the
    /// entries before it are gone, and the empty start stays a loss to report.
    #[test]
    fn an_empty_start_on_a_log_never_purged_is_a_restore_from_the_log() {
        let fresh = MetaOpened::Fresh { kept_aside: None };
        assert!(replay_restores(&fresh, None).is_some());
        assert!(
            replay_restores(&fresh, Some(120)).is_none(),
            "entries were purged"
        );
        assert!(replay_restores(&MetaOpened::Kept, None).is_none());
    }
    use std::time::Duration;

    fn entry(index: u64, key: &str) -> Entry {
        Entry {
            log_id: LogId::new(openraft::CommittedLeaderId::new(1, 1), index),
            payload: EntryPayload::Normal(RaftRequest::Put {
                bucket: "b".into(),
                key: key.into(),
                meta: azlin_proto::raft::ObjectMeta {
                    size: azlin_proto::units::ByteSize::new(1),
                    etag: "e".into(),
                    ..Default::default()
                },
                if_match: None,
                if_none_match_any: false,
                quota: azlin_proto::raft::QuotaCheck::Enforce(azlin_proto::raft::StoredBytes(
                    u64::MAX,
                )),
            }),
        }
    }

    #[tokio::test]
    // the test holds the state machine's lock across the build on purpose: the build must not wait
    #[allow(clippy::await_holding_lock)]
    async fn a_snapshot_is_built_while_the_state_machine_keeps_applying() {
        // The snapshot must not hold the state machine's mutex for the whole copy. On a big
        // meta.db that would stop the apply loop and every metadata read for minutes.
        let dir = tempfile::tempdir().unwrap();
        let mut sm =
            StateMachine::open(&dir.path().join("meta.db"), &dir.path().join("snaps")).unwrap();
        sm.apply(vec![entry(1, "k1"), entry(2, "k2")])
            .await
            .unwrap();
        let busy = sm.db.clone();
        let guard = busy.lock().unwrap();
        let mut builder = sm.clone();
        let built = tokio::time::timeout(Duration::from_secs(10), builder.build_snapshot()).await;
        drop(guard);
        let snap = built
            .expect("built while the state machine was busy")
            .unwrap();
        assert_eq!(snap.meta.last_log_id.map(|l| l.index), Some(2));
        assert!(dir.path().join("snaps").join("snap-2.db").exists());
        let c = RaftNode::config(false);
        let every = match c.snapshot_policy {
            openraft::SnapshotPolicy::LogsSinceLast(n) => n,
            _ => 0,
        };
        assert!(every >= 50_000, "a snapshot every {every} entries");
        assert!(c.replication_lag_threshold > every);
    }

    /// REVIEW28 B5-TS3: no unit test reached `StorageFull` through the mapping production uses,
    /// and the chaos run `meta-ssd-full` passed while a SQLite `CannotOpen` (ENOSPC on a create)
    /// went unmapped. `meta_io` keeps SQLite's `DiskFull` as `StorageFull` (so a snapshot build
    /// waits for room), and leaves any other code to `classify`, which has the room to judge by.
    #[test]
    fn b5_ts3_meta_io_keeps_a_full_disk_as_storage_full_and_nothing_else() {
        use rusqlite::ffi;
        let sql = |code: std::os::raw::c_int| {
            MetaError::Sql(rusqlite::Error::SqliteFailure(ffi::Error::new(code), None))
        };
        assert_eq!(
            meta_io(sql(ffi::SQLITE_FULL)).kind(),
            std::io::ErrorKind::StorageFull
        );
        for other in [ffi::SQLITE_CANTOPEN, ffi::SQLITE_IOERR, ffi::SQLITE_BUSY] {
            assert_ne!(
                meta_io(sql(other)).kind(),
                std::io::ErrorKind::StorageFull,
                "code {other}: only a full disk is a full disk"
            );
        }
        assert_ne!(
            meta_io(MetaError::Encoding("x".into())).kind(),
            std::io::ErrorKind::StorageFull
        );
    }

    /// X-DELTA-NODE-INIT-28: the first start of a release that adds a table to meta.db writes, and
    /// on an SSD with no free page SQLite answers "database or disk is full" - which the open turned
    /// into a plain error, so the node exited 1 with nothing to say what to do. `StateMachine::open`
    /// keeps the full disk's kind and the start's error names the disk and the way out; an error
    /// that is not the disk's is returned as it came. RED by reasoning: `open_error` does not
    /// exist, and `open` reported a full disk as `Other`.
    #[test]
    fn x_delta_node_init_28_a_start_on_a_full_metadata_disk_says_so_and_what_to_do() {
        use rusqlite::ffi;
        let dir = tempfile::tempdir().unwrap();
        // the open's mapping: SQLite's full disk keeps its kind (the same `meta_io` the open now uses)
        let full = meta_io(MetaError::Sql(rusqlite::Error::SqliteFailure(
            ffi::Error::new(ffi::SQLITE_FULL),
            None,
        )));
        assert_eq!(full.kind(), std::io::ErrorKind::StorageFull);
        let said = open_error(dir.path(), full);
        assert_eq!(said.kind(), std::io::ErrorKind::StorageFull);
        let text = said.to_string();
        assert!(
            text.contains(&dir.path().display().to_string()) && text.contains("free space there"),
            "{text}"
        );
        // another error, with room on the disk, stays what it is
        let other = open_error(dir.path(), std::io::Error::other("permission denied"));
        assert_eq!(other.kind(), std::io::ErrorKind::Other);
        assert_eq!(other.to_string(), "permission denied");
        // a real open of a meta.db still works and still reports what is wrong with a path
        let ok = StateMachine::open(&dir.path().join("meta.db"), &dir.path().join("snapshots"));
        assert!(ok.is_ok());
    }

    /// The error of a snapshot build that failed.
    fn failed(r: std::io::Result<SnapInfo>) -> std::io::Error {
        match r {
            Err(e) => e,
            Ok(built) => panic!("the snapshot was built: {}", built.file),
        }
    }

    /// REVIEW28 B5-TS3, through the function production calls: a snapshot build on a filesystem
    /// that says it has no room (bytes, or inodes) answers `StorageFull` and has written nothing
    /// (no `building.db`): the build waits instead of filling the disk. The same build with room
    /// writes the snapshot. A directory the build cannot create its file in (SQLite: `CannotOpen`)
    /// is a full disk when the filesystem has no room and stays an error when it has.
    #[tokio::test]
    async fn b5_ts3_a_snapshot_build_without_room_is_a_full_disk_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut sm =
            StateMachine::open(&dir.path().join("meta.db"), &dir.path().join("snaps")).unwrap();
        sm.apply(vec![entry(1, "k1"), entry(2, "k2")])
            .await
            .unwrap();
        let none = |bytes: u64, inodes: Option<u64>| {
            move |_: &Path| {
                Some(Room {
                    bytes: azlin_proto::units::ByteSize::new(bytes),
                    inodes,
                })
            }
        };
        for (what, room_of) in [
            ("no bytes", none(0, Some(1000))),
            ("no inodes", none(100 << 30, Some(0))),
        ] {
            let e = failed(build_snapshot_file_with(&sm, room_of));
            assert_eq!(e.kind(), std::io::ErrorKind::StorageFull, "{what}: {e}");
            assert!(
                !dir.path().join("snaps").join("building.db").exists(),
                "{what}: a snapshot was started on a full disk"
            );
        }
        let built = build_snapshot_file_with(&sm, none(100 << 30, Some(1_000_000))).unwrap();
        assert_eq!(built.meta.last_log_id.map(|l| l.index), Some(2));
        // a build whose file cannot be made: SQLite says CannotOpen, the room says what it was
        let mut gone =
            StateMachine::open(&dir.path().join("m2.db"), &dir.path().join("snaps2")).unwrap();
        gone.apply(vec![entry(1, "k1")]).await.unwrap();
        std::fs::remove_dir_all(dir.path().join("snaps2")).unwrap();
        // the precondition passes (room is told as roomy for the check, as the filesystem would
        // have said before the disk filled), then the create fails; the room asked again says none
        let calls = std::cell::Cell::new(0);
        let filling = |_: &Path| {
            calls.set(calls.get() + 1);
            Some(if calls.get() == 1 {
                Room {
                    bytes: azlin_proto::units::ByteSize::new(100 << 30),
                    inodes: Some(1_000_000),
                }
            } else {
                Room {
                    bytes: azlin_proto::units::ByteSize::new(0),
                    inodes: Some(1_000_000),
                }
            })
        };
        let e = failed(build_snapshot_file_with(&gone, filling));
        assert_eq!(
            e.kind(),
            std::io::ErrorKind::StorageFull,
            "a create that fails on a filesystem with no room is a full disk, not a stop: {e}"
        );
        // the same failure with room left stays an error that stops the core
        let roomy = |_: &Path| {
            Some(Room {
                bytes: azlin_proto::units::ByteSize::new(100 << 30),
                inodes: Some(1_000_000),
            })
        };
        let e = failed(build_snapshot_file_with(&gone, roomy));
        assert_ne!(
            e.kind(),
            std::io::ErrorKind::StorageFull,
            "a permissions fault must not read as a full disk for ever: {e}"
        );
    }

    #[tokio::test]
    async fn an_installed_snapshot_replaces_meta_db_in_one_rename() {
        let dir = tempfile::tempdir().unwrap();
        let mut leader =
            StateMachine::open(&dir.path().join("l.db"), &dir.path().join("ls")).unwrap();
        leader
            .apply(vec![entry(1, "k1"), entry(2, "k2")])
            .await
            .unwrap();
        let snap = leader.build_snapshot().await.unwrap();
        let mut follower =
            StateMachine::open(&dir.path().join("f.db"), &dir.path().join("fs")).unwrap();
        follower.apply(vec![entry(1, "old")]).await.unwrap();
        let mut incoming = follower.begin_receiving_snapshot().await.unwrap();
        let mut from = snap.snapshot;
        tokio::io::copy(&mut from, &mut incoming).await.unwrap();
        // what openraft does once the last chunk is in
        tokio::io::AsyncWriteExt::shutdown(&mut incoming)
            .await
            .unwrap();
        follower
            .install_snapshot(&snap.meta, incoming)
            .await
            .unwrap();
        let db = follower.lock();
        assert!(
            db.object("b", "k2", false).unwrap().is_some(),
            "the leader's state"
        );
        assert!(db.object("b", "old", false).unwrap().is_none());
        drop(db);
        assert!(
            !dir.path().join("fs").join("incoming.db").exists(),
            "renamed, not copied"
        );
    }

    fn open(dir: &std::path::Path) -> StateMachine {
        StateMachine::open(&dir.join("meta/meta.db"), &dir.join("meta/snapshots")).unwrap()
    }

    #[tokio::test]
    async fn a_get_after_a_delete_finds_no_object_and_the_cache_gave_the_blocks_back() {
        use crate::s3d::memory::cache::{BlockKey, ChunkKey, Reader};
        let dir = tempfile::tempdir().unwrap();
        let cache = Arc::new(ObjectCache::new(64 << 20));
        let mut sm = open(dir.path()).with_cache(cache.clone());
        let bytes = bytes::Bytes::from(vec![7u8; 1000]);
        let chunk = azlin_proto::raft::ChunkRef {
            id: [3; 16],
            len: 1000,
            piece_len: 250,
            rot: 0,
            pieces: vec![],
            blake3: [0; 32],
            epoch: 0,
        };
        let mut put = entry(1, "k");
        if let EntryPayload::Normal(RaftRequest::Put { meta, .. }) = &mut put.payload {
            meta.size = azlin_proto::units::ByteSize::new(1000);
            meta.chunks = vec![chunk.clone()];
        }
        sm.apply(vec![put]).await.unwrap();
        // a GET: the meta first, then its chunks' bytes through the cache
        let meta = sm.lock().object("b", "k", false).unwrap().expect("written");
        let reader = Reader::Client {
            bucket: "b".into(),
            key: "k".into(),
        };
        let disk = bytes.clone();
        let got = cache
            .read_through(&meta.chunks[0], 0, 1000, &reader, true, |f, l| {
                std::future::ready(Ok(disk.slice(f..f + l)))
            })
            .await
            .unwrap();
        assert_eq!(got.concat(), bytes.to_vec());
        let block = BlockKey {
            chunk: ChunkKey::of(&chunk),
            index: 0,
        };
        assert!(cache.contains(&block));
        let delete = Entry {
            log_id: LogId::new(openraft::CommittedLeaderId::new(1, 1), 2),
            payload: EntryPayload::Normal(RaftRequest::Delete {
                bucket: "b".into(),
                key: "k".into(),
                at: 5,
                if_match: None,
            }),
        };
        sm.apply(vec![delete]).await.unwrap();
        assert!(
            sm.lock().object("b", "k", false).unwrap().is_none(),
            "the GET's meta lookup finds nothing: 404"
        );
        assert!(
            !cache.contains(&block),
            "the deleted name's blocks are given back"
        );
        assert_eq!(cache.bytes().get(), 0);
    }

    #[tokio::test]
    async fn a_built_snapshot_records_its_blake3_and_checks_out() {
        let dir = tempfile::tempdir().unwrap();
        let mut sm = open(dir.path());
        sm.apply(vec![entry(1, "k1"), entry(2, "k2")])
            .await
            .unwrap();
        sm.build_snapshot().await.unwrap();
        let v = sm.verified_snapshot().expect("a verified snapshot");
        assert_eq!(v.index, Some(2));
        let bytes = std::fs::read(&v.path).unwrap();
        assert_eq!(v.blake3, azlin_proto::hex(blake3::hash(&bytes).as_bytes()));
    }

    #[tokio::test]
    async fn a_snapshot_whose_bytes_changed_is_not_verified_and_the_previous_one_is_used() {
        let dir = tempfile::tempdir().unwrap();
        let mut sm = open(dir.path());
        sm.apply(vec![entry(1, "k1"), entry(2, "k2")])
            .await
            .unwrap();
        sm.build_snapshot().await.unwrap();
        sm.apply(vec![entry(3, "k3")]).await.unwrap();
        sm.build_snapshot().await.unwrap();
        let newest = sm.verified_snapshot().unwrap();
        assert_eq!(newest.index, Some(3));
        let mut bytes = std::fs::read(&newest.path).unwrap();
        let mid = bytes.len() / 2;
        bytes[mid] ^= 0xff;
        std::fs::write(&newest.path, &bytes).unwrap();
        let v = sm.verified_snapshot().expect("the previous snapshot");
        assert_eq!(v.index, Some(2), "the second copy is kept for this");
    }

    /// Nobody has named a root key to this server, so its registry is compared with none.
    fn no_maps() -> Arc<MapState> {
        let build = crate::s3d::BuildKind::Release;
        Arc::new(MapState::load("eu1", None, build, None))
    }

    fn corrupt(db: &std::path::Path) {
        for suffix in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
        }
        let mut bytes = std::fs::read(db).unwrap();
        for b in bytes.iter_mut().take(100) {
            *b = 0;
        }
        std::fs::write(db, &bytes).unwrap();
    }

    #[tokio::test]
    async fn a_corrupt_meta_db_is_restored_from_the_newest_verified_snapshot_when_it_opens() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("meta/meta.db");
        let snaps = dir.path().join("meta/snapshots");
        {
            let mut sm = open(dir.path());
            sm.apply(vec![entry(1, "k1"), entry(2, "k2")])
                .await
                .unwrap();
            sm.build_snapshot().await.unwrap();
            sm.apply(vec![entry(3, "k3")]).await.unwrap();
        }
        corrupt(&db);
        let (mut sm, opened) =
            StateMachine::open_checked(&db, &snaps, None, None, &no_maps()).unwrap();
        assert!(
            matches!(opened, MetaOpened::Restored { index: Some(2), .. }),
            "{opened:?}"
        );
        let (applied, _) = sm.applied_state().await.unwrap();
        assert_eq!(
            applied.map(|l| l.index),
            Some(2),
            "Raft replays entry 3 from the log"
        );
        let d = sm.lock();
        assert!(d.object("b", "k2", false).unwrap().is_some());
        assert!(d.object("b", "k3", false).unwrap().is_none());
    }

    #[tokio::test]
    async fn a_meta_db_marked_for_recovery_is_restored_even_when_it_reads_fine() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("meta/meta.db");
        let snaps = dir.path().join("meta/snapshots");
        {
            let mut sm = open(dir.path());
            sm.apply(vec![entry(1, "k1")]).await.unwrap();
            sm.build_snapshot().await.unwrap();
            // after the snapshot: a meta.db kept as it is would still hold it
            sm.apply(vec![entry(2, "k2")]).await.unwrap();
        }
        std::fs::write(dir.path().join("meta").join(RECOVER_FILE), b"").unwrap();
        let (mut sm, opened) =
            StateMachine::open_checked(&db, &snaps, None, None, &no_maps()).unwrap();
        assert!(
            matches!(opened, MetaOpened::Restored { index: Some(1), .. }),
            "{opened:?}"
        );
        assert!(
            !dir.path().join("meta").join(RECOVER_FILE).exists(),
            "the mark is used once"
        );
        let (applied, _) = sm.applied_state().await.unwrap();
        assert_eq!(
            applied.map(|l| l.index),
            Some(1),
            "Raft replays entry 2 from the log"
        );
        let d = sm.lock();
        assert!(
            d.object("b", "k1", false).unwrap().is_some(),
            "the snapshot's state"
        );
        assert!(
            d.object("b", "k2", false).unwrap().is_none(),
            "meta.db was replaced, not kept"
        );
    }

    #[tokio::test]
    async fn without_a_verified_snapshot_a_corrupt_meta_db_starts_empty_and_is_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("meta/meta.db");
        let snaps = dir.path().join("meta/snapshots");
        {
            let mut sm = open(dir.path());
            sm.apply(vec![entry(1, "k1")]).await.unwrap();
        }
        corrupt(&db);
        let (sm, opened) = StateMachine::open_checked(&db, &snaps, None, None, &no_maps()).unwrap();
        match opened {
            MetaOpened::Fresh {
                kept_aside: Some(p),
            } => assert!(p.exists()),
            other => panic!("{other:?}"),
        }
        assert!(sm.lock().object("b", "k1", false).unwrap().is_none());
    }

    /// X-DELTA-INTEGRITY3-12: a file of the recovery whose stat fails is not "not there". `exists()` read
    /// every failed stat as absent: a recovery the operator marked was skipped, a meta.db that could not
    /// be looked at was opened unchecked, and a stale WAL that could not be looked at was left beside the
    /// restored file (SQLite replays a WAL onto the database next to it), after meta.db had already been
    /// moved aside. Now each of the three stops the open with an error that says what could not be looked at
    /// and NOTHING moved: meta.db where it was, its WAL beside it, no `.broken-` file. RED by `exists()`: the
    /// planted failure is never made, the open succeeds and meta.db is put aside.
    #[tokio::test]
    async fn x_delta_integrity3_12_a_meta_db_whose_files_cannot_be_looked_at_is_not_opened_unchecked_replaced_or_half_moved(
    ) {
        use crate::util::present::fault;
        for which in ["the recovery mark", "meta.db", "its WAL"] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("meta/meta.db");
            let snaps = dir.path().join("meta/snapshots");
            {
                let mut sm = open(dir.path());
                sm.apply(vec![entry(1, "k1")]).await.unwrap();
            }
            // a damaged meta.db with a WAL beside it: the recovery that puts both aside
            corrupt(&db);
            let wal = std::path::PathBuf::from(format!("{}-wal", db.display()));
            std::fs::write(&wal, b"a stale wal").unwrap();
            let path = match which {
                "the recovery mark" => dir.path().join("meta").join(RECOVER_FILE),
                "meta.db" => db.clone(),
                _ => wal.clone(),
            };
            let planted = fault::plant(&path);
            let err = StateMachine::open_checked(&db, &snaps, None, None, &no_maps())
                .err()
                .unwrap_or_else(|| {
                    panic!("{which}: the open went on past a file it could not look at")
                });
            assert!(err.to_string().contains("not known"), "{which}: {err}");
            assert_eq!(planted.fired(), 1, "{which}");
            drop(planted);
            assert!(db.exists(), "{which}: meta.db was moved");
            let aside = std::fs::read_dir(dir.path().join("meta"))
                .unwrap()
                .flatten()
                .any(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .starts_with("meta.db.broken-")
                });
            assert!(!aside, "{which}: a recovery was half made");
        }
    }

    #[tokio::test]
    async fn a_new_snapshot_is_kept_on_the_mirror_device_too() {
        let dir = tempfile::tempdir().unwrap();
        let mirror = dir.path().join("hdd/snapshots");
        let mut sm = open(dir.path()).with_snapshot_mirror(&mirror);
        sm.apply(vec![entry(1, "k1"), entry(2, "k2")])
            .await
            .unwrap();
        sm.build_snapshot().await.unwrap();
        let primary = sm.verified_snapshot().unwrap();
        let copy = std::fs::read(mirror.join("snap-2.db")).unwrap();
        assert_eq!(
            azlin_proto::hex(blake3::hash(&copy).as_bytes()),
            primary.blake3
        );
        assert!(mirror.join("current.json").exists());
    }

    #[tokio::test]
    async fn with_the_ssd_lost_meta_db_comes_back_from_the_snapshot_on_the_mirror() {
        let dir = tempfile::tempdir().unwrap();
        let mirror = dir.path().join("hdd/snapshots");
        {
            let mut sm = open(dir.path()).with_snapshot_mirror(&mirror);
            sm.apply(vec![entry(1, "k1"), entry(2, "k2")])
                .await
                .unwrap();
            sm.build_snapshot().await.unwrap();
        }
        // the SSD is gone: meta.db and its snapshots with it; the log (mirrored) was purged to 1
        std::fs::remove_dir_all(dir.path().join("meta")).unwrap();
        let db = dir.path().join("meta/meta.db");
        let snaps = dir.path().join("meta/snapshots");
        let (sm, opened) =
            StateMachine::open_checked(&db, &snaps, Some(&mirror), Some(1), &no_maps()).unwrap();
        assert!(
            matches!(opened, MetaOpened::Restored { index: Some(2), .. }),
            "{opened:?}"
        );
        assert!(sm.lock().object("b", "k2", false).unwrap().is_some());
    }

    #[tokio::test]
    async fn a_meta_db_behind_the_logs_purge_point_is_restored_though_it_reads_fine() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("meta/meta.db");
        let snaps = dir.path().join("meta/snapshots");
        {
            let mut sm = open(dir.path());
            sm.apply(vec![entry(1, "k1"), entry(2, "k2"), entry(3, "k3")])
                .await
                .unwrap();
            sm.build_snapshot().await.unwrap();
        }
        // a fresh, empty meta.db: Raft could not replay entries the log no longer holds
        std::fs::remove_file(&db).unwrap();
        drop(StateMachine::open(&db, &snaps).unwrap());
        let (_, opened) =
            StateMachine::open_checked(&db, &snaps, None, Some(2), &no_maps()).unwrap();
        assert!(
            matches!(opened, MetaOpened::Restored { index: Some(3), .. }),
            "{opened:?}"
        );
        // and one at or past the purge point stays
        let (_, again) =
            StateMachine::open_checked(&db, &snaps, None, Some(2), &no_maps()).unwrap();
        assert_eq!(again, MetaOpened::Kept);
    }

    #[tokio::test]
    async fn the_quick_check_of_a_sound_meta_db_finds_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut sm = open(dir.path());
        sm.apply(vec![entry(1, "k1")]).await.unwrap();
        assert_eq!(sm.quick_check().unwrap(), Vec::<String>::new());
    }

    /// How many marks of progress this thread has made to the start's step so far.
    fn marks() -> u32 {
        crate::s3d::status::MARKS.with(std::cell::Cell::get)
    }

    /// X-DELTA-NODE-INIT-2: the hash of a snapshot reports a piece at a time, so the start's budget
    /// (counted from the last report) does not run out in a hash of tens of GB that is working. A
    /// file of three and a half pieces gives four reports, and the hash is the file's.
    #[test]
    fn x_delta_node_init_2_the_hash_of_a_snapshot_reports_progress_a_piece_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("snap");
        let bytes: Vec<u8> = (0..(3 << 20) + (512 << 10))
            .map(|i| (i % 251) as u8)
            .collect();
        std::fs::write(&file, &bytes).unwrap();
        let before = marks();
        let got = file_blake3(&file).unwrap();
        assert_eq!(marks() - before, 4, "one report per 1 MiB piece read");
        assert_eq!(got, azlin_proto::hex(blake3::hash(&bytes).as_bytes()));
    }

    /// X-DELTA-NODE-INIT-2: SQLite's check of a database is ONE statement that runs for minutes on a
    /// big file; its progress handler reports every so many instructions, never interrupts, and
    /// leaves the answer alone: a sound file is still clean and a corrupt one still has its
    /// problems.
    #[tokio::test]
    async fn x_delta_node_init_2_the_check_of_a_database_reports_progress_and_finds_what_it_found()
    {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("meta/meta.db");
        {
            let mut sm = open(dir.path());
            let many: Vec<_> = (1..=200).map(|i| entry(i, &format!("k{i}"))).collect();
            sm.apply(many).await.unwrap();
        }
        let before = marks();
        assert_eq!(quick_check_file_every(&db, 1), Vec::<String>::new());
        assert!(
            marks() - before >= 2,
            "a check of a database with rows in it reports as it goes: {} reports",
            marks() - before
        );
        // the production wrapper uses its own interval and gives the same answer
        assert_eq!(quick_check_file(&db), Vec::<String>::new());
        corrupt(&db);
        assert!(
            !quick_check_file_every(&db, 1).is_empty(),
            "a corrupt file is still found"
        );
    }

    /// X-DELTA-NODE-INIT-2, through `open_checked`, the function the start calls: the recovery of a
    /// meta.db from a snapshot (the file is marked for it) reports progress while it hashes and
    /// checks the candidate and while it copies it into place, and still restores it.
    #[tokio::test]
    async fn x_delta_node_init_2_the_recovery_of_meta_db_reports_progress() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("meta/meta.db");
        let snaps = dir.path().join("meta/snapshots");
        {
            let mut sm = open(dir.path());
            sm.apply(vec![entry(1, "k1")]).await.unwrap();
            sm.build_snapshot().await.unwrap();
        }
        std::fs::write(dir.path().join("meta").join(RECOVER_FILE), b"").unwrap();
        let before = marks();
        let (_, opened) = StateMachine::open_checked(&db, &snaps, None, None, &no_maps()).unwrap();
        assert!(
            matches!(opened, MetaOpened::Restored { index: Some(1), .. }),
            "{opened:?}"
        );
        // the hash of the candidate (one piece), the copy of it into place (one piece), and the
        // checks in between
        assert!(
            marks() - before >= 2,
            "{} reports in the whole recovery",
            marks() - before
        );
    }

    #[test]
    fn a_snapshot_id_from_the_leader_never_names_a_path() {
        // the ids this code makes (openraft's leader id, then the index) and the empty one
        assert!(valid_snapshot_id("T5-N1-1234"));
        assert!(valid_snapshot_id("5-1234"));
        assert!(valid_snapshot_id("empty"));
        for bad in [
            "",
            "../../meta",
            "a/b",
            "..",
            "x\0y",
            "C:\\x",
            "snap.db",
            "-1",
            &"9".repeat(65),
        ] {
            assert!(!valid_snapshot_id(bad), "{bad:?}");
        }
        // the file is named from the log index alone, whatever the id says
        let meta = |index: Option<u64>, id: &str| SnapshotMeta {
            last_log_id: index.map(|i| LogId::new(openraft::CommittedLeaderId::new(5, 1), i)),
            last_membership: Default::default(),
            snapshot_id: id.into(),
        };
        assert_eq!(
            snapshot_file(&meta(Some(1234), "T5-N1-1234")),
            "snap-1234.db"
        );
        assert_eq!(snapshot_file(&meta(None, "empty")), "snap-empty.db");
    }

    /// Every row of every table of a meta.db, sorted: two replicas that applied the same entries
    /// hold the same rows.
    fn dump(sm: &StateMachine) -> Vec<String> {
        let db = sm.lock();
        let tables: Vec<String> = db
            .conn
            .prepare("select name from sqlite_master where type = 'table' order by name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        let mut out = Vec::new();
        for t in tables {
            let mut st = db.conn.prepare(&format!("select * from {t}")).unwrap();
            let n = st.column_count();
            let mut rows: Vec<String> = st
                .query_map([], |r| {
                    let vals = (0..n)
                        .map(|i| r.get::<_, rusqlite::types::Value>(i))
                        .collect::<rusqlite::Result<Vec<_>>>()?;
                    Ok(format!("{t}: {vals:?}"))
                })
                .unwrap()
                .map(|r| r.unwrap())
                .collect();
            rows.sort();
            out.extend(rows);
        }
        out
    }

    /// TESTREVIEW27 (RF4: an entry applies once): a Raft core that stopped is started anew on
    /// the same state machine ([`StateMachine::fenced`]). A batch the old core's worker still
    /// had queued must not apply after the new core read where meta.db stands, or it applies
    /// twice. The old clone applies nothing more and keeps nothing of the batch; the new one
    /// goes on.
    #[tokio::test]
    async fn a_fenced_state_machine_applies_nothing_more() {
        let dir = tempfile::tempdir().unwrap();
        let mut old = open(dir.path());
        old.apply(vec![entry(1, "k1")]).await.unwrap();
        let mut new = old.fenced().await;
        let before = dump(&new);
        let late = old.apply(vec![entry(2, "k2")]).await;
        assert!(
            late.is_err(),
            "the old core's batch applied after the fence"
        );
        assert_eq!(dump(&new), before, "nothing of the late batch was kept");
        new.apply(vec![entry(2, "k2")]).await.unwrap();
        assert_ne!(dump(&new), before, "the new core goes on");
        assert!(new.lock().object("b", "k2", false).unwrap().is_some());
    }

    fn delete(index: u64, key: &str) -> Entry {
        Entry {
            log_id: LogId::new(openraft::CommittedLeaderId::new(1, 1), index),
            payload: EntryPayload::Normal(RaftRequest::Delete {
                bucket: "b".into(),
                key: key.into(),
                at: 5,
                if_match: None,
            }),
        }
    }

    /// Makes every write to `bucket_usage` fail on this replica alone: a Delete then fails after
    /// it wrote its tombstone, in the middle of its apply (a node-local IOERR, a full disk, a bug
    /// in one release).
    fn inject_usage_failure(sm: &StateMachine) {
        sm.lock()
            .conn
            .execute_batch(
                "create temp trigger inject_ins before insert on main.bucket_usage
                   begin select raise(abort, 'injected: the write failed'); end;
                 create temp trigger inject_upd before update on main.bucket_usage
                   begin select raise(abort, 'injected: the write failed'); end;",
            )
            .unwrap();
    }

    fn clear_injected(sm: &StateMachine) {
        sm.lock()
            .conn
            .execute_batch("drop trigger temp.inject_ins; drop trigger temp.inject_upd;")
            .unwrap();
    }

    /// B02: an entry whose apply failed half-way was committed anyway, with `last_applied`, and
    /// the replica went on with the next entries: its tombstone stood while its usage still
    /// counted the object, and no other replica held that state. Now the entry is all or
    /// nothing: the replica stops at it with nothing of it kept and `applied` where it was, and
    /// once the fault is gone it applies the same entries again and ends where the others are.
    #[tokio::test]
    async fn two_replicas_fed_the_same_log_with_a_failure_mid_apply_never_diverge() {
        let log = vec![
            entry(1, "k1"),
            entry(2, "k2"),
            delete(3, "k1"),
            entry(4, "k3"),
        ];
        let dir = tempfile::tempdir().unwrap();
        let mut a = open(&dir.path().join("a"));
        a.apply(log.clone()).await.unwrap();
        // b holds what a held after entry 2, and fails in the middle of entry 3
        let mut b = open(&dir.path().join("b"));
        b.apply(log[..2].to_vec()).await.unwrap();
        let mut at_two = open(&dir.path().join("c"));
        at_two.apply(log[..2].to_vec()).await.unwrap();
        inject_usage_failure(&b);
        let stopped = b.apply(log[2..].to_vec()).await;
        let err = stopped.expect_err("the replica stops at the entry it could not apply");
        assert!(err.to_string().contains("injected"), "{err}");
        let (applied, _) = b.applied_state().await.unwrap();
        assert_eq!(
            applied.map(|l| l.index),
            Some(2),
            "applied never moves past it"
        );
        assert_eq!(dump(&b), dump(&at_two), "nothing of entry 3 was kept");
        // the fault is gone (space freed, a restart): openraft applies from applied + 1 again
        clear_injected(&b);
        b.apply(log[2..].to_vec()).await.unwrap();
        assert_eq!(dump(&b), dump(&a), "identical, never divergent");

        // a failure every replica meets (a bug in the entry's apply) stops them all at the
        // same entry: identical again, and stopped
        let mut d = open(&dir.path().join("d"));
        let mut e = open(&dir.path().join("e"));
        for r in [&mut d, &mut e] {
            r.apply(log[..2].to_vec()).await.unwrap();
            inject_usage_failure(r);
            assert!(r.apply(log[2..].to_vec()).await.is_err());
        }
        assert_eq!(dump(&d), dump(&e));
        assert_eq!(dump(&d), dump(&at_two));
    }

    /// A snapshot damaged or lost on one device comes back from the other device's copy and
    /// says so (`meta_restored`). Before, the node only refused it (`meta_corrupt`) and kept
    /// one good copy fewer until the next hourly snapshot.
    #[tokio::test]
    async fn a_snapshot_damaged_or_lost_on_one_device_comes_back_from_the_other() {
        let dir = tempfile::tempdir().unwrap();
        let mirror = dir.path().join("mirror");
        let mut sm = open(dir.path()).with_snapshot_mirror(&mirror);
        sm.apply(vec![entry(1, "k1"), entry(2, "k2")])
            .await
            .unwrap();
        sm.build_snapshot().await.unwrap();
        let v = sm.verified_snapshot().unwrap();
        let good = std::fs::read(&v.path).unwrap();
        let mut bad = good.clone();
        let mid = bad.len() / 2;
        bad[mid] ^= 0xff;
        std::fs::write(&v.path, &bad).unwrap();
        assert!(sm.verified_snapshot().is_none());
        assert_eq!(sm.heal_snapshots().len(), 1);
        assert_eq!(std::fs::read(&v.path).unwrap(), good);
        assert_eq!(sm.verified_snapshot().unwrap().index, Some(2));
        std::fs::remove_file(&v.path).unwrap();
        assert_eq!(sm.heal_snapshots().len(), 1, "a deleted one too");
        assert_eq!(std::fs::read(&v.path).unwrap(), good);
        let on_mirror = mirror.join(v.path.file_name().unwrap());
        std::fs::write(&on_mirror, &bad).unwrap();
        assert_eq!(
            sm.heal_snapshots().len(),
            1,
            "and the mirror's from the SSD's"
        );
        assert_eq!(std::fs::read(&on_mirror).unwrap(), good);
        assert!(sm.heal_snapshots().is_empty(), "nothing left to heal");
    }

    /// X-DELTA-OFFSITE4-3: a snapshot the node cuts carries its cut time in its info file, and the copy
    /// reads it back through the verified snapshot: the off-site copier ages the snapshot by it. An info
    /// file from before the field reads as no cut time (additive: an older node reads the new file as well,
    /// `SnapInfo` has no `deny_unknown_fields`).
    #[tokio::test]
    async fn x_delta_offsite4_3_a_snapshot_carries_the_time_it_was_cut() {
        let dir = tempfile::tempdir().unwrap();
        let mut sm = open(dir.path());
        sm.apply(vec![entry(1, "k1")]).await.unwrap();
        let before = crate::util::now();
        sm.build_snapshot().await.unwrap();
        let cut = sm
            .verified_snapshot()
            .and_then(|v| v.cut_at)
            .expect("a snapshot this node cut says when");
        assert!(
            cut.get() >= before && cut.get() <= crate::util::now(),
            "cut at {} between {before} and now",
            cut.get()
        );
        // the info file of before the field
        let info: SnapInfo = read_info(&sm.snap_dir.join(CURRENT)).expect("the info file reads");
        let mut wire = serde_json::to_value(&info).unwrap();
        assert!(wire.get("cut_at").is_some(), "{wire}");
        wire.as_object_mut().unwrap().remove("cut_at");
        let old: SnapInfo = serde_json::from_value(wire).unwrap();
        assert_eq!(
            old.cut_at, None,
            "a file from before the field has no cut time"
        );
    }
}

#[cfg(test)]
#[path = "../review27/meta_sm.rs"]
mod review27;

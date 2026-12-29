//! The volume store: append-only volumes on every data disk, one writer thread per disk, reads by
//! locator on a bounded blocking pool, and a BLAKE3 check on every read.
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

pub mod faults;
pub mod shard;
pub mod volume;
pub mod writer;

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use azlin_proto::raft::Locator;
use bytes::Bytes;
use tokio::sync::Semaphore;

pub use faults::{
    CrashArm, DiskFault, EioRule, Faults, Latency, Misdirect, PowerCut, SlowThenDead, TornWrite,
};
use writer::DiskWriter;

/// Volumes rotate at 4 GiB; tests use smaller ones.
pub const DEFAULT_MAX_VOLUME: u64 = 4 * 1024 * 1024 * 1024;
/// Reads one disk serves at once on the blocking pool.
const READ_THREADS_PER_DISK: usize = 16;
/// Present in a disk's directory while its pieces move elsewhere. It survives restarts, so the
/// evacuation resumes.
pub const EVACUATING_MARKER: &str = "EVACUATING";
/// Marks the evacuation of the disk at `dir` as ended (it was emptied and may be pulled): if the
/// disk comes back, it was put back on purpose and serves again instead of evacuating once more
/// (DURABLE27 round 2: the marker had no generation, and a disk once evacuated evacuated again
/// at every return, for good).
pub fn evacuation_done(dir: &Path) -> io::Result<()> {
    let body = serde_json::json!({ "done_at": crate::util::now() }).to_string();
    crate::util::durable::DurableFile::new(dir.join(EVACUATING_MARKER)).replace(body.as_bytes())
}

/// Whether the disk at `dir` goes on evacuating at its open: its marker says an evacuation runs
/// (a marker from before, empty, says so too). One whose evacuation ended is removed: the disk
/// is back on purpose.
pub fn evacuating_at_open(dir: &Path) -> bool {
    let path = dir.join(EVACUATING_MARKER);
    let Ok(text) = crate::util::safe_fs::read_regular_string(&path, 4096) else {
        // none, or one that does not read: an unreadable marker evacuates (the safe side), and so does a
        // marker whose stat fails (X-DELTA-INTEGRITY3-12)
        // collapse-ok: a stat that fails is read as "there", the safe side; exists() read it as "none"
        return crate::util::present::present(&path).unwrap_or(true);
    };
    let done = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .is_some_and(|v| v.get("done_at").is_some());
    if done {
        log::warn!(target: "azlin::disk", "{}: its evacuation ended before; the disk is back and takes pieces again", dir.display());
        if let Err(e) = crate::util::durable::DurableFile::new(path).remove() {
            log::warn!(target: "azlin::disk", "{}: {EVACUATING_MARKER} stays: {e}", dir.display());
        }
        return false;
    }
    true
}

/// `garbage.json` is written at most this often per disk (seconds).
const GARBAGE_SAVE_SECS: i64 = 10;

/// One data disk of the store.
pub struct Disk {
    /// The directory's name, like `azlin-data0`. Locators name the disk by it.
    pub label: String,
    /// The disk's mount point (a plain directory in process mode).
    pub dir: PathBuf,
    /// The disk's writer thread.
    writer: DiskWriter,
    /// At most [`READ_THREADS_PER_DISK`] reads at once, so one slow disk cannot take the whole
    /// blocking pool.
    reads: Arc<Semaphore>,
    /// Garbage bytes per volume that meta.db does not count: pieces of writes that were never
    /// committed or never recorded. Persisted in `garbage.json`. meta.db counts the garbage of
    /// committed changes itself.
    garbage: Mutex<HashMap<u32, u64>>,
    /// When `garbage.json` was last written (unix seconds): at most once in
    /// [`GARBAGE_SAVE_SECS`], so a GC pass over many pieces does not sync the disk for each.
    garbage_saved: std::sync::atomic::AtomicI64,
    /// Set when a write failed (or the disk is full). No new pieces land here, and on a failed
    /// disk the slot audit counts the pieces as absent.
    pub failed: AtomicBool,
    /// No new pieces land here; `disks::evacuate` moves the existing ones away.
    pub evacuating: AtomicBool,
}

impl Disk {
    pub fn open(dir: &Path, max_volume_bytes: u64, faults: Arc<Faults>) -> io::Result<Disk> {
        std::fs::create_dir_all(dir)?;
        let label = dir
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "disk".into());
        let writer = DiskWriter::spawn(
            label.clone(),
            dir.to_path_buf(),
            azlin_proto::units::ByteSize::new(max_volume_bytes),
            faults,
        )?;
        let garbage = std::fs::read(dir.join("garbage.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Ok(Disk {
            label,
            dir: dir.to_path_buf(),
            writer,
            reads: Arc::new(Semaphore::new(READ_THREADS_PER_DISK)),
            garbage: Mutex::new(garbage),
            garbage_saved: std::sync::atomic::AtomicI64::new(0),
            failed: AtomicBool::new(false),
            evacuating: AtomicBool::new(evacuating_at_open(dir)),
        })
    }

    pub fn writable(&self) -> bool {
        !self.failed.load(Ordering::Relaxed) && !self.evacuating.load(Ordering::Relaxed)
    }

    /// `(used, total)` of this disk's filesystem.
    pub fn usage(&self) -> (u64, u64) {
        fs_usage(&self.dir)
    }
}

/// What the store checks before it opens a directory that appeared after the node's start: a
/// hot-added disk, a disk init mounted late, a disk plugged back, the operator's `disk rescan`. ONE
/// check for all of them, made in [`Store::add_disk`] (X-DELTA-NODE3-4): the late-mount look
/// made the owner check alone, and `rescan` opened any `azlin-data<N>` directory with no check at
/// all - a disk moved here from another server (marked for that node) with its writer thread and
/// tail repair, or the empty mount point of a disk that did not mount, as a disk in the RAM root.
#[derive(Debug, Clone)]
pub struct Admission {
    /// This node's id. A directory whose owner mark names another node, or does not read, is not
    /// this node's to open (the `data_dir` event says so); a new one is marked as this node's now
    /// ([`crate::s3d::owner::owned_dirs`], the check a start makes).
    pub node_id: u64,
    /// The kernel's table of mounts (`/proc/self/mounts`): the directory must be listed in it as an
    /// XFS mount, or it is the empty mount point of a disk that is not mounted - in the RAM root,
    /// where the disk's volume files would be written and then hidden by the next mount. None: no
    /// mount check (process mode, where the directories next to the open ones are the disks).
    pub mounts: Option<PathBuf>,
}

impl Admission {
    /// The admission of node `node_id`: the owner check, and - under init, not in `process_mode` - the
    /// mount check against the kernel's table of mounts. The one place a node's shape of it is decided
    /// ([`Store::open`] takes the value, so a store without a check cannot be made).
    pub fn for_node(node_id: u64, process_mode: bool) -> Admission {
        Admission {
            node_id,
            mounts: (!process_mode).then(|| PathBuf::from("/proc/self/mounts")),
        }
    }
}

/// Whether the kernel's table of mounts (`/proc/self/mounts`, `mounts`) lists `dir` as an XFS mount.
pub fn mounted_xfs(mounts: &str, dir: &Path) -> bool {
    let target = dir.to_string_lossy();
    mounts.lines().any(|l| {
        let mut f = l.split_whitespace();
        f.next();
        f.next() == Some(&*target) && f.next() == Some("xfs")
    })
}

/// The node's disks and the pieces on them.
pub struct Store {
    /// The open disks in label order. `add_disk` and `remove_disk` change the list at runtime.
    disks: RwLock<Vec<Arc<Disk>>>,
    /// The labels of every disk this process has opened, removed ones included: a disk let go of
    /// (evacuated, released) is not a disk that "appeared after start" ([`Store::ever_had`]).
    ever: Mutex<std::collections::BTreeSet<String>>,
    /// The chaos test hooks, shared with every disk's writer.
    pub faults: Arc<Faults>,
    /// The volume size limit, for disks added later.
    max_volume_bytes: u64,
    /// The round-robin position of [`Store::pick_disk`].
    next_disk: AtomicUsize,
    /// What a directory that appeared after start must show to be opened ([`Admission`]): given when the
    /// store is made ([`Store::open`]), so no store opens a late directory unchecked - a store without
    /// one was the "an empty anchor means no check" shape (X-DELTA-INTEGRITY3-13).
    admission: Admission,
    /// Piece bytes written since start ([`Store::io_bytes`], `/admin/status` `store_io`).
    pub bytes_written: AtomicU64,
    /// Piece bytes read and verified since start ([`Store::io_bytes`]).
    pub bytes_read: AtomicU64,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// No disk is writable.
    #[error("no usable disk")]
    NoDisk,
    /// A locator names a disk this node does not have.
    #[error("unknown disk {0}")]
    UnknownDisk(String),
    /// A read or a write failed.
    #[error("io: {0}")]
    Io(#[from] io::Error),
    /// The bytes on disk do not match the locator: treat the piece as missing.
    #[error("checksum mismatch on {disk} v{volume}@{offset}")]
    Corrupt {
        disk: String,
        volume: u32,
        offset: u64,
    },
}

/// Whether `name` is a data disk's directory: `azlin-data` and its number. A directory a disk
/// was moved aside to (`azlin-data0.unmounted`) is none.
pub fn is_data_dir_name(name: &str) -> bool {
    name.strip_prefix("azlin-data")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The `azlin-data<N>` directories next to `dirs` whose label none of `dirs` has, in name order:
/// the disks that appeared after `dirs` were named (a hot-added disk in process mode).
pub fn sibling_data_dirs(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let label = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_string());
    let known: std::collections::BTreeSet<String> = dirs.iter().filter_map(|d| label(d)).collect();
    let roots: std::collections::BTreeSet<PathBuf> = dirs
        .iter()
        .filter_map(|d| d.parent().map(Path::to_path_buf))
        .collect();
    let mut found = Vec::new();
    for root in roots {
        let Ok(rd) = std::fs::read_dir(&root) else {
            continue;
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "X-DELTA-INTEGRITY3-12 B: a hot-added disk's folder that cannot be looked at is not opened this time and is looked at again at the next rescan"
        )]
        let mut more: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_dir() && label(p).is_some_and(|l| is_data_dir_name(&l) && !known.contains(&l))
            })
            .collect();
        more.sort();
        found.extend(more);
    }
    found
}

impl Store {
    /// Opens every data directory as a disk; its label is the directory's file name (`azlin-data0`).
    /// `admission` is what a directory that appears later must show ([`Store::add_disk`]): there is no
    /// store without one.
    pub fn open(
        dirs: &[PathBuf],
        max_volume_bytes: u64,
        admission: Admission,
    ) -> io::Result<Store> {
        let faults = Arc::new(Faults::default());
        let disks = dirs
            .iter()
            .map(|dir| Disk::open(dir, max_volume_bytes, faults.clone()).map(Arc::new))
            .collect::<io::Result<Vec<_>>>()?;
        if disks.is_empty() {
            return Err(io::Error::new(io::ErrorKind::NotFound, "no data disks"));
        }
        Ok(Store {
            ever: Mutex::new(disks.iter().map(|d| d.label.clone()).collect()),
            disks: RwLock::new(disks),
            faults,
            max_volume_bytes,
            next_disk: AtomicUsize::new(0),
            admission,
            bytes_written: AtomicU64::new(0),
            bytes_read: AtomicU64::new(0),
        })
    }

    /// The disks in label order (a snapshot: `add_disk` / `remove_disk` change the list at runtime).
    pub fn disks(&self) -> Vec<Arc<Disk>> {
        self.disks.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// The kernel's table of mounts as the admission names it: none when no mount is required (no
    /// admission, or process mode); an error when the table does not read - which is no table of
    /// nothing mounted and none of everything.
    pub fn mount_table(&self) -> Option<io::Result<String>> {
        let path = self.admission.mounts.as_ref()?;
        Some(std::fs::read_to_string(path))
    }

    /// The one check of a directory that appeared after start ([`Admission`]): it is an XFS mount
    /// (when the node runs under init) and this node's, or new and marked as this node's now. The
    /// mount comes first: nothing is written - not even the owner mark - to the empty mount point of a
    /// disk that is not mounted. A directory that fails is refused with the reason in the error
    /// (kind `NotConnected`: not a mount, `PermissionDenied`: not this node's; the `data_dir` event of
    /// the owner check is raised on its own).
    fn admitted(&self, dir: &Path) -> io::Result<()> {
        let admission = &self.admission;
        if let Some(path) = &admission.mounts {
            let table = std::fs::read_to_string(path).map_err(|e| {
                io::Error::new(
                    e.kind(),
                    format!(
                        "{}: {e}: whether {} is mounted is not known",
                        path.display(),
                        dir.display()
                    ),
                )
            })?;
            if !mounted_xfs(&table, dir) {
                return Err(io::Error::new(
                    io::ErrorKind::NotConnected,
                    format!(
                        "{} is not an XFS mount (the empty mount point of a disk that did not mount?): it is not opened",
                        dir.display()
                    ),
                ));
            }
        }
        super::owner::owned_dirs(vec![dir.to_path_buf()], admission.node_id)
            .map(|_| ())
            .map_err(|e| io::Error::new(io::ErrorKind::PermissionDenied, format!("{e:#}")))
    }

    /// Opens a directory that appeared after start (a hot-added disk, a disk init mounted late, the
    /// operator's rescan) once it passes the [`Admission`] check.
    pub fn add_disk(&self, dir: &Path) -> io::Result<String> {
        self.admitted(dir)?;
        let disk = Disk::open(dir, self.max_volume_bytes, self.faults.clone())?;
        let label = disk.label.clone();
        let mut disks = self.disks.write().unwrap_or_else(|p| p.into_inner());
        if disks.iter().any(|d| d.label == label) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{label} is already open"),
            ));
        }
        disks.push(Arc::new(disk));
        disks.sort_by(|a, b| a.label.cmp(&b.label));
        self.ever
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(label.clone());
        Ok(label)
    }

    /// Whether this process has opened a disk of this label, whether it is open now or was let go of
    /// (evacuated, released): the node's own memory of the disks it has had.
    pub fn ever_had(&self, label: &str) -> bool {
        self.ever
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(label)
    }

    /// Looks next to the known disks for `azlin-data<N>` directories that are not open yet and
    /// opens them.
    pub fn rescan(&self) -> Vec<String> {
        let open: Vec<PathBuf> = self.disks().iter().map(|d| d.dir.clone()).collect();
        let mut added = Vec::new();
        for dir in sibling_data_dirs(&open) {
            match self.add_disk(&dir) {
                Ok(l) => added.push(l),
                Err(e) => log::warn!("rescan: {}: {e}", dir.display()),
            }
        }
        added
    }

    /// Forgets a disk (after its evacuation): no reads or writes go there any more.
    pub fn remove_disk(&self, label: &str) -> bool {
        let mut disks = self.disks.write().unwrap_or_else(|p| p.into_inner());
        let before = disks.len();
        disks.retain(|d| d.label != label);
        disks.len() != before
    }

    pub fn set_evacuating(&self, label: &str, on: bool) -> Result<(), StoreError> {
        let d = self
            .disk(label)
            .ok_or_else(|| StoreError::UnknownDisk(label.into()))?;
        d.evacuating.store(on, Ordering::Relaxed);
        let marker = d.dir.join(EVACUATING_MARKER);
        let marker = crate::util::durable::DurableFile::new(marker);
        if on {
            let body = serde_json::json!({ "since": crate::util::now() }).to_string();
            marker.replace(body.as_bytes())?;
        } else if let Err(e) = marker.remove() {
            // A marker left behind makes the disk evacuate again after a restart.
            log::warn!(target: "azlin::disk", "{label}: {EVACUATING_MARKER} stays: {e}");
        }
        Ok(())
    }

    pub fn disk(&self, label: &str) -> Option<Arc<Disk>> {
        self.disks
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .find(|d| d.label == label)
            .cloned()
    }

    /// Round-robin over disks that are neither failed nor evacuating.
    fn pick_disk(&self) -> Result<Arc<Disk>, StoreError> {
        let disks = self.disks.read().unwrap_or_else(|p| p.into_inner());
        let n = disks.len();
        if n == 0 {
            return Err(StoreError::NoDisk);
        }
        let start = self.next_disk.fetch_add(1, Ordering::Relaxed);
        (0..n)
            .filter_map(|i| disks.get(start.wrapping_add(i) % n))
            .find(|d| d.writable())
            .cloned()
            .ok_or(StoreError::NoDisk)
    }

    /// Appends one piece on the named disk (the rebalancer's targeted write).
    pub async fn put_piece_on(
        &self,
        label: &str,
        chunk_id: [u8; 16],
        data: Bytes,
        cold: bool,
    ) -> Result<Locator, StoreError> {
        if let Some(e) = self.faults.refused_write() {
            return Err(StoreError::Io(e));
        }
        let disk = self
            .disk(label)
            .ok_or_else(|| StoreError::UnknownDisk(label.into()))?;
        if !disk.writable() {
            return Err(StoreError::NoDisk);
        }
        let loc = disk.writer.write(chunk_id, data.clone(), cold).await?;
        self.bytes_written
            .fetch_add(data.len() as u64, Ordering::Relaxed);
        Ok(loc)
    }

    /// Appends one piece, synced, and returns where it landed. A disk whose write fails is marked
    /// failed and the next disk is tried, so one lost disk does not fail the write.
    pub async fn put_piece(
        &self,
        chunk_id: [u8; 16],
        data: Bytes,
        cold: bool,
    ) -> Result<Locator, StoreError> {
        // refused before a disk is tried: a disk whose write fails is marked failed below
        if let Some(e) = self.faults.refused_write() {
            return Err(StoreError::Io(e));
        }
        let mut last = None;
        let n = self.disks.read().unwrap_or_else(|p| p.into_inner()).len();
        for _ in 0..n {
            let disk = self.pick_disk()?;
            match disk.writer.write(chunk_id, data.clone(), cold).await {
                Ok(loc) => {
                    self.bytes_written
                        .fetch_add(data.len() as u64, Ordering::Relaxed);
                    return Ok(loc);
                }
                Err(e) if e.kind() == io::ErrorKind::StorageFull => {
                    log::warn!(target: "azlin::disk_full", "disk {} is full: {e}", disk.label);
                    disk.failed.store(true, Ordering::Relaxed);
                    last = Some(e);
                }
                Err(e) => {
                    log::error!(target: "azlin::disk_failed", "disk {} write failed, marking it failed: {e}", disk.label);
                    disk.failed.store(true, Ordering::Relaxed);
                    last = Some(e);
                }
            }
        }
        Err(last.map(StoreError::Io).unwrap_or(StoreError::NoDisk))
    }

    /// Reads and verifies one piece.
    pub async fn get_piece(&self, loc: &Locator) -> Result<Bytes, StoreError> {
        let disk = self
            .disk(&loc.disk)
            .ok_or_else(|| StoreError::UnknownDisk(loc.disk.clone()))?;
        if let Some(e) = self.faults.read_error(&disk.label) {
            return Err(StoreError::Io(e));
        }
        let _permit = disk
            .reads
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| StoreError::NoDisk)?;
        let path = volume::volume_path(&disk.dir, volume::is_cold(loc.volume), loc.volume);
        let loc = loc.clone();
        let faults = self.faults.clone();
        let label = disk.label.clone();
        let res = tokio::task::spawn_blocking(move || {
            if let Some(wait) = faults.io_delay(&label) {
                std::thread::sleep(wait);
            }
            let span = volume::needle_size(loc.len);
            if let Some(e) = faults.read_fault(&label, &path, loc.offset, span) {
                return Err(e);
            }
            let mut data = volume::read_needle(&path, loc.offset, loc.len, &loc.blake3)?;
            if faults.take_bitflip(&label) {
                if let Some(b) = data.first_mut() {
                    *b ^= 0x01;
                }
            }
            Ok::<Vec<u8>, io::Error>(data)
        })
        .await
        .map_err(|e| StoreError::Io(io::Error::other(e.to_string())))?;
        match res {
            Ok(data) => {
                // The fault hook corrupts after the file read; verify once more, as a real bit rot would fail.
                if blake3::hash(&data).as_bytes() != &loc.blake3 {
                    return Err(StoreError::Corrupt {
                        disk: loc.disk,
                        volume: loc.volume,
                        offset: loc.offset,
                    });
                }
                self.bytes_read
                    .fetch_add(data.len() as u64, Ordering::Relaxed);
                Ok(Bytes::from(data))
            }
            Err(e) if e.kind() == io::ErrorKind::InvalidData => Err(StoreError::Corrupt {
                disk: loc.disk,
                volume: loc.volume,
                offset: loc.offset,
            }),
            Err(e) => {
                if e.kind() == io::ErrorKind::NotFound {
                    log::warn!(target: "azlin::piece_missing", "piece not found on {} v{}@{}: {e}", loc.disk, loc.volume, loc.offset);
                }
                Err(StoreError::Io(e))
            }
        }
    }

    /// Whether the piece a locator names is on this node (for the slot audit): its needle header is
    /// at the locator's place. `false` for a disk this node does not have, a volume that does not
    /// exist, or another needle there (a replacement's fresh disks). A read error is an error, except
    /// on a disk marked failed: its pieces count as absent, they need the peers.
    pub async fn has_piece(&self, chunk_id: [u8; 16], loc: &Locator) -> Result<bool, StoreError> {
        let Some(disk) = self.disk(&loc.disk) else {
            return Ok(false);
        };
        let failed = disk.failed.load(Ordering::Relaxed);
        if let Some(e) = self.faults.read_error(&disk.label) {
            // a removed disk (the `disk-removed` fault) reads as a missing volume does
            return if failed || e.kind() == io::ErrorKind::NotFound {
                Ok(false)
            } else {
                Err(StoreError::Io(e))
            };
        }
        let _permit = disk
            .reads
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| StoreError::NoDisk)?;
        let path = volume::volume_path(&disk.dir, volume::is_cold(loc.volume), loc.volume);
        let (offset, len, blake3) = (loc.offset, loc.len, loc.blake3);
        let faults = self.faults.clone();
        let label = disk.label.clone();
        let res = tokio::task::spawn_blocking(move || {
            // only the header is read: a bad sector there fails the check like a real one
            let header = volume::HEADER_LEN as u64;
            if let Some(e) = faults.read_fault(&label, &path, offset, header) {
                return Err(e);
            }
            volume::needle_present(&path, offset, len, &chunk_id, &blake3)
        })
        .await
        .map_err(|e| StoreError::Io(io::Error::other(e.to_string())))?;
        match res {
            Ok(present) => Ok(present),
            Err(_) if failed => Ok(false),
            Err(e) => Err(StoreError::Io(e)),
        }
    }

    /// Records bytes that became garbage (overwritten, deleted, or never committed) on a volume.
    pub fn add_garbage(&self, loc: &Locator) {
        if let Some(d) = self.disk(&loc.disk) {
            let mut g = d.garbage.lock().unwrap_or_else(|p| p.into_inner());
            let n = g.entry(loc.volume).or_insert(0);
            *n = n.saturating_add(volume::needle_size(loc.len));
            // the counts are kept in memory too, and written at most every GARBAGE_SAVE_SECS: a
            // write skipped or failed loses them only across a restart (compaction then recounts
            // the volume)
            let t = crate::util::now();
            if t.saturating_sub(d.garbage_saved.load(Ordering::Relaxed)) < GARBAGE_SAVE_SECS {
                return;
            }
            d.garbage_saved.store(t, Ordering::Relaxed);
            let snapshot = g.clone();
            drop(g);
            let written = serde_json::to_vec(&snapshot)
                .map_err(io::Error::other)
                .and_then(|b| {
                    crate::util::durable::DurableFile::new(d.dir.join("garbage.json")).replace(&b)
                });
            if let Err(e) = written {
                log::warn!(target: "azlin::disk", "{}: garbage.json: {e}", d.label);
            }
        }
    }

    /// Piece bytes written and read since start, for `/admin/status` `store_io`.
    pub fn io_bytes(&self) -> (u64, u64) {
        (
            self.bytes_written.load(Ordering::Relaxed),
            self.bytes_read.load(Ordering::Relaxed),
        )
    }

    pub fn garbage_bytes(&self) -> u64 {
        self.disks()
            .iter()
            .map(|d| {
                d.garbage
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .values()
                    .sum::<u64>()
            })
            .sum()
    }

    /// `(used, total)` over all disks, from the filesystem.
    pub fn usage(&self) -> (u64, u64) {
        let mut used = 0;
        let mut total = 0;
        for d in self.disks() {
            let (u, t) = fs_usage(&d.dir);
            used += u;
            total += t;
        }
        (used, total)
    }

    pub fn failed_disks(&self) -> Vec<String> {
        self.disks()
            .iter()
            .filter(|d| d.failed.load(Ordering::Relaxed))
            .map(|d| d.label.clone())
            .collect()
    }
}

/// Process mode's disk sizes, by data directory: its "disks" are directories on the developer's
/// own filesystem, so the directory's size is what it uses and the size is given. Set once at
/// s3d's start from node.toml's `[dev] disk_total_bytes` ([`disk_totals`]), or by a test for its
/// own directory.
static DISK_TOTALS: Mutex<std::collections::BTreeMap<PathBuf, u64>> =
    Mutex::new(std::collections::BTreeMap::new());

/// Gives the disk at `dir` the size `total` (none: its filesystem's again).
pub fn set_disk_total(dir: &Path, total: Option<u64>) {
    let mut m = DISK_TOTALS.lock().unwrap_or_else(|p| p.into_inner());
    let mut names = vec![dir.to_path_buf()];
    names.extend(dir.canonicalize().ok());
    for name in names {
        match total {
            Some(t) => m.insert(name, t),
            None => m.remove(&name),
        };
    }
}

/// The size given to the disk `path` is on (the directory or one above it), if any.
pub fn disk_total(path: &Path) -> Option<u64> {
    let m = DISK_TOTALS.lock().unwrap_or_else(|p| p.into_inner());
    if m.is_empty() {
        return None;
    }
    path.ancestors().find_map(|a| m.get(a).copied())
}

/// What became of a size that node.toml gives every disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GivenSize {
    /// node.toml gives none.
    None,
    /// Every data directory of this plain process has it now.
    Taken,
    /// This node has real disks, or those of a virtual machine: it measures them, whatever node.toml
    /// says (TESTREVIEW27 store/mod.rs:724: a release node on real hardware once reported a size
    /// that somebody had set).
    PassedOver,
}

/// At s3d's start, once: node.toml's `[dev] disk_total_bytes` as the size of every data directory.
pub fn disk_totals(
    dirs: &[PathBuf],
    platform: super::platform::Platform,
    given: Option<azlin_proto::units::ByteSize>,
) -> GivenSize {
    let Some(size) = given else {
        return GivenSize::None;
    };
    if platform != super::platform::Platform::Process {
        log::warn!(target: "azlin::disk", "node.toml [dev] disk_total_bytes is set, but this node runs on {platform:?}: its disks' own sizes count");
        return GivenSize::PassedOver;
    }
    for d in dirs {
        set_disk_total(d, Some(size.get()));
    }
    GivenSize::Taken
}

/// `(used, total)` bytes of the filesystem a data disk is, as `df` counts them (statvfs), or a
/// process-mode disk's given size ([`disk_total`]).
#[cfg(unix)]
pub fn fs_usage(path: &Path) -> (u64, u64) {
    if let Some(total) = disk_total(path) {
        let used = dir_size(path);
        return (used, total.max(used));
    }
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return (0, 0);
    };
    let st = match rustix::fs::statvfs(c.as_c_str()) {
        Ok(st) => st,
        Err(e) => {
            log::warn!("statvfs {}: {}", path.display(), std::io::Error::from(e));
            return (dir_size(path), 0);
        }
    };
    let unit = st.f_frsize;
    let total = st.f_blocks * unit;
    let free = st.f_bfree * unit;
    (total.saturating_sub(free), total)
}

#[cfg(not(unix))]
pub fn fs_usage(path: &Path) -> (u64, u64) {
    let used = dir_size(path);
    match disk_total(path) {
        Some(total) => (used, total.max(used)),
        None => (used, used.max(1) * 8),
    }
}

/// The bytes under `path`, every file counted; a directory that is not there holds none, and a
/// file gone while it is counted holds none. Any other entry that does not read is an error,
/// never 0 bytes (K5: a burn-in's "nothing stored here" rests on it, and an unreadable volume
/// directory read as empty let a disk with data be wiped).
pub fn dir_bytes(path: &Path) -> io::Result<u64> {
    let rd = match std::fs::read_dir(path) {
        Ok(rd) => rd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let mut sum = 0u64;
    for e in rd {
        let e = e?;
        let bytes = match e.metadata() {
            Ok(m) if m.is_dir() => dir_bytes(&e.path())?,
            Ok(m) => m.len(),
            Err(err) if err.kind() == io::ErrorKind::NotFound => 0,
            Err(err) => return Err(err),
        };
        sum = sum.saturating_add(bytes);
    }
    Ok(sum)
}

/// The bytes under `path` for a usage figure: what reads is counted (see [`dir_bytes`] where a
/// decision rests on it).
pub fn dir_size(path: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(path) else {
        return 0;
    };
    rd.flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => dir_size(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CHAOSSTORE28: a rescan took every directory whose name began with `azlin-data`, so a disk
    /// moved aside (`azlin-data0.unmounted`, r01) came back as a disk of that name. Only
    /// `azlin-data<N>` is a disk.
    #[test]
    fn chaosstore28_a_rescan_opens_new_data_disks_and_nothing_moved_aside() {
        let root = tempfile::tempdir().unwrap();
        let at = |l: &str| root.path().join(l);
        for l in [
            "azlin-data0",
            "azlin-data0.unmounted",
            "azlin-data5",
            "azlin-datax",
        ] {
            std::fs::create_dir_all(at(l)).unwrap();
        }
        let store =
            Store::open(&[at("azlin-data0")], 1 << 20, Admission::for_node(1, true)).unwrap();
        assert_eq!(store.rescan(), vec!["azlin-data5".to_string()]);
        assert!(store.rescan().is_empty(), "a second rescan opened it again");
        let labels: Vec<String> = store.disks().iter().map(|d| d.label.clone()).collect();
        assert_eq!(labels, ["azlin-data0", "azlin-data5"]);
    }

    /// X-DELTA-NODE3-4: the operator's `disk rescan` (`Store::rescan`) opened every `azlin-data<N>`
    /// directory next to the open ones with no check at all, while the late-mount look made the owner
    /// check alone (X-DELTA-NODE2-9, in its own caller): a disk moved here from another server, marked
    /// for that node, was opened with its writer thread and its tail repair, and the empty mount point
    /// of a disk that did not mount - in the RAM root - became a disk of its own, its volume files
    /// written there and hidden by the next mount. The check is `Store::add_disk`'s now, one place for
    /// every way a disk appears after the start: under init (a table of mounts) the directory must be an
    /// XFS mount, and in any case it is this node's, or new and marked now. A mount point that is not
    /// mounted is written nothing - not even the owner mark. RED by the fix reverted: the other node's
    /// disk, the unmounted mount point and the disk whose mark does not read were opened.
    #[test]
    fn x_delta_node3_4_a_rescan_opens_neither_another_nodes_disk_nor_an_empty_mount_point() {
        use crate::s3d::owner::{mark, owner_of, Owner, OWNER_FILE};
        let root = tempfile::tempdir().unwrap();
        let at = |l: &str| root.path().join(l);
        let labels =
            |s: &Store| -> Vec<String> { s.disks().iter().map(|d| d.label.clone()).collect() };
        for l in [
            "azlin-data0",
            "azlin-data3",
            "azlin-data4",
            "azlin-data5",
            "azlin-data6",
        ] {
            std::fs::create_dir_all(at(l)).unwrap();
        }
        // data3 was another server's disk (node 7), mounted; data4 is the mount point of a disk that
        // did not mount (an empty directory, nothing mounted on it); data5 is a new disk, mounted;
        // data6 is mounted and its owner mark does not read
        mark(&at("azlin-data3"), 7).unwrap();
        std::fs::write(at("azlin-data6").join(OWNER_FILE), b"garbage").unwrap();
        let table = root.path().join("mounts");
        let mounted = |ls: &[&str]| -> String {
            ls.iter()
                .map(|l| format!("/dev/{l} {}/{l} xfs rw 0 0\n", root.path().display()))
                .collect()
        };
        std::fs::write(
            &table,
            mounted(&["azlin-data0", "azlin-data3", "azlin-data5", "azlin-data6"]),
        )
        .unwrap();
        let store = Store::open(
            &[at("azlin-data0")],
            1 << 20,
            Admission {
                node_id: 1,
                mounts: Some(table.clone()),
            },
        )
        .unwrap();
        assert_eq!(store.rescan(), vec!["azlin-data5".to_string()]);
        assert_eq!(labels(&store), ["azlin-data0", "azlin-data5"]);
        assert_eq!(
            owner_of(&at("azlin-data3"), 1),
            Owner::Other(7),
            "another node's disk: its mark is left as it was"
        );
        assert_eq!(
            std::fs::read_dir(at("azlin-data3")).unwrap().count(),
            1,
            "another node's disk was opened: it holds more than its mark"
        );
        assert_eq!(
            std::fs::read_dir(at("azlin-data4")).unwrap().count(),
            0,
            "something was written to the mount point of a disk that is not mounted"
        );
        assert_eq!(
            owner_of(&at("azlin-data5"), 1),
            Owner::Ours,
            "a new disk is marked as this node's"
        );
        assert!(
            matches!(owner_of(&at("azlin-data6"), 1), Owner::Unreadable(_)),
            "a mark that does not read is left as it is"
        );
        // the disk mounts after all: the next rescan opens it, marked as this node's
        std::fs::write(
            &table,
            mounted(&[
                "azlin-data0",
                "azlin-data3",
                "azlin-data4",
                "azlin-data5",
                "azlin-data6",
            ]),
        )
        .unwrap();
        assert_eq!(store.rescan(), vec!["azlin-data4".to_string()]);
        assert_eq!(owner_of(&at("azlin-data4"), 1), Owner::Ours);
        // a table that does not read is no table of everything mounted: nothing is opened
        std::fs::create_dir_all(at("azlin-data7")).unwrap();
        std::fs::remove_file(&table).unwrap();
        assert!(store.rescan().is_empty());
        assert_eq!(std::fs::read_dir(at("azlin-data7")).unwrap().count(), 0);
        assert_eq!(
            labels(&store),
            ["azlin-data0", "azlin-data4", "azlin-data5"]
        );
        // process mode: no table, the owner check alone - the directories next to the open ones are
        // the disks, and another node's is still not this one's
        let process = tempfile::tempdir().unwrap();
        let pat = |l: &str| process.path().join(l);
        for l in ["azlin-data0", "azlin-data1", "azlin-data2"] {
            std::fs::create_dir_all(pat(l)).unwrap();
        }
        mark(&pat("azlin-data1"), 7).unwrap();
        let store =
            Store::open(&[pat("azlin-data0")], 1 << 20, Admission::for_node(1, true)).unwrap();
        assert_eq!(store.rescan(), vec!["azlin-data2".to_string()]);
        assert_eq!(labels(&store), ["azlin-data0", "azlin-data2"]);
        assert_eq!(owner_of(&pat("azlin-data1"), 1), Owner::Other(7));
    }

    /// X-DELTA-INTEGRITY3-13: the owner check of a directory that appears after the start was wired by one
    /// call (`store.admit(..)` in `start`) whose result was dropped, and a store without an admission
    /// accepted everything - the shape "an empty anchor means no check". Now `Store::open` takes the
    /// admission, so no store exists without one (the signature is the guard: leaving the call out of
    /// `start` no longer compiles), and the one check every late directory passes - hot-added, mounted
    /// late, plugged back, the operator's rescan - is the store's from its making: a disk marked for
    /// another node is refused by `add_disk`, in process mode (the owner check) and under init (the
    /// mount check first: a table of mounts that does not read, or does not list the directory as XFS,
    /// refuses it too). `Admission::for_node` is the one place a node's shape of it is decided.
    #[test]
    fn x_delta_integrity3_13_a_store_checks_every_late_directory_from_its_making() {
        use crate::s3d::owner::{mark, owner_of, Owner};
        assert_eq!(Admission::for_node(7, true).mounts, None, "process mode");
        assert_eq!(
            Admission::for_node(7, false).mounts.as_deref(),
            Some(Path::new("/proc/self/mounts")),
            "under init"
        );
        assert_eq!(Admission::for_node(7, true).node_id, 7);
        let root = tempfile::tempdir().unwrap();
        let at = |l: &str| root.path().join(l);
        for l in ["azlin-data0", "azlin-data1", "azlin-data2"] {
            std::fs::create_dir_all(at(l)).unwrap();
        }
        mark(&at("azlin-data1"), 7).unwrap();
        for process_mode in [true, false] {
            let store = Store::open(
                &[at("azlin-data0")],
                1 << 20,
                Admission::for_node(1, process_mode),
            )
            .unwrap();
            let refused = store
                .add_disk(&at("azlin-data1"))
                .expect_err("another node's disk was opened by a store made for node 1");
            assert!(
                matches!(
                    refused.kind(),
                    io::ErrorKind::PermissionDenied
                        | io::ErrorKind::NotConnected
                        | io::ErrorKind::NotFound
                ),
                "process {process_mode}: {refused}"
            );
            assert_eq!(
                owner_of(&at("azlin-data1"), 1),
                Owner::Other(7),
                "process {process_mode}: its mark was left as it was"
            );
            assert_eq!(
                std::fs::read_dir(at("azlin-data1")).unwrap().count(),
                1,
                "process {process_mode}: another node's disk was opened: it holds more than its mark"
            );
            assert_eq!(store.disks().len(), 1, "process {process_mode}");
        }
        // the owner check alone (process mode) takes a new directory, marked as this node's
        let store =
            Store::open(&[at("azlin-data0")], 1 << 20, Admission::for_node(1, true)).unwrap();
        assert_eq!(store.add_disk(&at("azlin-data2")).unwrap(), "azlin-data2");
        assert_eq!(owner_of(&at("azlin-data2"), 1), Owner::Ours);
    }

    /// DURABLE27 round 2 (a K4 pattern): the EVACUATING marker had no generation. An evacuation
    /// that ended left it, and the disk put back evacuated again at every open, for good. The marker
    /// says running or ended; an ended one is removed at the open and the disk takes pieces.
    #[test]
    fn round2_a_disk_whose_evacuation_ended_takes_pieces_again_when_put_back() {
        let d = tempfile::tempdir().unwrap();
        assert!(!evacuating_at_open(d.path()), "no marker");
        std::fs::write(d.path().join(EVACUATING_MARKER), b"").unwrap();
        assert!(
            evacuating_at_open(d.path()),
            "a marker from before: it runs"
        );
        std::fs::write(d.path().join(EVACUATING_MARKER), br#"{"since":5}"#).unwrap();
        assert!(
            evacuating_at_open(d.path()),
            "an evacuation cut off by a restart goes on"
        );
        evacuation_done(d.path()).unwrap();
        assert!(
            !evacuating_at_open(d.path()),
            "an ended evacuation started again"
        );
        assert!(
            !d.path().join(EVACUATING_MARKER).exists(),
            "the ended marker stayed"
        );
        let disk = Disk::open(d.path(), 1 << 20, Arc::new(Faults::default())).unwrap();
        assert!(disk.writable());
    }

    /// X-DELTA-INTEGRITY3-12: an EVACUATING marker whose stat fails is not "no marker". A disk whose
    /// evacuation was running took pieces again when its marker could not be looked at (`exists()` false);
    /// the unreadable marker already evacuates, and so does one that cannot be looked at. RED by `exists()`.
    #[test]
    fn x_delta_integrity3_12_a_marker_that_cannot_be_looked_at_evacuates() {
        let d = tempfile::tempdir().unwrap();
        let marker = d.path().join(EVACUATING_MARKER);
        assert!(
            !evacuating_at_open(d.path()),
            "setup: no marker, no evacuation"
        );
        let planted = crate::util::present::fault::plant(&marker);
        assert!(
            evacuating_at_open(d.path()),
            "a marker that cannot be looked at was read as none"
        );
        assert_eq!(planted.fired(), 1);
    }

    /// K5 (ARCH27 PATTERN store/mod.rs:530-539): what a disk stores is an error when part of it
    /// does not read, never 0 bytes. Before the fix `dir_size` counted an unreadable directory as
    /// empty, so a burn-in took a disk with data for an empty one. (The fault: a symlink to
    /// itself, which root cannot list either.)
    #[cfg(unix)]
    #[test]
    fn k5_a_directory_that_does_not_read_counts_no_bytes_as_none() {
        let d = tempfile::tempdir().unwrap();
        let vols = d.path().join("volumes");
        std::fs::create_dir(&vols).unwrap();
        std::fs::write(vols.join("v00000001"), vec![7u8; 1000]).unwrap();
        assert_eq!(dir_bytes(&vols).unwrap(), 1000, "setup: it reads");
        assert_eq!(
            dir_bytes(&d.path().join("cold")).unwrap(),
            0,
            "no directory: none"
        );
        let looped = d.path().join("looped");
        std::os::unix::fs::symlink(&looped, &looped).unwrap();
        assert!(
            std::fs::read_dir(&looped).is_err(),
            "setup: the directory does not read (the fault fired)"
        );
        assert!(
            dir_bytes(&looped).is_err(),
            "K5: a directory that does not read counts as empty"
        );
        assert_eq!(dir_size(&looped), 0, "the usage figure counts what reads");
    }

    /// K10 (TESTREVIEW27 review27/pg.rs:89): a process-mode disk's given size belongs to its own
    /// directory (and those below it); another disk, another test's, keeps its filesystem's.
    #[cfg(unix)]
    #[test]
    fn k10_a_given_disk_size_is_its_own_directory_s_only() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::create_dir_all(a.path().join("shards")).unwrap();
        set_disk_total(a.path(), Some(1_000_000));
        assert_eq!(fs_usage(&a.path().join("shards")).1, 1_000_000);
        let (_, other) = fs_usage(b.path());
        assert!(
            other != 1_000_000 && other > 64 * 1024 * 1024,
            "another disk keeps its filesystem: {other}"
        );
        set_disk_total(a.path(), None);
        assert_ne!(fs_usage(a.path()).1, 1_000_000);
    }

    /// TESTREVIEW27 store/mod.rs:724: `disk_total_bytes` is a process-mode disk's size only. A
    /// process takes it; a node on real disks or a VM's ignores it and measures its filesystem.
    #[test]
    fn a_given_disk_size_counts_on_a_process_node_only() {
        use super::super::platform::Platform;
        let d = tempfile::tempdir().unwrap();
        let dirs = vec![d.path().to_path_buf()];
        let given = Some(azlin_proto::units::ByteSize::new(1_000_000));
        for platform in [Platform::Hardware, Platform::Vm] {
            assert_eq!(
                disk_totals(&dirs, platform, given),
                GivenSize::PassedOver,
                "{platform:?}"
            );
            assert_ne!(
                fs_usage(d.path()).1,
                1_000_000,
                "{platform:?} took the given size"
            );
        }
        assert_eq!(disk_totals(&dirs, Platform::Process, None), GivenSize::None);
        assert_ne!(fs_usage(d.path()).1, 1_000_000);
        assert_eq!(
            disk_totals(&dirs, Platform::Process, given),
            GivenSize::Taken
        );
        assert_eq!(fs_usage(d.path()).1, 1_000_000);
        set_disk_total(d.path(), None);
    }

    /// A data disk's total is its filesystem's size, not a multiple of the bytes in the directory.
    /// Otherwise a node's fill would look the same whatever it held, and capacity planning and the
    /// full-disk refusal would never see a disk fill up.
    #[cfg(unix)]
    #[test]
    fn a_disk_reports_its_filesystem_not_a_multiple_of_its_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("f"), vec![0u8; 4096]).unwrap();
        let (used, total) = fs_usage(dir.path());
        assert!(
            total > 64 * 1024 * 1024,
            "total {total} B: the filesystem's size, not 8 x the directory's 4 KiB"
        );
        assert!(used > 0 && used <= total, "used {used} of {total}");
    }

    #[tokio::test]
    async fn a_piece_is_present_on_the_store_that_wrote_it_and_absent_on_a_fresh_one() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(
            &[dir.path().join("azlin-data0")],
            64 * 1024,
            Admission::for_node(1, true),
        )
        .unwrap();
        let data = Bytes::from(vec![3u8; 9000]);
        let loc = store.put_piece([8; 16], data, false).await.unwrap();
        assert!(store.has_piece([8; 16], &loc).await.unwrap());
        let other = store.has_piece([9; 16], &loc).await.unwrap();
        assert!(!other, "another chunk id at that place");
        // a replacement node: the same disk labels, fresh disks
        let fresh_dir = tempfile::tempdir().unwrap();
        let fresh = Store::open(
            &[fresh_dir.path().join("azlin-data0")],
            64 * 1024,
            Admission::for_node(1, true),
        )
        .unwrap();
        let old = fresh.has_piece([8; 16], &loc).await.unwrap();
        assert!(!old, "the old node's locator on a fresh disk");
        let mut elsewhere = loc.clone();
        elsewhere.disk = "azlin-data7".into();
        let unknown = store.has_piece([8; 16], &elsewhere).await.unwrap();
        assert!(!unknown, "a disk this node does not have");
    }

    #[tokio::test]
    async fn a_node_that_refuses_writes_fails_every_piece_write_and_leaves_its_disks_alone() {
        let dir = tempfile::tempdir().unwrap();
        let at = |label: &str| dir.path().join(label);
        let disks = [at("azlin-data0"), at("azlin-data1")];
        let store = Store::open(&disks, 64 * 1024, Admission::for_node(1, true)).unwrap();
        let data = Bytes::from(vec![3u8; 1000]);
        let relaxed = std::sync::atomic::Ordering::Relaxed;
        store.faults.refuse_writes.store(true, relaxed);
        for i in 0..4u8 {
            let refused = store.put_piece([i; 16], data.clone(), false).await;
            assert!(refused.is_err(), "write {i}: {refused:?}");
        }
        let cold = store.put_piece([9; 16], data.clone(), true).await;
        assert!(cold.is_err(), "a cold write too");
        let named = store.put_piece_on("azlin-data1", [8; 16], data.clone(), false);
        let on = named.await;
        assert!(on.is_err(), "a write to a named disk too");
        let failed = store.disks().iter().any(|d| d.failed.load(relaxed));
        assert!(!failed, "the node refuses; its disks did not fail");
        store.faults.clear();
        let loc = store.put_piece([5; 16], data.clone(), false).await.unwrap();
        let back = store.get_piece(&loc).await.unwrap();
        assert_eq!(back, data, "writes again once cleared");
    }

    #[tokio::test]
    async fn the_store_counts_the_piece_bytes_it_writes_and_reads() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(
            &[dir.path().join("azlin-data0")],
            64 * 1024,
            Admission::for_node(1, true),
        )
        .unwrap();
        assert_eq!(store.io_bytes(), (0, 0));
        let data = Bytes::from(vec![1u8; 700]);
        let loc = store.put_piece([1; 16], data.clone(), false).await.unwrap();
        store.get_piece(&loc).await.unwrap();
        store.get_piece(&loc).await.unwrap();
        assert_eq!(store.io_bytes(), (700, 1400), "(written, read)");
    }

    #[tokio::test]
    async fn put_get_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let d0 = dir.path().join("azlin-data0");
        let d1 = dir.path().join("azlin-data1");
        let store = Store::open(
            &[d0.clone(), d1.clone()],
            64 * 1024,
            Admission::for_node(1, true),
        )
        .unwrap();
        let data = Bytes::from(vec![5u8; 20_000]);
        // TESTREVIEW27 (store/mod.rs:630): with 10 identical pieces a locator that pointed at
        // another piece's needle read back "equal". Each piece has bytes of its own here.
        let piece = |i: u8| -> Bytes {
            (0..20_000u32)
                .map(|j| (j as u8).wrapping_mul(31).wrapping_add(i))
                .collect::<Vec<u8>>()
                .into()
        };
        let mut locs = Vec::new();
        for i in 0..10u8 {
            locs.push(store.put_piece([i; 16], piece(i), false).await.unwrap());
        }
        assert!(
            locs.iter().any(|l| l.disk == "azlin-data0")
                && locs.iter().any(|l| l.disk == "azlin-data1"),
            "round robin"
        );
        assert!(
            locs.iter().any(|l| l.volume > 1),
            "volumes rotate at the cap"
        );
        for (i, l) in locs.iter().enumerate() {
            assert_eq!(
                store.get_piece(l).await.unwrap(),
                piece(i as u8),
                "piece {i} reads back as written"
            );
        }
        // a locator naming another piece's place does not read back as this piece
        let (a, b) = (&locs[0], &locs[2]);
        let swapped = Locator {
            offset: b.offset,
            volume: b.volume,
            disk: b.disk.clone(),
            ..a.clone()
        };
        assert_ne!(
            store.get_piece(&swapped).await.ok(),
            Some(piece(0)),
            "piece 0's hash at piece 2's place"
        );
        store.faults.set(
            "azlin-data0",
            DiskFault {
                bitflip_reads: 1,
                ..Default::default()
            },
        );
        let i0 = locs.iter().position(|l| l.disk == "azlin-data0").unwrap();
        let l0 = &locs[i0];
        assert!(matches!(
            store.get_piece(l0).await,
            Err(StoreError::Corrupt { .. })
        ));
        assert_eq!(
            store.get_piece(l0).await.unwrap(),
            piece(i0 as u8),
            "the next read is fine again"
        );
        store.faults.set(
            "azlin-data0",
            DiskFault {
                enospc: true,
                ..Default::default()
            },
        );
        let l = store
            .put_piece([99; 16], data.clone(), false)
            .await
            .unwrap();
        assert_eq!(l.disk, "azlin-data1", "a full disk is skipped");
        store.add_garbage(&l);
        assert_eq!(store.garbage_bytes(), volume::needle_size(20_000));
    }
}

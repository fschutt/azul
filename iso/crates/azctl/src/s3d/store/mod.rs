//! The volume store (§4.5, §11.2): append-only volumes on every data disk, one writer thread per disk,
//! reads by locator on a bounded blocking pool, BLAKE3 checked on every read.

pub mod faults;
pub mod volume;
pub mod writer;

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use azlin_proto::raft::Locator;
use bytes::Bytes;
use tokio::sync::Semaphore;

pub use faults::{DiskFault, Faults};
use writer::DiskWriter;

/// Volumes rotate at 4 GiB (§4.5); tests use smaller.
pub const DEFAULT_MAX_VOLUME: u64 = 4 * 1024 * 1024 * 1024;
const READ_THREADS_PER_DISK: usize = 16;

pub struct Disk {
    pub label: String,
    pub dir: PathBuf,
    writer: DiskWriter,
    reads: Arc<Semaphore>,
    /// Garbage bytes in volumes of this disk from writes that never committed (D30), plus what the
    /// state machine reports for this slot. Persisted in `garbage.json`.
    garbage: Mutex<HashMap<u32, u64>>,
    pub failed: std::sync::atomic::AtomicBool,
}

pub struct Store {
    pub disks: Vec<Arc<Disk>>,
    pub faults: Arc<Faults>,
    next_disk: AtomicUsize,
    pub bytes_written: AtomicU64,
    pub bytes_read: AtomicU64,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("no usable disk")]
    NoDisk,
    #[error("unknown disk {0}")]
    UnknownDisk(String),
    #[error("io: {0}")]
    Io(#[from] io::Error),
    /// The bytes on disk do not match the locator: treat as missing (§4.3).
    #[error("checksum mismatch on {disk} v{volume}@{offset}")]
    Corrupt {
        disk: String,
        volume: u32,
        offset: u64,
    },
}

impl Store {
    /// Opens every data directory as a disk; its label is the directory's file name (`azlin-data0`).
    pub fn open(dirs: &[PathBuf], max_volume_bytes: u64) -> io::Result<Store> {
        let faults = Arc::new(Faults::default());
        let mut disks = Vec::new();
        for dir in dirs {
            std::fs::create_dir_all(dir)?;
            let label = dir
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "disk".into());
            let writer =
                DiskWriter::spawn(label.clone(), dir.clone(), max_volume_bytes, faults.clone())?;
            let garbage = std::fs::read(dir.join("garbage.json"))
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default();
            disks.push(Arc::new(Disk {
                label,
                dir: dir.clone(),
                writer,
                reads: Arc::new(Semaphore::new(READ_THREADS_PER_DISK)),
                garbage: Mutex::new(garbage),
                failed: std::sync::atomic::AtomicBool::new(false),
            }));
        }
        if disks.is_empty() {
            return Err(io::Error::new(io::ErrorKind::NotFound, "no data disks"));
        }
        Ok(Store {
            disks,
            faults,
            next_disk: AtomicUsize::new(0),
            bytes_written: AtomicU64::new(0),
            bytes_read: AtomicU64::new(0),
        })
    }

    pub fn disk(&self, label: &str) -> Option<&Arc<Disk>> {
        self.disks.iter().find(|d| d.label == label)
    }

    /// Round-robin over disks that are not failed, skipping ones the fault hooks have removed.
    fn pick_disk(&self) -> Result<&Arc<Disk>, StoreError> {
        let n = self.disks.len();
        let start = self.next_disk.fetch_add(1, Ordering::Relaxed);
        (0..n)
            .map(|i| &self.disks[(start + i) % n])
            .find(|d| !d.failed.load(Ordering::Relaxed))
            .ok_or(StoreError::NoDisk)
    }

    /// Appends one piece, fsynced, and returns where it landed. A disk whose write fails is marked failed
    /// and the next disk is tried (§5: "disk lost").
    pub async fn put_piece(
        &self,
        chunk_id: [u8; 16],
        data: Bytes,
        cold: bool,
    ) -> Result<Locator, StoreError> {
        let mut last = None;
        for _ in 0..self.disks.len() {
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
            .ok_or_else(|| StoreError::UnknownDisk(loc.disk.clone()))?
            .clone();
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
            if let Some(ms) = faults.slow_io_ms(&label) {
                std::thread::sleep(std::time::Duration::from_millis(ms));
            }
            let mut data = volume::read_needle(&path, loc.offset, loc.len, &loc.blake3)?;
            if faults.take_bitflip(&label) && !data.is_empty() {
                data[0] ^= 0x01;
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

    /// Records bytes that became garbage (overwritten, deleted, or never committed) on a volume.
    pub fn add_garbage(&self, loc: &Locator) {
        if let Some(d) = self.disk(&loc.disk) {
            let mut g = d.garbage.lock().expect("lock");
            *g.entry(loc.volume).or_insert(0) += volume::needle_size(loc.len);
            let snapshot = g.clone();
            drop(g);
            let _ = std::fs::write(
                d.dir.join("garbage.json"),
                serde_json::to_vec(&snapshot).expect("json"),
            );
        }
    }

    pub fn garbage_bytes(&self) -> u64 {
        self.disks
            .iter()
            .map(|d| d.garbage.lock().expect("lock").values().sum::<u64>())
            .sum()
    }

    /// `(used, total)` over all disks, from the filesystem.
    pub fn usage(&self) -> (u64, u64) {
        let mut used = 0;
        let mut total = 0;
        for d in &self.disks {
            let (u, t) = fs_usage(&d.dir);
            used += u;
            total += t;
        }
        (used, total)
    }

    pub fn failed_disks(&self) -> Vec<String> {
        self.disks
            .iter()
            .filter(|d| d.failed.load(Ordering::Relaxed))
            .map(|d| d.label.clone())
            .collect()
    }

    /// Bytes in volume files of this node (what it stores, including garbage).
    pub fn volume_bytes(&self) -> u64 {
        self.disks
            .iter()
            .map(|d| {
                ["volumes", "cold"]
                    .iter()
                    .map(|sub| {
                        std::fs::read_dir(d.dir.join(sub))
                            .map(|rd| {
                                rd.flatten()
                                    .filter_map(|e| e.metadata().ok())
                                    .map(|m| m.len())
                                    .sum::<u64>()
                            })
                            .unwrap_or(0)
                    })
                    .sum::<u64>()
            })
            .sum()
    }
}

#[cfg(unix)]
pub fn fs_usage(path: &Path) -> (u64, u64) {
    // Without `unsafe` (statvfs needs it), approximate from the directory's own size and a large total;
    // the init process reports real disk sizes from `/sys/class/block` (§4.8).
    let used = dir_size(path);
    let total = std::env::var("AZLIN_DISK_TOTAL")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(used.max(1) * 8);
    (used, total.max(used))
}

#[cfg(not(unix))]
pub fn fs_usage(path: &Path) -> (u64, u64) {
    let used = dir_size(path);
    (used, used.max(1) * 8)
}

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

    #[tokio::test]
    async fn put_get_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let d0 = dir.path().join("azlin-data0");
        let d1 = dir.path().join("azlin-data1");
        let store = Store::open(&[d0.clone(), d1.clone()], 64 * 1024).unwrap();
        let data = Bytes::from(vec![5u8; 20_000]);
        let mut locs = Vec::new();
        for i in 0..10u8 {
            locs.push(store.put_piece([i; 16], data.clone(), false).await.unwrap());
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
        for l in &locs {
            assert_eq!(store.get_piece(l).await.unwrap(), data);
        }
        store.faults.set(
            "azlin-data0",
            DiskFault {
                bitflip_reads: 1,
                ..Default::default()
            },
        );
        let l0 = locs.iter().find(|l| l.disk == "azlin-data0").unwrap();
        assert!(matches!(
            store.get_piece(l0).await,
            Err(StoreError::Corrupt { .. })
        ));
        assert_eq!(
            store.get_piece(l0).await.unwrap(),
            data,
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

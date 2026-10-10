//! Faults the chaos tests inject into the store: bit flips, I/O errors, a full disk, slow disks and
//! a pulled disk. They are set through `POST /admin/fault`, which exists only when test hooks are
//! on. The hooks are always compiled in, so the tests run the same code paths as production.

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::RwLock;

use serde::{Deserialize, Serialize};

/// The faults of one disk, as `/admin/fault` takes them and `/admin/status` shows them.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DiskFault {
    /// Every write fails ([`Faults::write_error`]).
    pub fail_writes: bool,
    /// Every read fails ([`Faults::read_error`]).
    pub fail_reads: bool,
    /// Every write fails with "no space left on device".
    pub enospc: bool,
    /// Each read of a needle waits this long first. Writes are not slowed.
    pub slow_io_ms: Option<u64>,
    /// Flip one bit in the next N reads from this disk ([`Faults::take_bitflip`]).
    pub bitflip_reads: u64,
    /// Pulled while running: every read and write fails with `NotFound`.
    pub removed: bool,
}

#[derive(Default)]
pub struct Faults {
    /// The faults per disk label.
    disks: RwLock<HashMap<String, DiskFault>>,
    /// Meant to refuse every write (for the "Turso stale" and drain tests). Set by
    /// `/admin/fault`, but nothing reads it.
    pub refuse_writes: AtomicBool,
}

impl Faults {
    pub fn set(&self, disk: &str, f: DiskFault) {
        self.disks
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .insert(disk.to_string(), f);
    }

    pub fn clear(&self) {
        self.disks.write().unwrap_or_else(|p| p.into_inner()).clear();
        self.refuse_writes.store(false, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> HashMap<String, DiskFault> {
        self.disks.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn get(&self, disk: &str) -> Option<DiskFault> {
        self.disks.read().unwrap_or_else(|p| p.into_inner()).get(disk).cloned()
    }

    pub fn slow_io_ms(&self, disk: &str) -> Option<u64> {
        self.get(disk).and_then(|f| f.slow_io_ms)
    }

    pub fn write_error(&self, disk: &str) -> Option<io::Error> {
        let f = self.get(disk)?;
        if f.removed {
            return Some(io::Error::new(
                io::ErrorKind::NotFound,
                "disk removed (fault)",
            ));
        }
        if f.enospc {
            return Some(io::Error::new(
                io::ErrorKind::StorageFull,
                "no space left on device (fault)",
            ));
        }
        if f.fail_writes {
            return Some(io::Error::other("write error (fault)"));
        }
        None
    }

    pub fn read_error(&self, disk: &str) -> Option<io::Error> {
        let f = self.get(disk)?;
        if f.removed {
            return Some(io::Error::new(
                io::ErrorKind::NotFound,
                "disk removed (fault)",
            ));
        }
        if f.fail_reads {
            return Some(io::Error::other("read error (fault)"));
        }
        None
    }

    /// Whether to corrupt this read; decrements the counter.
    pub fn take_bitflip(&self, disk: &str) -> bool {
        let mut map = self.disks.write().unwrap_or_else(|p| p.into_inner());
        match map.get_mut(disk) {
            Some(f) if f.bitflip_reads > 0 => {
                f.bitflip_reads -= 1;
                true
            }
            _ => false,
        }
    }
}

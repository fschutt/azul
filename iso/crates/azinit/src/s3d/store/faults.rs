//! Test hooks in the store (§16.4, process mode): bit flips, I/O errors, ENOSPC, slow disks. Set through
//! `POST /admin/fault` in `dev` builds; always compiled so the chaos tests run the same code paths.

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::RwLock;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DiskFault {
    pub fail_writes: bool,
    pub fail_reads: bool,
    pub enospc: bool,
    pub slow_io_ms: Option<u64>,
    /// Flip one bit in the next N reads from this disk.
    pub bitflip_reads: u64,
    /// Removed while running: every I/O fails with ENODEV.
    pub removed: bool,
}

#[derive(Default)]
pub struct Faults {
    disks: RwLock<HashMap<String, DiskFault>>,
    /// Global: refuse every write (used by "Turso stale" and drain tests).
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

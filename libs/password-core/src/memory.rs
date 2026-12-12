//! What the device can give a key derivation, asked before the derivation runs.
//!
//! Argon2id takes its memory at once. A vault of this build asks for 512 MiB. A device with less
//! free memory can kill the app, and the person is left with a vault that does not open and no
//! word why. So the free memory is read first. When it is short, the unlock stops with the need
//! named. Nothing was derived and nothing was written, and the person can try again.
//!
//! The core cannot read the memory of a device. The app hands in a function with the limits
//! ([`crate::container::Limits`]). A test hands in a function that answers a fixed number. The
//! reading is asked at each use and nothing is kept between two uses.

use std::fmt;

use crate::crypto::VaultError;

/// A reading of the free memory, in KiB. The function answers `None` when the system does not say.
#[derive(Clone, Copy)]
pub struct FreeMemory {
    read: Option<fn() -> Option<u64>>,
}

impl FreeMemory {
    /// No reading. The derivation is tried. Its memory is taken fallibly, so a device that
    /// cannot give it still gets an error and no abort.
    #[must_use]
    pub const fn unknown() -> FreeMemory {
        FreeMemory { read: None }
    }

    /// The memory `read` reports.
    #[must_use]
    pub const fn reading(read: fn() -> Option<u64>) -> FreeMemory {
        FreeMemory { read: Some(read) }
    }

    /// The free memory now, in KiB. `None` when there is no reading or the system does not say.
    #[must_use]
    pub fn free_kib(&self) -> Option<u64> {
        self.read.and_then(|read| read())
    }

    /// Whether `need_kib` can be had. A device that does not say is taken to have it.
    ///
    /// # Errors
    ///
    /// `NotEnoughMemory` when the reading is below `need_kib`. It names both numbers.
    pub fn require(&self, need_kib: u32) -> Result<(), VaultError> {
        match self.free_kib() {
            Some(free_kib) if free_kib < u64::from(need_kib) => {
                Err(VaultError::NotEnoughMemory { need_kib, free_kib })
            }
            _ => Ok(()),
        }
    }
}

impl Default for FreeMemory {
    fn default() -> FreeMemory {
        FreeMemory::unknown()
    }
}

impl fmt::Debug for FreeMemory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.read.is_some() {
            "FreeMemory(a reading)"
        } else {
            "FreeMemory(unknown)"
        })
    }
}

impl PartialEq for FreeMemory {
    fn eq(&self, other: &FreeMemory) -> bool {
        self.read.map(|read| read as usize) == other.read.map(|read| read as usize)
    }
}

impl Eq for FreeMemory {}

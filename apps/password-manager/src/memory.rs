//! The free memory of this device, in KiB. The vault asks for it before the master password's
//! Argon2id runs (`azpasswordcore::memory`), so that a device that is short of memory is told the
//! need and nothing is changed.

/// The memory the system says is available now. `None` when it does not say, and on iOS, where
/// the app has no such reading: the derivation is tried there and its memory is taken fallibly.
#[cfg(not(target_os = "ios"))]
#[must_use]
pub fn free_kib() -> Option<u64> {
    // sysinfo 0.40 answers `System::new` with a Result: a system it cannot read says no reading.
    let mut system = sysinfo::System::new().ok()?;
    system.refresh_memory();
    let kib = system.available_memory() / 1024;
    (kib > 0).then_some(kib)
}

/// The memory the system says is available now: no reading on iOS.
#[cfg(target_os = "ios")]
#[must_use]
pub fn free_kib() -> Option<u64> {
    None
}

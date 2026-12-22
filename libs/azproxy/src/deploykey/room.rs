//! The disk of a server belongs to all its sites, and a full one stops all of them. So what comes with a deploy key is taken only while
//! `free-disk-mb` ([`crate::limits`]) stay free after it. A package of 20 MiB may be 2 GiB unpacked: the size counts that the disk will hold.
//!
//! The files of the owner are not held back: they may be what repairs a server.

use std::{fs, path::Path};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{filelock, sdtfile::SdtFile};
use azul_storage::{beneath::free_space, cap::Cap};

use crate::{limits::Limits, store::Store};

pub static NO_ROOM: &str = "deploy-no-room";

const MIB: u64 = 1024 * 1024;
/// What a file takes on the disk beside its bytes, at most: the rest of its last block, and a folder of its own.
const BESIDE: u64 = 2 * 4096;

/// The bytes that the version `file` takes on the disk: its files, and the signed file that stays beside them.
#[must_use]
pub fn unpacked(file: &SdtFile) -> u64 {
    file.index.entries.iter().fold(file.index.size, |sum, entry| sum.saturating_add(entry.unpacked).saturating_add(BESIDE))
}

/// The bytes that are free on the disk of the proxy whose folder is `root`; `None` when the system does not say.
#[must_use]
pub fn free(root: &Path) -> Option<u64> {
    match free_space(root) {
        Cap::Known(bytes) => Some(bytes),
        Cap::Unknown(_) => None,
    }
}

fn gib(bytes: u64) -> String {
    format!("{:.1} GiB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
}

/// That the disk of a proxy has less room than `free-disk-mb`: a sentence for its owner.
#[must_use]
pub fn problem(proxy: &Store, limits: &Limits) -> Option<String> {
    let keep = limits.free_disk_mb.saturating_mul(MIB);
    let free = free(proxy.proxy_root())?;
    (free < keep).then(|| format!("{} of the disk are free, below {}: deploy keys take nothing until there is room (setting free-disk-mb)", gib(free), gib(keep)))
}

/// The disk in one line of `azproxy status`.
#[must_use]
pub fn describe(proxy: &Store, limits: &Limits) -> String {
    match (problem(proxy, limits), free(proxy.proxy_root())) {
        (Some(problem), _) => format!("PROBLEM: {problem}"),
        (None, Some(free)) => format!("{} free (deploy keys leave {}, setting free-disk-mb)", gib(free), gib(limits.free_disk_mb.saturating_mul(MIB))),
        (None, None) => "the system does not say how much is free".to_string(),
    }
}

/// Whether `bytes` more fit on the disk of the proxy of `site`.
///
/// # Errors
///
/// [`NO_ROOM`] when less than `free-disk-mb` would stay free, or when the system does not say how much is.
pub fn check(site: &Store, bytes: u64, limits: &Limits) -> Result<(), Failure> {
    let keep = limits.free_disk_mb;
    if keep == 0 {
        return Ok(());
    }
    let refuse = |words: String| Err(Failure::new(exit::REFUSED, NO_ROOM, words));
    match free(site.proxy_root()) {
        Some(free) if free >= bytes.saturating_add(keep.saturating_mul(MIB)) => Ok(()),
        Some(_) => refuse(format!("the disk of the server is too full: this version needs {} MiB, and {keep} MiB have to stay free (its setting free-disk-mb)", bytes.div_ceil(MIB))),
        // Not known is not enough: the key is told, and the owner can turn the look off with 0.
        None => refuse("the server cannot say how much room its disk has (its setting free-disk-mb)".to_string()),
    }
}

/// [`check`] for a version that is unpacked now. One at a time on this proxy, for as long as the returned file is held: two that are unpacked
/// at the same moment would both count the same room as theirs.
///
/// # Errors
///
/// As [`check`], and an IO failure (74) of the lock.
pub fn take(site: &Store, bytes: u64, limits: &Limits) -> Result<fs::File, Failure> {
    let lock = filelock::beside(&site.proxy_root().join("deploy-room"));
    let held = filelock::hold(&lock).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))?;
    check(site, bytes, limits)?;
    Ok(held)
}

#[cfg(all(test, unix))]
#[path = "room_test.rs"]
pub(crate) mod tests;

//! The free space of the disk that holds the jobs. A job that starts on a full disk writes half a file and says something that is not
//! true, so azci looks first:
//!
//! - below `[disk] keep_free_mb` (4096 by default, at most a tenth of the disk) the files of finished jobs go, the oldest first
//!   (`retention.rs` says which), unless `[storage] when_full` is `fail`;
//! - when the disk is still below it, a new job is refused, and the answer says how much is free;
//! - a job that runs is stopped when the disk falls below an eighth of it. It has failed then, with the disk as its reason.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use crate::{
    job::Store,
    mesh::settings::{self, Settings},
    retention,
    textfmt::size,
};

/// How much stays free when `ci.toml` says nothing, in MiB.
pub const KEEP_FREE_MB: u64 = 4096;
/// A job that runs is stopped below this part of it.
const STOP_PART: u64 = 8;
/// How often the disk is looked at while a job runs.
const LOOK_EVERY: Duration = Duration::from_secs(2);

/// What the disk is now: all of it and the free part, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Disk {
    pub total: u64,
    pub free: u64,
}

/// The disk below `folder`, or the nearest folder above it that is there. `None` when the system does not say.
pub fn look(folder: &Path) -> Option<Disk> {
    let at = folder.ancestors().find(|at| at.exists())?;
    crate::system::disk_kb(at).map(|(total, free)| Disk { total: total << 10, free: free << 10 })
}

/// The bytes that stay free on a disk of this size.
pub fn keep_free(settings: &Settings, disk: Disk) -> u64 {
    (settings.disk_keep_free_mb.unwrap_or(KEEP_FREE_MB) << 20).min(disk.total / 10)
}

/// The sentence of a refusal.
fn low(disk: Disk, keep: u64) -> String {
    format!("the disk has {} free, and azci keeps {} free ([disk] keep_free_mb of ci.toml)", size(disk.free), size(keep))
}

/// Whether a new job may start: a low disk is cleaned first. `look` reads the disk, `clean` frees at least so many bytes if it can.
pub fn admit_with(settings: &Settings, look: &dyn Fn() -> Option<Disk>, clean: &mut dyn FnMut(u64)) -> Result<(), String> {
    let Some(disk) = look() else { return Ok(()) };
    let keep = keep_free(settings, disk);
    if disk.free >= keep {
        return Ok(());
    }
    clean(keep - disk.free);
    match look() {
        Some(after) if after.free < keep => Err(low(after, keep)),
        _ => Ok(()),
    }
}

/// [`admit_with`] for the folder of the store.
pub fn admit(store: &Store) -> Result<(), String> {
    let settings = settings::load(store);
    admit_with(&settings, &|| look(&store.root), &mut |bytes| {
        if let Some(line) = retention::free_up(store, bytes) {
            eprintln!("AzCI: the disk is low: {line}");
        }
    })
}

/// The same for a native job of another member: nothing is cleaned for it. What would go are the folders of finished jobs of the person, and whoever may
/// send jobs would decide about those.
pub fn admit_a_member(store: &Store) -> Result<(), String> {
    admit_with(&settings::load(store), &|| look(&store.root), &mut |_| {})
}

/// Looks at the disk while a job runs.
pub struct Watch {
    folder: std::path::PathBuf,
    stop_below: u64,
    looked: Instant,
}

impl Watch {
    pub fn start(store: &Store) -> Watch {
        let stop_below = look(&store.root).map_or(0, |disk| keep_free(&settings::load(store), disk) / STOP_PART);
        Watch { folder: store.root.clone(), stop_below, looked: Instant::now() }
    }

    /// The same for a process that knows its job folder and not the store: the default settings.
    #[cfg_attr(not(feature = "mesh"), allow(dead_code))]
    pub fn over(folder: &Path) -> Watch {
        let stop_below = look(folder).map_or(0, |disk| keep_free(&Settings::default(), disk) / STOP_PART);
        Watch { folder: folder.to_path_buf(), stop_below, looked: Instant::now() }
    }

    #[cfg(test)]
    pub fn with(folder: &Path, stop_below: u64) -> Watch {
        Watch { folder: folder.to_path_buf(), stop_below, looked: Instant::now().checked_sub(LOOK_EVERY).unwrap_or_else(Instant::now) }
    }

    /// Why the job has to stop, when the disk is nearly full. Looks every two seconds at most.
    pub fn full(&mut self) -> Option<String> {
        if self.looked.elapsed() < LOOK_EVERY {
            return None;
        }
        self.looked = Instant::now();
        let disk = look(&self.folder)?;
        (disk.free < self.stop_below).then(|| format!("the disk is full ({} free): the job was stopped before its files broke", size(disk.free)))
    }
}

#[cfg(test)]
#[path = "disk_guard_test.rs"]
mod tests;

//! The room on the disk that a native job on a Mac needs before it starts.
//!
//! It comes from the job and not from a number for all: what the last run of the same job took on this Mac, else the `disk` of the line `native` in
//! azci.json, which is the most that any job of the repository may take. One with neither starts when there is room at all, may take what is there, and is
//! measured by that.

use std::{collections::BTreeMap, fmt, path::{Path, PathBuf}};

use crate::{
    fsio,
    own_end::NoBox,
    own_limits::{Limits, FLOOR_MB},
};

/// The least that any job starts with, in MB.
const LEAST_MB: u64 = 512;
/// The most jobs that are remembered.
const MOST_JOBS: usize = 500;
const MOST_BYTES: u64 = 256 << 10;

/// Where the number comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    /// `native.disk` of azci.json.
    Line,
    LastRun,
    /// It has not run here.
    Unmeasured,
}

impl fmt::Display for From {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            From::Line => "native.disk of azci.json",
            From::LastRun => "its last run, and a quarter more",
            From::Unmeasured => "the least for a job that has not run here",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Need {
    pub megabytes: u64,
    pub from: From,
}

fn file(store: &Path) -> PathBuf {
    store.join("mac-box-disk.json")
}

/// What each job took. When the file is missing or damaged, the list is empty and the jobs are measured again.
fn known(store: &Path) -> BTreeMap<String, u64> {
    // drop: said above, the numbers come back with the next runs
    fsio::read_text_capped(&file(store), MOST_BYTES).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// What the job `name` needs. `line`: the disk that its repository names, in MB.
pub fn need(store: &Path, name: &str, line: Option<u64>) -> Need {
    match (known(store).get(name), line) {
        (Some(took), _) => Need { megabytes: took.saturating_add(took / 4).max(LEAST_MB), from: From::LastRun },
        (None, Some(megabytes)) => Need { megabytes, from: From::Line },
        (None, None) => Need { megabytes: LEAST_MB, from: From::Unmeasured },
    }
}

/// Notes what a run of the job took.
pub fn note(store: &Path, name: &str, megabytes: u64) -> Result<(), String> {
    let file = file(store);
    fsio::locked(&file.with_extension("lock"), || {
        let mut all = known(store);
        if all.len() >= MOST_JOBS && !all.contains_key(name) {
            all.clear();
        }
        all.insert(name.to_string(), megabytes);
        fsio::write_whole(&file, serde_json::to_string(&all).map_err(|e| e.to_string())?)
    })
}

impl Need {
    /// A try is as small as its limits.
    pub fn of_a_try(limits: Limits) -> Need {
        Need { megabytes: limits.disk.min(LEAST_MB), from: From::Unmeasured }
    }

    /// The limits of the job on the disk of `folder`: never more than what is free beyond that what stays free.
    pub fn fits(self, folder: &Path, limits: Limits) -> Result<Limits, NoBox> {
        let free = crate::system::disk_kb(folder).ok_or("the free room of the disk is not known")?.1 / 1024;
        self.fits_in(free, limits)
    }

    fn fits_in(self, free: u64, limits: Limits) -> Result<Limits, NoBox> {
        let there = free.saturating_sub(FLOOR_MB);
        if there < self.megabytes {
            return Err(NoBox::NoRoom { free, needs: self.megabytes, from: self.from, stays: FLOOR_MB });
        }
        Ok(Limits { disk: limits.disk.min(there), ..limits })
    }
}

#[cfg(test)]
#[path = "mac_room_test.rs"]
mod tests;

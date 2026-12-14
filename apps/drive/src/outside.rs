//! What the window reads from outside itself that a picture then shows: the time of day and the free space of the disk.
//!
//! A scene of the end-to-end runs is a picture of a window, and two runs of one commit must give one picture. Two readings
//! of the computer made them differ: the Date modified column printed the clock's `HH:MM` for the files the run itself had
//! written, and the drive's space pie and its percent came from the free space of the runner's disk. The state owns this
//! struct. A normal window holds [`Outside::real`], which reads the real clock and the real disk and changes nothing. A
//! test build (cargo feature `test-hooks`) whose script names the values holds them fixed:
//!
//! - `AZDRIVE_E2E_NOW`: the window's "now", seconds since 1970. A file's date is shown as the file's own, but never later
//!   than this: a window with a fixed clock does not see a file from after its own time (the files a run writes).
//! - `AZDRIVE_E2E_DISK`: `<total>,<free>`, the bytes of every local drive's volume.
//!
//! A value that does not read, or lies outside the limits, is ignored with one line on stderr; the window then reads the real
//! one. A shipped AzDrive reads neither switch, as it reads none of the timing switches of the scripts (X-AR5b-24).

use chrono::{DateTime, Local, TimeZone};

use azul::file::FilePath;

/// The switch that fixes the window's now.
pub(crate) const NOW_VAR: &str = "AZDRIVE_E2E_NOW";
/// The switch that fixes the volumes' size and free space.
pub(crate) const DISK_VAR: &str = "AZDRIVE_E2E_DISK";

/// The latest now a switch may name: 1 January 2100.
const MOST_NOW: i64 = 4_102_444_800;
/// The largest volume a switch may name: 1 EiB.
const MOST_BYTES: u64 = 1 << 60;

/// The window's readings of the clock and the disk: real, or fixed by a test build's script.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Outside {
    /// The fixed now, seconds since 1970; `None`: the clock.
    now: Option<i64>,
    /// The fixed `(total, free)` bytes of a local volume; `None`: the disk.
    disk: Option<(u64, u64)>,
}

impl Outside {
    /// The real clock and the real disk.
    #[must_use]
    pub(crate) const fn real() -> Self {
        Self {
            now: None,
            disk: None,
        }
    }

    /// The readings of this run: fixed where a test build's script says so, else real.
    #[must_use]
    pub(crate) fn of_this_run() -> Self {
        Self::declared(cfg!(feature = "test-hooks"), |name| {
            std::env::var(name).ok()
        })
    }

    /// [`Self::of_this_run`] for a build that reads the switches (`test_build`) or not, with the environment `var`.
    #[must_use]
    pub(crate) fn declared(test_build: bool, var: impl Fn(&str) -> Option<String>) -> Self {
        if !test_build {
            return Self::real();
        }
        let now = var(NOW_VAR).and_then(|text| read_now(&text));
        let disk = var(DISK_VAR).and_then(|text| read_disk(&text));
        Self { now, disk }
    }

    /// The window's now, seconds since 1970.
    #[must_use]
    pub(crate) fn now(&self) -> i64 {
        self.now
            .unwrap_or_else(|| i64::try_from(crate::actions::now_secs()).unwrap_or(i64::MAX))
    }

    /// The window's now as a local time.
    #[must_use]
    pub(crate) fn local_now(&self) -> DateTime<Local> {
        match self.now {
            Some(secs) => Local
                .timestamp_opt(secs, 0)
                .single()
                .unwrap_or_else(Local::now),
            None => Local::now(),
        }
    }

    /// The date of a file as the window shows it: the file's own. With a fixed clock never later than the clock.
    #[must_use]
    pub(crate) fn seen(&self, modified: Option<u64>) -> Option<u64> {
        match self.now.and_then(|now| u64::try_from(now).ok()) {
            Some(now) => modified.map(|at| at.min(now)),
            None => modified,
        }
    }

    /// The size and the free bytes of the volume that holds `root`: the fixed ones, else the disk's.
    #[must_use]
    pub(crate) fn disk(&self, root: &str) -> Option<(u64, u64)> {
        if self.disk.is_some() {
            return self.disk;
        }
        FilePath::create(root)
            .disk_space()
            .into_option()
            .map(|space| (space.total, space.free))
    }
}

impl Default for Outside {
    fn default() -> Self {
        Self::real()
    }
}

/// A now of a switch: seconds since 1970 between 1 and [`MOST_NOW`]; anything else is said and ignored.
fn read_now(text: &str) -> Option<i64> {
    match text.trim().parse::<i64>() {
        Ok(secs) if (1..=MOST_NOW).contains(&secs) => Some(secs),
        _ => {
            eprintln!("{NOW_VAR}: `{text}` is not seconds since 1970 between 1 and {MOST_NOW}; the clock is read");
            None
        }
    }
}

/// A volume of a switch: `<total>,<free>` bytes, the total up to [`MOST_BYTES`], the free bytes not over it; anything else
/// is said and ignored.
fn read_disk(text: &str) -> Option<(u64, u64)> {
    let parsed = text.split_once(',').and_then(|(total, free)| {
        Some((
            total.trim().parse::<u64>().ok()?,
            free.trim().parse::<u64>().ok()?,
        ))
    });
    match parsed {
        Some((total, free)) if total <= MOST_BYTES && free <= total => Some((total, free)),
        _ => {
            eprintln!("{DISK_VAR}: `{text}` is not `<total>,<free>` bytes with the free bytes not over the total; the disk is read");
            None
        }
    }
}

#[cfg(test)]
#[path = "outside_test.rs"]
mod outside_test;

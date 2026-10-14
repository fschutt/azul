//! The burn-in of a data disk, run by the node before the disk may take customer data.
//!
//! A run is a thread of its own per disk, at the lowest I/O priority. It writes the free space
//! of the disk's file system with the self-describing pattern of
//! `azlin_proto::disklife::burnin`, reads every byte back and compares it, has init run the
//! disk's short and long self-tests and read SMART before and after, and lets `judge` decide.
//! The node signs the record (Turso's `burnin_records`, which the map's gate checks) and, when the
//! run passed, writes the marker without which the shard store refuses to write to the disk.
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

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::disklife::burnin::{Marker, Phase, Progress};
use azlin_proto::inventory::BurnInRecord;
use azlin_proto::keys::Seed;
use serde::{Deserialize, Serialize};

use super::health::HealthFiles;
use super::store::faults::Faults;

/// The directory of a run on its disk: the pattern files, the run's state, the records that wait
/// for Turso.
pub const BURNIN_DIR: &str = "burnin";

/// The disk a run is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BurnInDisk {
    /// The data directory's label (`azlin-data3`): the run's name on this node.
    pub label: String,
    /// The data directory: the disk's file system.
    pub dir: PathBuf,
    /// The disk's serial: in the signed record (sealed in Turso), never in the clear.
    pub serial: String,
    /// The disk's tag, how the map and Turso name it.
    pub tag: String,
    pub model: String,
    /// The device's size: the write pass's coverage is measured against it.
    pub capacity_bytes: u64,
}

/// How a run works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Bytes per pattern file.
    pub file_bytes: u64,
    /// Bytes per write and per read.
    pub io_bytes: usize,
    /// Free space the pass leaves to the node's own files: at least `reserve_min`, and
    /// `reserve_permille` of the file system.
    pub reserve_min: u64,
    pub reserve_permille: u64,
    /// At most this many bytes are written (a process-mode directory on a shared disk).
    pub max_bytes: Option<u64>,
    /// Write and read past the page cache (`O_DIRECT`, Linux).
    pub direct: bool,
    /// How often a self-test's state is looked at.
    pub poll: Duration,
    /// How long a fresh SMART reading may take to arrive.
    pub reading_wait: Duration,
    /// How long each self-test may take before it counts as not run.
    pub short_max: Duration,
    pub long_max: Duration,
    /// Tests only: the run stops after this phase as if s3d had died, leaving its state.
    pub halt_after: Option<Phase>,
}

impl Config {
    /// A disk of the image: 1 GiB files written and read 4 MiB at a time past the page cache;
    /// half a percent of the file system stays free; a long self-test may take three days.
    pub fn image() -> Config {
        Config {
            file_bytes: 1 << 30,
            io_bytes: 4 << 20,
            reserve_min: 1 << 30,
            reserve_permille: 5,
            max_bytes: None,
            direct: true,
            poll: Duration::from_secs(30),
            reading_wait: Duration::from_secs(120),
            short_max: Duration::from_secs(30 * 60),
            long_max: Duration::from_secs(72 * 3600),
            halt_after: None,
        }
    }

    /// A process-mode directory: 64 MiB, so a dev stack burns its "disks" in in seconds.
    pub fn process() -> Config {
        Config {
            file_bytes: 16 << 20,
            io_bytes: 1 << 20,
            reserve_min: 0,
            reserve_permille: 0,
            max_bytes: Some(64 << 20),
            direct: false,
            poll: Duration::from_millis(200),
            reading_wait: Duration::from_secs(5),
            short_max: Duration::from_secs(5),
            long_max: Duration::from_secs(5),
            halt_after: None,
        }
    }
}

/// A finished run's record and its signature, as it waits on the disk for Turso.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRecord {
    pub record: BurnInRecord,
    pub sig: String,
}

/// The node's burn-ins: at most one run per disk.
pub struct BurnIns {
    node_id: u64,
    seed: Seed,
    health: HealthFiles,
    faults: Arc<Faults>,
    cfg: Config,
}

impl BurnIns {
    pub fn new(
        node_id: u64,
        seed: Seed,
        health: HealthFiles,
        faults: Arc<Faults>,
        cfg: Config,
    ) -> Arc<BurnIns> {
        Arc::new(BurnIns {
            node_id,
            seed,
            health,
            faults,
            cfg,
        })
    }

    /// Starts a run on `disk` and returns its id. The caller checked that it may start
    /// (`disklife::burnin::may_start`); a disk with a run going on is refused here.
    pub fn start(self: &Arc<Self>, disk: BurnInDisk) -> Result<String, String> {
        let _ = (
            disk,
            self.node_id,
            &self.seed,
            &self.health,
            &self.faults,
            &self.cfg,
        );
        Err("not built".into())
    }

    /// Resumes the run whose state on `disk` says it did not finish (s3d stopped during it);
    /// returns its id.
    pub fn resume(self: &Arc<Self>, disk: BurnInDisk) -> Option<String> {
        let _ = disk;
        None
    }

    /// Asks the run on `label` to stop; false when none runs.
    pub fn abort(&self, label: &str) -> bool {
        let _ = label;
        false
    }

    pub fn running(&self, label: &str) -> bool {
        let _ = label;
        false
    }

    /// The running or the last run of `label` in this process.
    pub fn progress(&self, label: &str) -> Option<Progress> {
        let _ = label;
        None
    }

    /// Every run of this process.
    pub fn all(&self) -> Vec<Progress> {
        Vec::new()
    }

    /// Waits at most `timeout` for the run on `label` to end (finished, aborted or cut off);
    /// its state then.
    pub fn wait(&self, label: &str, timeout: Duration) -> Option<Progress> {
        let _ = (label, timeout);
        None
    }

    /// The median write and read rates of this node's finished runs of `model`, except on
    /// `except`; None with fewer than two.
    pub fn sibling_rates(&self, model: &str, except: &str) -> (Option<u32>, Option<u32>) {
        let _ = (model, except);
        (None, None)
    }
}

/// The marker on the disk mounted at `dir`; None when there is none.
pub fn read_marker(dir: &Path) -> Result<Option<Marker>, String> {
    let _ = dir;
    Ok(None)
}

/// The records on the disk at `dir` that wait for Turso, with their files.
pub fn pending_records(dir: &Path) -> Vec<(PathBuf, RunRecord)> {
    let _ = dir;
    Vec::new()
}

#[cfg(test)]
#[path = "burnin_tests.rs"]
mod tests;

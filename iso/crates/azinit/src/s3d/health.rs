//! The data disks' health as s3d sees it: the readings init leaves for it, and the requests s3d
//! leaves for init.
//!
//! s3d runs without `CAP_SYS_RAWIO` and without access to `/dev/sd*`, so it cannot talk to a
//! disk's firmware. init does (`init::smartd`): it reads every data disk every 10 minutes and on
//! request, and writes one `azlin_proto::disklife::health::DiskHealth` per disk to
//! [`HEALTH_DIR`]`/<label>.json`. s3d asks for a fresh reading or a self-test by leaving a file
//! named after the [`HealthRequest`] in init's request directory. In process mode there is no
//! init: a dev stack or a chaos test puts a [`FAKE_FILE`] into a data directory instead, so the
//! burn-in and the monitoring rules run against counters it chooses.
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

use azlin_proto::disklife::health::{DiskHealth, TestKind, HEALTH_MAX_BYTES};

use super::repair::Smart;

/// Where init leaves the readings: root's directory, so s3d can read but never forge them.
pub const HEALTH_DIR: &str = "/run/azlin/health";
/// A process-mode data directory's stand-in for init's reading.
pub const FAKE_FILE: &str = "fake-health.json";
/// A reading older than this means init's reader is stuck (a disk that hangs in the kernel).
pub const STALE_SECS: i64 = 30 * 60;

/// What s3d asks init to do with one data disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HealthRequest {
    /// Read the disk now (a burn-in wants a fresh reading before and after).
    ReadNow { label: String },
    /// Start a self-test of `kind` in the background; `None` aborts the one running.
    SelfTest {
        label: String,
        kind: Option<TestKind>,
    },
}

impl HealthRequest {
    /// The request file's name: `health-<label>`, `selftest-short-<label>`,
    /// `selftest-long-<label>` or `selftest-abort-<label>`.
    pub fn file_name(&self) -> String {
        String::new()
    }

    /// The request a file name stands for; None for any other name (init's mount requests). The
    /// label is not checked here: init acts only on labels of disks it mounted itself.
    pub fn parse(name: &str) -> Option<HealthRequest> {
        let _ = name;
        None
    }

    pub fn label(&self) -> &str {
        match self {
            HealthRequest::ReadNow { label } | HealthRequest::SelfTest { label, .. } => label,
        }
    }
}

/// Whether `name` is a health request (init's mount loop leaves those to the health reader).
pub fn is_health_request(name: &str) -> bool {
    HealthRequest::parse(name).is_some()
}

/// Where s3d finds the readings and leaves its requests.
#[derive(Debug, Clone)]
pub struct HealthFiles {
    /// init's readings ([`HEALTH_DIR`] on the image).
    dir: PathBuf,
    /// init's request directory; None in process mode, where no init answers.
    requests: Option<PathBuf>,
    /// Read [`FAKE_FILE`] in the data directory instead of init's readings.
    process_mode: bool,
}

impl HealthFiles {
    /// The image's files when s3d runs under init, else process mode.
    pub fn detect() -> HealthFiles {
        if super::upgrade::under_init() {
            HealthFiles {
                dir: PathBuf::from(HEALTH_DIR),
                requests: Some(PathBuf::from(super::disks::REQUEST_DIR)),
                process_mode: false,
            }
        } else {
            HealthFiles::process()
        }
    }

    pub fn process() -> HealthFiles {
        HealthFiles {
            dir: PathBuf::new(),
            requests: None,
            process_mode: true,
        }
    }

    /// Image-like files in other directories (tests).
    pub fn at(dir: &Path, requests: &Path) -> HealthFiles {
        HealthFiles {
            dir: dir.to_path_buf(),
            requests: Some(requests.to_path_buf()),
            process_mode: false,
        }
    }

    pub fn process_mode(&self) -> bool {
        self.process_mode
    }

    /// The newest reading of the disk mounted at `data_dir`: None while there is none yet (init
    /// has not read it, or a process-mode directory without a fake). An unreadable, oversized or
    /// broken file is an error the caller reports.
    pub fn read(&self, data_dir: &Path) -> Result<Option<DiskHealth>, String> {
        let _ = (data_dir, &self.dir, HEALTH_MAX_BYTES);
        Ok(None)
    }

    /// Leaves `r` for init. Process mode has no init: an error says so.
    pub fn request(&self, r: &HealthRequest) -> Result<(), String> {
        let _ = (r, &self.requests);
        Err("not built".into())
    }
}

/// A reading as the hourly `disk_health` row's values. No reading means "healthy, no data".
pub fn to_smart(h: Option<&DiskHealth>) -> Smart {
    let _ = h;
    Smart {
        healthy: true,
        ..Smart::default()
    }
}

#[cfg(test)]
#[path = "health_tests.rs"]
mod tests;

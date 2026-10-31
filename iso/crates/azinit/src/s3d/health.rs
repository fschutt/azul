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
use std::sync::atomic::{AtomicBool, Ordering};

use azlin_proto::disklife::health::{DiskHealth, TestKind, HEALTH_MAX_BYTES};

use super::repair::Smart;

/// Where init leaves the readings: root's directory, so s3d can read but never forge them.
pub const HEALTH_DIR: &str = "/run/azlin/health";
/// A process-mode data directory's stand-in for init's reading.
pub const FAKE_FILE: &str = "fake-health.json";
/// A reading older than this means init's reader is stuck (a disk that hangs in the kernel).
pub const STALE_SECS: i64 = 30 * 60;

/// init's list of the whole disks it found blank (no file system, no partition table: a head of
/// zeros), in [`HEALTH_DIR`]: new disks the operator may have formatted.
pub const BLANK_FILE: &str = "blank-disks.json";

/// [`BLANK_FILE`]'s content.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BlankList {
    /// When init looked, unix seconds.
    pub at: i64,
    /// Kernel names of the blank whole disks (`sdm`).
    pub disks: Vec<String>,
    /// The rescan request this list answers (the request file's content): s3d waits for its own
    /// before it reads the disks the rescan mounted. Empty for the lists made at boot and after
    /// a format.
    #[serde(default)]
    pub rescan: String,
}

/// How init's format of a blank disk ended, as [`format_answer_path`] holds it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FormatAnswer {
    pub disk: String,
    pub label: String,
    /// Formatted and mounted at `/data/<label>`.
    pub ok: bool,
    /// Why not, when not.
    pub error: Option<String>,
    pub at: i64,
}

/// The label a new data disk gets: the lowest `azlin-data<N>` (N up to 99) no disk in `used`
/// has; none when all are taken.
pub fn next_data_label(used: &[String]) -> Option<String> {
    (0..100u32)
        .map(|n| format!("azlin-data{n}"))
        .find(|l| !used.iter().any(|u| u == l))
}

/// Where init answers s3d's request to format `disk`.
pub fn format_answer_path(disk: &str) -> PathBuf {
    Path::new(HEALTH_DIR).join(format!("format-{disk}.json"))
}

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
        match self {
            HealthRequest::ReadNow { label } => format!("health-{label}"),
            HealthRequest::SelfTest { label, kind } => {
                let what = match kind {
                    Some(TestKind::Short) => "short",
                    Some(TestKind::Long) => "long",
                    None => "abort",
                };
                format!("selftest-{what}-{label}")
            }
        }
    }

    /// The request a file name stands for; None for any other name (init's mount requests). The
    /// label is not checked here: init acts only on labels of disks it mounted itself.
    pub fn parse(name: &str) -> Option<HealthRequest> {
        let label = |l: &str| (!l.is_empty()).then(|| l.to_string());
        if let Some(l) = name.strip_prefix("health-") {
            return Some(HealthRequest::ReadNow { label: label(l)? });
        }
        let rest = name.strip_prefix("selftest-")?;
        let (kind, l) = if let Some(l) = rest.strip_prefix("short-") {
            (Some(TestKind::Short), l)
        } else if let Some(l) = rest.strip_prefix("long-") {
            (Some(TestKind::Long), l)
        } else {
            let l = rest.strip_prefix("abort-")?;
            (None, l)
        };
        Some(HealthRequest::SelfTest {
            label: label(l)?,
            kind,
        })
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

/// The node's data disks are a hypervisor's virtual disks (node.toml `[dev] virtual_disks`, a
/// local VM): set once at start, read by every [`HealthFiles::detect`].
static VIRTUAL_DISKS: AtomicBool = AtomicBool::new(false);

/// Says, once at start, whether the data disks are virtual ([`VIRTUAL_DISKS`]).
pub fn set_virtual_disks(on: bool) {
    VIRTUAL_DISKS.store(on, Ordering::Relaxed);
}

/// Whether the data disks are a hypervisor's virtual disks ([`VIRTUAL_DISKS`]).
pub fn virtual_disks() -> bool {
    VIRTUAL_DISKS.load(Ordering::Relaxed)
}

impl HealthFiles {
    /// The files for this node ([`HealthFiles::choose`]).
    pub fn detect() -> HealthFiles {
        HealthFiles::choose(
            super::upgrade::under_init(),
            VIRTUAL_DISKS.load(Ordering::Relaxed),
        )
    }

    /// The image's files when s3d runs under init, else process mode. Virtual disks are judged
    /// as process mode's directories even under init: no firmware answers SMART on them and no
    /// model is on the enterprise list, so admission takes them as they are, the burn-in skips
    /// the self-tests and writes a sample, and a test may leave a fake reading.
    pub fn choose(under_init: bool, virtual_disks: bool) -> HealthFiles {
        if under_init && !virtual_disks {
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
        let label = data_dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let path = if self.process_mode {
            data_dir.join(FAKE_FILE)
        } else {
            self.dir.join(format!("{label}.json"))
        };
        let Some(bytes) = read_bounded(&path)? else {
            return Ok(None);
        };
        let mut h: DiskHealth = serde_json::from_slice(&bytes)
            .map_err(|e| format!("{}: not a health reading ({e})", path.display()))?;
        if self.process_mode {
            // a fake names whatever its writer chose; the directory is the disk
            h.label = label;
        }
        Ok(Some(h))
    }

    /// Leaves `r` for init. Process mode has no init: an error says so.
    pub fn request(&self, r: &HealthRequest) -> Result<(), String> {
        let Some(dir) = &self.requests else {
            return Err(
                "no init runs here (process mode): SMART and self-tests are not available"
                    .to_string(),
            );
        };
        let path = dir.join(r.file_name());
        crate::util::durable::DurableFile::new(&path)
            .replace(b"")
            .map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// A reading as the hourly `disk_health` row's values. No reading means "healthy, no data".
pub fn to_smart(h: Option<&DiskHealth>) -> Smart {
    let Some(h) = h.filter(|h| h.smart.readable) else {
        return Smart {
            healthy: true,
            ..Smart::default()
        };
    };
    let i = |v: Option<u64>| v.map(|v| i64::try_from(v).unwrap_or(i64::MAX));
    Smart {
        healthy: h.smart.passed != Some(false) && !h.predicts_failure,
        reallocated: i(h.smart.reallocated),
        pending: i(h.smart.pending),
        temp_c: h.smart.temp_c,
        power_on_hours: i(h.smart.power_on_hours),
        io_errors: i(h.smart.crc_errors),
    }
}

/// A file's bytes, at most [`HEALTH_MAX_BYTES`] of them; None when there is no file. A link or
/// anything but a regular file is refused (`safe_fs::read_regular`).
fn read_bounded(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let cap = u64::try_from(HEALTH_MAX_BYTES).unwrap_or(u64::MAX);
    match crate::util::safe_fs::read_regular(path, cap) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

#[cfg(test)]
#[path = "health_tests.rs"]
mod tests;

//! What a data disk reports about itself, and the admission checks only its node can make.
//!
//! On the image only init may talk to a disk's firmware (SMART and SCSI pass-through need
//! `CAP_SYS_RAWIO`), so init reads every data disk and leaves one [`DiskHealth`] per disk where
//! s3d reads it. SATA disks answer ATA SMART; SAS disks answer SCSI log pages, which
//! [`super::parse::scsi_summary`] maps onto the same counters, so every rule after this point
//! reads one shape.

use serde::{Deserialize, Serialize};

use crate::inventory::{self, InvDisk, SmartSummary, Verdict};

/// A health file may be at most this long; a reader refuses longer ones unparsed.
pub const HEALTH_MAX_BYTES: crate::units::ByteSize = crate::units::ByteSize::new(32 * 1024);

/// How the node reached the disk's own reports.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Protocol {
    /// Not at all: a VM's virtio disk, a RAID controller's volume, a process-mode directory.
    #[default]
    None,
    /// ATA SMART through the SCSI-ATA translation (a SATA disk on an HBA).
    Ata,
    /// SCSI log pages (a SAS disk).
    Scsi,
}

/// What ATA IDENTIFY DEVICE (or SCSI INQUIRY and its VPD pages) says about the disk.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub model: String,
    #[serde(default)]
    pub firmware: String,
    /// The disk takes TRIM (ATA word 169) or UNMAP (SCSI LBPU): on a spinning disk, almost
    /// always drive-managed SMR.
    #[serde(default)]
    pub trim: bool,
    /// The rotation rate in rpm; 1 for a disk that does not rotate; None when not reported.
    #[serde(default)]
    pub rpm: Option<u16>,
    /// What the disk says about zones: `none`, `host-aware` or `device-managed` (a drive-managed
    /// SMR disk that admits it; the kernel's `queue/zoned` shows `none` for those).
    #[serde(default)]
    pub zoned: String,
}

/// Which self-test.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TestKind {
    /// A couple of minutes: electronics, a sample of the surface.
    Short,
    /// Every sector read (about a day on a 16 TB disk).
    Long,
}

/// How a self-test ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TestOutcome {
    Passed,
    Failed,
    /// Stopped by a command (ours, or anybody's).
    Aborted,
    /// Stopped by a reset or a power cycle.
    Interrupted,
    Running,
    Unknown,
}

/// One entry of the disk's self-test log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestEntry {
    /// None for the kinds we never start (conveyance, selective, offline collection).
    pub kind: Option<TestKind>,
    pub outcome: TestOutcome,
    /// The disk's power-on hours when the test ended: its own clock, how a run is matched to
    /// the request that started it.
    pub power_on_hours: u32,
    /// The first sector that failed, when the test failed on the media.
    #[serde(default)]
    pub failing_lba: Option<u64>,
}

/// The disk's self-tests: one running now, and its log.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelfTests {
    /// A self-test runs now.
    #[serde(default)]
    pub running: bool,
    /// Its percent left, in steps of ten on ATA disks.
    #[serde(default)]
    pub remaining_pct: Option<u8>,
    /// The log, newest first (at most 21 entries on ATA, 20 on SCSI).
    #[serde(default)]
    pub log: Vec<TestEntry>,
}

impl SelfTests {
    /// Any test in the log failed: admission refuses such a disk.
    pub fn any_failed(&self) -> bool {
        self.log.iter().any(|e| e.outcome == TestOutcome::Failed)
    }

    /// The newest finished test of `kind` that ended at or after `since_hours` of power-on
    /// time: how a burn-in finds the outcome of the test it started.
    pub fn finished_since(&self, kind: TestKind, since_hours: u32) -> Option<&TestEntry> {
        // the log is newest first, so the first match is the newest
        self.log.iter().find(|e| {
            e.kind == Some(kind)
                && e.outcome != TestOutcome::Running
                && e.power_on_hours >= since_hours
        })
    }
}

/// One reading of one data disk, as init leaves it for s3d (`/run/azlin/health/<label>.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskHealth {
    /// The data directory's label (`azlin-data3`).
    pub label: String,
    /// The kernel's name of the whole disk (`sdc`).
    pub dev: String,
    /// When it was read (unix seconds).
    pub at: i64,
    pub protocol: Protocol,
    /// The counters, SATA or SAS alike; `readable` false when the disk said nothing.
    pub smart: SmartSummary,
    #[serde(default)]
    pub identity: Option<Identity>,
    #[serde(default)]
    pub tests: SelfTests,
    /// A SAS disk's informational exceptions page reports a failure prediction.
    #[serde(default)]
    pub predicts_failure: bool,
    /// What could not be read, in a sentence.
    #[serde(default)]
    pub error: Option<String>,
}

/// Admission on the node: `inventory::admit`'s checks over the node's own SMART reading, then
/// what only the node reads: a zoned report in IDENTIFY, TRIM in IDENTIFY on a spinning disk, a
/// failed self-test in the log, a predicted failure. A local VM's virtual disks and process
/// mode's directories are admitted; a directory a test made stand in for a disk is judged as it.
pub fn admit_on_node(d: &InvDisk, h: Option<&DiskHealth>, virtual_disks: bool) -> Verdict {
    if virtual_disks || d.transport == "dir" {
        return inventory::admit(d, true);
    }
    // s3d's own SMART reading fails on the image (it has no CAP_SYS_RAWIO): init's counts
    let mut disk = d.clone();
    if let Some(h) = h.filter(|h| h.smart.readable) {
        disk.smart = Some(h.smart.clone());
    }
    let verdict = inventory::admit(&disk, false);
    if matches!(verdict, Verdict::Refuse { .. }) {
        return verdict;
    }
    let Some(h) = h else {
        return verdict;
    };
    let refuse = |why: String| Verdict::Refuse { why };
    if let Some(id) = &h.identity {
        let zoned = id.zoned.trim();
        if !zoned.is_empty() && zoned != "none" {
            return refuse(format!(
                "{} ({}) reports itself zoned ({zoned}) in IDENTIFY: an SMR disk",
                d.dev, d.model
            ));
        }
        // the identity's rotation rate, else what the kernel says
        let spins = match id.rpm {
            Some(1) => false,
            Some(_) => true,
            None => d.rotational,
        };
        if spins && id.trim {
            return refuse(format!(
                "{} ({}) spins and reports TRIM in IDENTIFY: almost always drive-managed SMR",
                d.dev, d.model
            ));
        }
    }
    if let Some(e) = h
        .tests
        .log
        .iter()
        .find(|e| e.outcome == TestOutcome::Failed)
    {
        return refuse(format!(
            "{}: a failed self-test in its log (at {} power-on hours{})",
            d.dev,
            e.power_on_hours,
            e.failing_lba
                .map(|l| format!(", first bad sector {l}"))
                .unwrap_or_default()
        ));
    }
    if h.predicts_failure {
        return refuse(format!(
            "{}: the disk predicts its own failure (informational exceptions)",
            d.dev
        ));
    }
    verdict
}

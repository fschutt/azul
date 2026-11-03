//! Talks to a data disk's firmware over `SG_IO`, because the image has no smartctl: SMART through
//! ATA PASS-THROUGH on SATA disks, log pages on SAS disks, and both kinds' self-tests. The
//! command blocks are built in `azlin_proto::disklife::cdb` and the answers parsed in
//! `azlin_proto::disklife::parse`; this file only sends them and collects what came back.
//!
//! Only a process with `CAP_SYS_RAWIO` and access to `/dev/sd*` may send these commands: init
//! does (`init::smartd`), s3d reads what init wrote (`s3d::health`). Linux only. A disk behind a
//! RAID controller's volume, a VM's virtio disk and an NVMe device have no reachable SMART here
//! and read as "nothing said" with the reason.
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

use std::fs::File;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use azlin_proto::disklife::cdb::{self, Command};
use azlin_proto::disklife::health::{DiskHealth, Protocol, SelfTests, TestKind, TestOutcome};
use azlin_proto::disklife::parse::{self, ScsiPages};
use rustix::fs::OFlags;

use crate::util::safe_fs::open_flags;
use crate::util::sys_raw::{self, SgResult};

/// How long one reading command may take; a self-test start returns at once but gets longer.
const READ_MS: u32 = 5_000;
const START_MS: u32 = 10_000;

fn sysfs(path: &str) -> Option<String> {
    let s = std::fs::read_to_string(path).ok()?;
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// How the disk `dev` (`sdc`) is reached: ATA SMART when the SCSI layer names it an ATA disk
/// (a SATA disk on an HBA), SCSI log pages for other SCSI disks, nothing for virtio, NVMe and a
/// RAID controller's volumes.
pub fn protocol_of(dev: &str) -> Protocol {
    if dev.starts_with("vd") || dev.starts_with("xvd") || dev.starts_with("nvme") {
        return Protocol::None;
    }
    let vendor = sysfs(&format!("/sys/block/{dev}/device/vendor")).unwrap_or_default();
    let model = sysfs(&format!("/sys/block/{dev}/device/model")).unwrap_or_default();
    if super::inventory::is_raid_volume(&model) || super::inventory::is_raid_volume(&vendor) {
        return Protocol::None;
    }
    match vendor.as_str() {
        "ATA" => Protocol::Ata,
        "" => Protocol::None,
        _ => Protocol::Scsi,
    }
}

/// Opens `/dev/<dev>` for commands. `dev` is a kernel name, never a path.
fn open(dev: &str) -> Result<File, String> {
    if dev.is_empty() || dev.contains('/') || dev.contains("..") {
        return Err(format!("{dev:?} is not a disk's name"));
    }
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(open_flags(OFlags::NONBLOCK))
        .open(format!("/dev/{dev}"))
        .map_err(|e| format!("/dev/{dev}: {e}"))
}

/// Sends one command. `data` receives up to 512 bytes when the command reads data.
fn send(
    f: &File,
    c: &Command,
    data: &mut [u8; 512],
    sense: &mut [u8; 32],
    timeout_ms: u32,
) -> Result<SgResult, String> {
    *sense = [0; 32];
    let buf = if c.data_in {
        *data = [0; 512];
        Some(data)
    } else {
        None
    };
    sys_raw::sg_io(f, &c.cdb, buf, sense, timeout_ms).map_err(|e| e.to_string())
}

/// The bytes a command put into `data`.
fn filled<'a>(data: &'a [u8; 512], r: &SgResult) -> &'a [u8] {
    data.get(..r.filled()).unwrap_or(&[])
}

/// A data-in command's answer when the device said GOOD, as owned bytes.
fn read_bytes(f: &File, c: &Command) -> Result<Vec<u8>, String> {
    let mut data = [0u8; 512];
    let mut sense = [0u8; 32];
    let r = send(f, c, &mut data, &mut sense, READ_MS)?;
    if !r.good() {
        return Err(failure(&r, &sense));
    }
    Ok(filled(&data, &r).to_vec())
}

/// A failed command in a sentence: the statuses and, when there is one, the sense key.
fn failure(r: &SgResult, sense: &[u8]) -> String {
    let key = parse::sense_key(sense)
        .map(|(k, asc, ascq)| format!(", sense {k:x}/{asc:02x}/{ascq:02x}"))
        .unwrap_or_default();
    format!(
        "status {:#04x}, host {:#06x}, driver {:#06x}{key}",
        r.status, r.host_status, r.driver_status
    )
}

/// Reads one data disk: its identity, its counters, its self-tests. What fails is named in
/// `error`; what was read stays.
pub fn read_health(
    label: &str,
    dev: &str,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::NodeClock>,
) -> DiskHealth {
    let mut h = DiskHealth {
        label: label.to_string(),
        dev: dev.to_string(),
        at: now.get(),
        protocol: protocol_of(dev),
        ..DiskHealth::default()
    };
    if h.protocol == Protocol::None {
        h.error = Some(format!(
            "{dev} has no SMART the node can reach (a RAID volume, virtio or NVMe); a controller must be in HBA mode"
        ));
        return h;
    }
    let f = match open(dev) {
        Ok(f) => f,
        Err(e) => {
            h.error = Some(e);
            return h;
        }
    };
    let mut errors = Vec::new();
    match h.protocol {
        Protocol::Ata => read_ata(&f, &mut h, &mut errors),
        Protocol::Scsi => read_scsi(&f, &mut h, &mut errors),
        Protocol::None => {}
    }
    if !errors.is_empty() {
        h.error = Some(errors.join("; "));
    }
    h
}

fn read_ata(f: &File, h: &mut DiskHealth, errors: &mut Vec<String>) {
    match read_bytes(f, &cdb::identify()) {
        Ok(b) => h.identity = parse::ata_identity(&b),
        Err(e) => errors.push(format!("IDENTIFY: {e}")),
    }
    // the verdict comes back in the ATA registers of the sense data
    let mut data = [0u8; 512];
    let mut sense = [0u8; 32];
    let passed = match send(
        f,
        &cdb::smart_return_status(),
        &mut data,
        &mut sense,
        READ_MS,
    ) {
        Ok(r) if r.delivered() => parse::ata_return_status(&sense),
        Ok(r) => {
            errors.push(format!("SMART RETURN STATUS: {}", failure(&r, &sense)));
            None
        }
        Err(e) => {
            errors.push(format!("SMART RETURN STATUS: {e}"));
            None
        }
    };
    match read_bytes(f, &cdb::smart_read_data()) {
        Ok(b) => {
            h.smart = parse::ata_smart_summary(&b, passed);
            let (running, remaining) = parse::ata_test_now(&b);
            h.tests.running = running;
            h.tests.remaining_pct = remaining;
        }
        Err(e) => errors.push(format!("SMART READ DATA: {e}")),
    }
    match read_bytes(f, &cdb::smart_read_log(cdb::SELFTEST_LOG)) {
        Ok(b) => h.tests.log = parse::ata_selftest_log(&b),
        Err(e) => errors.push(format!("the self-test log: {e}")),
    }
}

fn read_scsi(f: &File, h: &mut DiskHealth, errors: &mut Vec<String>) {
    let inquiry = read_bytes(f, &cdb::inquiry(None));
    let b1 = read_bytes(f, &cdb::inquiry(Some(0xB1))).ok();
    let b2 = read_bytes(f, &cdb::inquiry(Some(0xB2))).ok();
    match inquiry {
        Ok(b) => h.identity = parse::scsi_identity(&b, b1.as_deref(), b2.as_deref()),
        Err(e) => errors.push(format!("INQUIRY: {e}")),
    }
    // a page the disk does not keep is answered ILLEGAL REQUEST: left out, not an error
    let page = |code: u8, sub: u8| read_bytes(f, &cdb::log_sense(code, sub)).ok();
    let write = page(0x02, 0);
    let read = page(0x03, 0);
    let verify = page(0x05, 0);
    let non_medium = page(0x06, 0);
    let temperature = page(0x0D, 0);
    let self_tests = page(0x10, 0);
    let scan = page(0x15, 0);
    let pending = page(0x15, 0x01);
    let ie = page(0x2F, 0);
    let defects = read_defects(f);
    h.smart = parse::scsi_summary(&ScsiPages {
        write_errors: write.as_deref(),
        read_errors: read.as_deref(),
        verify_errors: verify.as_deref(),
        non_medium: non_medium.as_deref(),
        temperature: temperature.as_deref(),
        background_scan: scan.as_deref(),
        pending_defects: pending.as_deref(),
        info_exceptions: ie.as_deref(),
        grown_defects: defects.as_deref(),
    });
    if !h.smart.readable {
        errors.push("no log page answered".to_string());
    }
    let log = self_tests
        .as_deref()
        .map(parse::scsi_selftest_log)
        .unwrap_or_default();
    h.tests = SelfTests {
        running: log
            .first()
            .is_some_and(|e| e.outcome == TestOutcome::Running),
        remaining_pct: None,
        log,
    };
    h.predicts_failure = ie.as_deref().and_then(parse::scsi_predicts_failure) == Some(true);
}

/// The grown defect list's header. A disk that keeps another format answers in it with
/// RECOVERED ERROR; the header then still says how long the list is.
fn read_defects(f: &File) -> Option<Vec<u8>> {
    let mut data = [0u8; 512];
    let mut sense = [0u8; 32];
    let r = send(
        f,
        &cdb::read_grown_defects(),
        &mut data,
        &mut sense,
        READ_MS,
    )
    .ok()?;
    let recovered = parse::sense_key(&sense).is_some_and(|(k, _, _)| k == 1);
    (r.good() || (r.delivered() && recovered)).then(|| filled(&data, &r).to_vec())
}

/// Starts a background self-test of `kind` on `dev`, or aborts the running one (`None`).
pub fn self_test(dev: &str, kind: Option<TestKind>) -> Result<(), String> {
    let protocol = protocol_of(dev);
    let f = open(dev)?;
    let mut data = [0u8; 512];
    let mut sense = [0u8; 32];
    match protocol {
        Protocol::Ata => {
            let r = send(
                &f,
                &cdb::ata_self_test(kind),
                &mut data,
                &mut sense,
                START_MS,
            )?;
            if !r.delivered() || parse::ata_status_error(&sense) == Some(true) {
                return Err(format!(
                    "the disk refused the self-test command ({})",
                    failure(&r, &sense)
                ));
            }
            Ok(())
        }
        Protocol::Scsi => {
            let r = send(
                &f,
                &cdb::scsi_self_test(kind),
                &mut data,
                &mut sense,
                START_MS,
            )?;
            if !r.good() {
                return Err(format!(
                    "the disk refused SEND DIAGNOSTIC ({})",
                    failure(&r, &sense)
                ));
            }
            Ok(())
        }
        Protocol::None => Err(format!("{dev} has no self-tests the node can reach")),
    }
}

/// The disk behind a mounted data directory, from `/proc/self/mountinfo` (partition -> whole disk).
pub fn device_for_mount(dir: &Path) -> Option<PathBuf> {
    let info = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
    let want = dir.canonicalize().ok()?;
    let mut best: Option<(usize, String)> = None;
    for line in info.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let Some(mount_point) = f.get(4).copied() else {
            continue;
        };
        let Some(sep) = f.iter().position(|x| *x == "-") else {
            continue;
        };
        let source = f.get(sep + 2).copied().unwrap_or("");
        if want.starts_with(mount_point) && source.starts_with("/dev/") {
            let len = mount_point.len();
            if best.as_ref().map(|b| len > b.0).unwrap_or(true) {
                best = Some((len, source.to_string()));
            }
        }
    }
    let src = best?.1;
    let name = src.trim_start_matches("/dev/");
    let whole = if name.starts_with("nvme") {
        name.split('p').next().unwrap_or(name).to_string()
    } else {
        name.trim_end_matches(|c: char| c.is_ascii_digit())
            .to_string()
    };
    Some(PathBuf::from(format!("/dev/{whole}")))
}

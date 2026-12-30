//! The node's hardware report: its disks (by tag, with model, size, rotation, zoning, SMART),
//! NICs and link speed, RAM, ECC, clock, firewall, release and boot slot, written to Turso's
//! `node_inventory` row and signed with the node key. A freshly booted server reports itself
//! this way, and `azctl server confirm` checks it (`azlin_proto::hwcheck`) before its disks go
//! into the map. Serials never travel in the clear: the report names disks by
//! `azlin_proto::inventory::disk_tag`, and the serials go sealed to the operator's inventory key
//! (`node_config` key `inventory_pubkey`); without that key the node sends none.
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

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::args;
use azlin_proto::inventory::{
    DiskRole, InvDisk, Inventory, InventoryRow, Nic, SmartSummary, MAX_INV_DISKS, MAX_INV_NICS,
};

use azlin_proto::outcome::Read;

use super::Node;
use crate::util::now;

mod told_by;
pub(crate) use told_by::whole_disk;
pub use told_by::{FsId, ToldBy};

/// How often the node looks at its hardware; it writes the row when something changed or the
/// last write is older than [`REWRITE_SECS`].
const LOOK_SECS: u64 = 600;
const REWRITE_SECS: i64 = 6 * 3600;
/// Block devices smaller than this are not SSD candidates (boot sticks, card readers).
const MIN_SSD_BYTES: u64 = 64_000_000_000;

fn sysfs(path: &str) -> Option<String> {
    let s = std::fs::read_to_string(path).ok()?;
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// The unit serial number of a block device: the driver's `serial`, else the SCSI VPD page 0x80
/// (a 4-byte header, then the serial), else the WWID.
fn serial_of(name: &str) -> Option<String> {
    if let Some(s) = sysfs(&format!("/sys/block/{name}/device/serial")) {
        return Some(s);
    }
    if let Ok(b) = std::fs::read(format!("/sys/block/{name}/device/vpd_pg80")) {
        let s: String = b
            .get(4..)
            .unwrap_or_default()
            .iter()
            .filter(|c| c.is_ascii_graphic())
            .map(|c| *c as char)
            .collect();
        if !s.is_empty() {
            return Some(s);
        }
    }
    sysfs(&format!("/sys/block/{name}/device/wwid"))
}

/// The tag the cluster map knows the data disk mounted at `dir` by, as the hardware report tags
/// it ([`data_disk`]). None when the disk cannot be told from others now.
pub fn data_disk_tag(
    seed: &azlin_proto::keys::Seed,
    dir: &Path,
    process_mode: bool,
) -> Option<String> {
    data_disk(seed, dir, "", process_mode).map(|(d, _)| d.tag)
}

/// Model strings of RAID controllers' virtual disks.
pub(crate) fn is_raid_volume(model: &str) -> bool {
    let m = model.to_ascii_uppercase();
    ["PERC", "VIRTUAL DISK", "MEGARAID", "LOGICAL VOLUME", "RAID"]
        .iter()
        .any(|p| m.contains(p))
}

/// The SMART counters of a data disk, from init's reading (`s3d::health`): s3d itself may not
/// talk to the disk's firmware. Other disks (the SSD, the boot device) have none.
fn smart_of(data_dir: Option<&Path>) -> Option<SmartSummary> {
    let dir = data_dir?;
    match super::health::HealthFiles::detect().read(dir) {
        Read::Found(h) => Some(h.smart).filter(|s| s.readable),
        Read::Absent => None,
        // the inventory's SMART summary: shown as unreadable, the reason in the log
        Read::Failed(e) => {
            log::warn!(target: "azlin::inventory", "{e}");
            None
        }
    }
}

/// The whole block device `name` (`sda`, `nvme0n1`), which holds no data of the cluster, as an
/// inventory disk.
pub(crate) fn empty_disk(
    seed: &azlin_proto::keys::Seed,
    name: &str,
    role: DiskRole,
) -> (InvDisk, ToldBy) {
    let told_by = ToldBy::of_empty(serial_of(name), name);
    (block_disk(name, told_by.tag(seed), role, None), told_by)
}

/// The whole block device `name` as an inventory disk. `data_dir` is the data directory mounted
/// from it, when it is a data disk.
fn block_disk(name: &str, tag: String, role: DiskRole, data_dir: Option<&Path>) -> InvDisk {
    let base = format!("/sys/block/{name}");
    let model = sysfs(&format!("{base}/device/model")).unwrap_or_default();
    let vendor = sysfs(&format!("{base}/device/vendor")).unwrap_or_default();
    let model = if vendor.is_empty() || model.starts_with(&vendor) || vendor == "ATA" {
        model
    } else {
        format!("{vendor} {model}")
    };
    let sectors: u64 = sysfs(&format!("{base}/size"))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let rotational = sysfs(&format!("{base}/queue/rotational")).as_deref() == Some("1");
    let discard: u64 = sysfs(&format!("{base}/queue/discard_max_bytes"))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    #[expect(
        clippy::disallowed_methods,
        reason = "X-DELTA-INTEGRITY3-12 C a hardware report line: a stat that fails reads as sata; nothing decides on it"
    )]
    let transport = if name.starts_with("nvme") {
        "nvme"
    } else if name.starts_with("vd") {
        "virtio"
    } else if Path::new(&format!("{base}/device/sas_address")).exists() {
        "sas"
    } else {
        "sata"
    };
    InvDisk {
        tag,
        dev: name.to_string(),
        raid_virtual: is_raid_volume(&model),
        model,
        firmware: sysfs(&format!("{base}/device/rev")).unwrap_or_default(),
        size_bytes: sectors.saturating_mul(512),
        rotational,
        zoned: sysfs(&format!("{base}/queue/zoned")).unwrap_or_else(|| "none".into()),
        transport: transport.to_string(),
        trim: Some(discard > 0),
        smart: smart_of(data_dir),
        role,
    }
}

fn nics() -> Vec<Nic> {
    let Ok(rd) = std::fs::read_dir("/sys/class/net") else {
        return Vec::new();
    };
    let mut out: Vec<Nic> = rd
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n != "lo" && !n.starts_with("veth") && !n.starts_with("docker"))
        .map(|n| {
            let base = format!("/sys/class/net/{n}");
            Nic {
                // `speed` is -1 (an error to read) while the link is down
                speed_mbps: sysfs(&format!("{base}/speed")).and_then(|s| s.parse::<u32>().ok()),
                up: sysfs(&format!("{base}/operstate")).as_deref() == Some("up"),
                name: n,
            }
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.truncate(MAX_INV_NICS);
    out
}

fn ram_bytes() -> u64 {
    let Ok(s) = std::fs::read_to_string("/proc/meminfo") else {
        return 0;
    };
    s.lines()
        .find_map(|l| l.strip_prefix("MemTotal:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
        .map(|kb| kb.saturating_mul(1024))
        .unwrap_or(0)
}

/// The data disk mounted at `dir` (labelled `label`) as an inventory disk, and what it is told by. A
/// process-mode directory stands in for a disk: its path is its serial. None when no block
/// device is found behind the directory, or when nothing tells it from the others now (logged).
pub(crate) fn data_disk(
    seed: &azlin_proto::keys::Seed,
    dir: &Path,
    label: &str,
    process_mode: bool,
) -> Option<(InvDisk, ToldBy)> {
    if process_mode {
        // a directory stands in for a disk: its path is its serial; a test that wants it to
        // look like a real disk (an SMR model, climbing counters) leaves a fake health file in
        // it, which `s3d::health` reads in process mode
        // process mode only: a fake that does not read is said, and the directory is a plain disk
        let fake = match super::health::HealthFiles::process().read(dir) {
            azlin_proto::outcome::Read::Found(h) => Some(h),
            azlin_proto::outcome::Read::Absent => None,
            azlin_proto::outcome::Read::Failed(e) => {
                log::warn!(target: "azlin::inventory", "{e}");
                None
            }
        };
        let identity = fake.as_ref().and_then(|h| h.identity.clone());
        let told_by = ToldBy::Serial(dir.display().to_string());
        let tag = told_by.tag(seed);
        let (_, total) = super::store::fs_usage(dir);
        let disk = InvDisk {
            tag,
            dev: label.to_string(),
            model: identity
                .as_ref()
                .map(|i| i.model.clone())
                .unwrap_or_else(|| "process-mode directory".into()),
            firmware: identity
                .as_ref()
                .map(|i| i.firmware.clone())
                .unwrap_or_default(),
            size_bytes: total,
            // an rpm of 1 is how a disk says it does not rotate
            rotational: identity
                .as_ref()
                .and_then(|i| i.rpm)
                .is_some_and(|r| r != 1),
            zoned: identity
                .as_ref()
                .map(|i| i.zoned.clone())
                .filter(|z| !z.is_empty())
                .unwrap_or_else(|| "none".into()),
            // with a test's identity the directory stands in for a SATA disk of that model, and
            // admission judges it so; without one it is a directory
            transport: if identity.is_some() { "sata" } else { "dir" }.into(),
            raid_virtual: false,
            trim: identity.as_ref().map(|i| i.trim),
            smart: fake.map(|h| h.smart).filter(|s| s.readable),
            role: DiskRole::Data,
        };
        return Some((disk, told_by));
    }
    #[cfg(target_os = "linux")]
    let dev = super::smart::device_for_mount(dir);
    #[cfg(not(target_os = "linux"))]
    let dev: Option<std::path::PathBuf> = None;
    let Some(name) = dev.and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
    else {
        log::warn!(target: "azlin::inventory", "{}: no block device found behind it", dir.display());
        return None;
    };
    let Some(told_by) = ToldBy::of_data(serial_of(&name), &name, dir, labels_answer) else {
        log::warn!(target: "azlin::inventory", "{}: {name} reports no serial number, and init did not say yet which file system it holds; the disk is not used until then", dir.display());
        return None;
    };
    let disk = block_disk(&name, told_by.tag(seed), DiskRole::Data, Some(dir));
    Some((disk, told_by))
}

/// init's newest list of blank disks ([`super::health::BLANK_FILE`]); none in process mode or
/// before init looked.
pub fn blank_list() -> Option<super::health::BlankList> {
    blank_list_in(Path::new(super::health::HEALTH_DIR))
}

/// [`blank_list`] in the readings directory `dir`.
pub fn blank_list_in(dir: &Path) -> Option<super::health::BlankList> {
    let path = dir.join(super::health::BLANK_FILE);
    let raw = match crate::util::safe_fs::read_regular(&path, 64 * 1024) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            log::warn!(target: "azlin::inventory", "{}: {e}", path.display());
            return None;
        }
    };
    serde_json::from_slice(&raw)
        .map_err(|e| log::warn!(target: "azlin::inventory", "{}: {e}", path.display()))
        .ok()
}

/// init's newest list of the data labels on the node's disks ([`super::health::LABELS_FILE`]);
/// none in process mode, before init looked and under an init that does not make one.
pub fn labels_answer() -> Option<super::health::LabelsAnswer> {
    labels_answer_in(Path::new(super::health::HEALTH_DIR))
}

/// [`labels_answer`] in the readings directory `dir`.
pub fn labels_answer_in(dir: &Path) -> Option<super::health::LabelsAnswer> {
    let path = dir.join(super::health::LABELS_FILE);
    let raw = match crate::util::safe_fs::read_regular(&path, 64 * 1024) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            log::warn!(target: "azlin::inventory", "{}: {e}", path.display());
            return None;
        }
    };
    serde_json::from_slice(&raw)
        .map_err(|e| log::warn!(target: "azlin::inventory", "{}: {e}", path.display()))
        .ok()
}

/// The whole disks init found blank, as [`blank_list`] has them.
pub fn blank_disks() -> Vec<String> {
    blank_list().map(|l| l.disks).unwrap_or_default()
}

/// What the node finds now, and the serials by tag. A disk that reports none has no line there.
pub fn collect(node: &Node) -> (Inventory, BTreeMap<String, String>) {
    let seed = &node.cfg.seed;
    let platform = super::platform::Platform::current();
    let process_mode = platform.is_process();
    let mut disks = Vec::new();
    let mut serials = BTreeMap::new();
    let mut data_devs: Vec<String> = Vec::new();
    for d in node.store.disks() {
        let Some((disk, told_by)) = data_disk(seed, &d.dir, &d.label, process_mode) else {
            continue;
        };
        if let Some(s) = told_by.serial() {
            serials.insert(disk.tag.clone(), s.to_string());
        }
        if !process_mode {
            data_devs.push(disk.dev.clone());
        }
        disks.push(disk);
    }
    if !process_mode {
        // the disks init found blank (no file system, no partition table): new disks to format
        let blank = blank_disks();
        for name in &blank {
            let (disk, told_by) = empty_disk(seed, name, DiskRole::Blank);
            if let Some(s) = told_by.serial() {
                serials.insert(disk.tag.clone(), s.to_string());
            }
            data_devs.push(name.clone());
            disks.push(disk);
        }
        // the other whole disks: an SSD for the indexes and the log, or the boot device
        if let Ok(rd) = std::fs::read_dir("/sys/block") {
            let mut names: Vec<String> = rd
                .flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| n.starts_with("sd") || n.starts_with("nvme") || n.starts_with("vd"))
                .filter(|n| !data_devs.contains(n))
                .collect();
            names.sort();
            for name in names {
                let size: u64 = sysfs(&format!("/sys/block/{name}/size"))
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0)
                    .saturating_mul(512);
                let rotational =
                    sysfs(&format!("/sys/block/{name}/queue/rotational")).as_deref() == Some("1");
                let role = if !rotational && size >= MIN_SSD_BYTES {
                    DiskRole::Ssd
                } else {
                    DiskRole::Boot
                };
                let (disk, told_by) = empty_disk(seed, &name, role);
                if let Some(s) = told_by.serial() {
                    serials.insert(disk.tag.clone(), s.to_string());
                }
                disks.push(disk);
            }
        }
    }
    disks.truncate(MAX_INV_DISKS);
    let (firewall_failed, time_failed) = super::netops::init_conditions();
    #[expect(
        clippy::disallowed_methods,
        reason = "X-DELTA-INTEGRITY3-12 C the report's ECC line: a stat that fails leaves it unknown (None), which the hardware check reads as 'not confirmed' (a warning)"
    )]
    let inv = Inventory {
        node_id: node.node_id,
        reported_at: now(),
        release: node.release.clone(),
        boot_slot: super::upgrade::cmdline_value("azlin.slot"),
        process_mode,
        virtual_disks: platform.is_vm(),
        disks,
        nics: nics(),
        ram_bytes: ram_bytes(),
        ecc: Path::new("/sys/devices/system/edac/mc/mc0")
            .exists()
            .then_some(true),
        cpus: std::thread::available_parallelism()
            .map(|n| u32::try_from(n.get()).unwrap_or(u32::MAX))
            .unwrap_or(0),
        // a process-mode node keeps the host's clock and has no firewall of its own
        clock_synced: if process_mode {
            Some(true)
        } else {
            Some(time_failed.is_none())
        },
        firewall: Some(node.cfg.firewall.enabled && firewall_failed.is_none()),
        arch: azlin_proto::profile::Arch::of_this_build().map(|a| a.as_str().to_string()),
        cpu_level: azlin_proto::profile::Arch::of_this_build()
            .and_then(super::upgrade::cpu_level)
            .map(|l| l.as_str().to_string()),
        // the machine's own controllers: a process-mode node's host is none of the fleet's
        devices: if process_mode {
            Vec::new()
        } else {
            device_lines(Path::new("/sys"))
        },
    };
    (inv, serials)
}

/// This machine's storage, network and IPMI functions as profile device lines (sysfs), sorted;
/// one without a driver is an error event, since the node cannot use what it does not drive.
fn device_lines(sys: &Path) -> Vec<String> {
    let Ok(dir) = std::fs::read_dir(sys.join("bus/pci/devices")) else {
        return Vec::new();
    };
    let read = |p: &Path, f: &str| std::fs::read_to_string(p.join(f)).unwrap_or_default();
    let mut out: Vec<String> = dir
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let driver = std::fs::read_link(p.join("driver"))
                .ok()
                .and_then(|l| l.file_name().map(|n| n.to_string_lossy().to_string()));
            azlin_proto::profile::sysfs_device_line(
                &read(&p, "vendor"),
                &read(&p, "device"),
                &read(&p, "subsystem_vendor"),
                &read(&p, "subsystem_device"),
                &read(&p, "class"),
                driver.as_deref(),
            )
        })
        .collect();
    out.sort();
    for l in out
        .iter()
        .filter(|l| l.ends_with(" -") && !l.contains(" 0c07 "))
    {
        crate::event!(
            log::Level::Error,
            "hardware",
            "no driver bound to {l}: the image cannot use it"
        );
    }
    out
}

/// The signed row of what the node finds now.
fn row(node: &Node) -> Result<(InventoryRow, String), String> {
    let (inv, serials) = collect(node);
    let snap = node.control.get();
    let sealed = match snap.config("inventory_pubkey") {
        Some(pk) => {
            let json = serde_json::to_vec(&serials).map_err(|e| e.to_string())?;
            Some(
                azlin_proto::keys::seal_to_b64(pk, &json)
                    .map_err(|e| format!("inventory_pubkey: {e}"))?,
            )
        }
        None => None,
    };
    // what changed is judged without the time and the sealed blob (fresh randomness each time)
    let mut same = inv.clone();
    same.reported_at = 0;
    let fingerprint = serde_json::to_string(&same).map_err(|e| e.to_string())?;
    Ok((
        InventoryRow::sign(seed_of(node), &inv, sealed)?,
        fingerprint,
    ))
}

fn seed_of(node: &Node) -> &azlin_proto::keys::Seed {
    &node.cfg.seed
}

/// Writes the row; returns whether it went through.
async fn write(node: &Node, r: &InventoryRow) -> bool {
    let Some(c) = node.control.client() else {
        return false;
    };
    let res = c
        .execute(
            "insert into node_inventory (node_id, reported_at, body, serials_sealed, sig) values (?, ?, ?, ?, ?) on conflict(node_id) do update set reported_at = excluded.reported_at, body = excluded.body, serials_sealed = excluded.serials_sealed, sig = excluded.sig",
            args![r.node_id, r.reported_at, r.body.as_str(), r.serials_sealed.clone(), r.sig.as_str()],
        )
        .await;
    match res {
        Ok(_) => true,
        Err(e) => {
            log::warn!(target: "azlin::inventory", "node_inventory: {e}; tried again in {LOOK_SECS} s");
            false
        }
    }
}

/// Reports the hardware soon after start, then whenever it changes, at least every 6 hours.
pub async fn report_loop(node: Arc<Node>) {
    tokio::time::sleep(Duration::from_secs(10)).await;
    let mut last: Option<(String, i64)> = None;
    loop {
        // sysfs reads and SMART ioctls block: off the async threads
        let n = node.clone();
        let made = tokio::task::spawn_blocking(move || row(&n)).await;
        match made {
            Ok(Ok((r, fingerprint))) => {
                let due = match &last {
                    Some((f, at)) => *f != fingerprint || now().saturating_sub(*at) >= REWRITE_SECS,
                    None => true,
                };
                if due && write(&node, &r).await {
                    last = Some((fingerprint, now()));
                }
            }
            Ok(Err(e)) => log::warn!(target: "azlin::inventory", "the hardware report: {e}"),
            Err(e) => log::error!(target: "azlin::inventory", "the hardware report panicked: {e}"),
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(LOOK_SECS)) => {}
            _ = node.inventory_due.notified() => {}
        }
    }
}

#[cfg(test)]
#[path = "inventory_tests.rs"]
mod tests;

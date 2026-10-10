//! Data disks (§4.8, §9): scan `/sys/class/block`, read the superblocks, mount XFS filesystems labelled
//! `azlin-data*` at `/data/<label>` with `noatime,logbsize=256k`, set `mq-deadline` and a 4 MiB
//! read-ahead on their disks. The FAT volume label is read the same way for the ESP.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::{parse, sys};
use crate::{initlog, initwarn};

pub const DATA_ROOT: &str = "/data";

pub fn block_devices() -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir("/sys/class/block")
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| {
                    !n.starts_with("loop")
                        && !n.starts_with("ram")
                        && !n.starts_with("zram")
                        && !n.starts_with("sr")
                        && !n.starts_with("dm-")
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

fn read_at(dev: &str, offset: u64, len: usize) -> Option<Vec<u8>> {
    let mut f = std::fs::File::open(format!("/dev/{dev}")).ok()?;
    f.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = vec![0u8; len];
    f.read_exact(&mut buf).ok()?;
    Some(buf)
}

/// The XFS label (`sb_fname`, 12 bytes at offset 108 of the superblock) of a device, if it holds XFS.
pub fn xfs_label(dev: &str) -> Option<String> {
    parse::xfs_label(&read_at(dev, 0, 512)?)
}

/// The FAT volume label from the boot sector (FAT12/16 at 43, FAT32 at 71), trimmed.
pub fn fat_label(dev: &str) -> Option<String> {
    parse::fat_label(&read_at(dev, 0, 512)?)
}

/// The labels `probe` reads from `devs`, in order: (device, label).
/// Each read is bounded by `limit` (REVIEW-INIT I11): a device that does not answer in time (a
/// dying disk whose read sleeps in the kernel) is skipped with a warning.
pub fn probe_labels(
    devs: &[String],
    probe: fn(&str) -> Option<String>,
    limit: std::time::Duration,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for d in devs {
        super::watchdog::alive();
        let dev = d.clone();
        match sys::run_bounded("probe", limit, move || probe(&dev)) {
            Some(Some(label)) => out.push((d.clone(), label)),
            Some(None) => {}
            None => initwarn!(
                "/dev/{d} did not answer within {} s (a dying disk?); skipped",
                limit.as_secs()
            ),
        }
    }
    out
}

/// How long one superblock read may take.
const PROBE_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);
/// How long one XFS mount (log recovery included) may take.
const MOUNT_LIMIT: std::time::Duration = std::time::Duration::from_secs(120);

pub fn find_fat_label(label: &str) -> Option<String> {
    find_fat_labels(label).into_iter().next()
}

/// Every FAT volume labelled `label` (the ESP is copied to every disk, §4.5).
pub fn find_fat_labels(label: &str) -> Vec<String> {
    probe_labels(&block_devices(), fat_label, PROBE_LIMIT)
        .into_iter()
        .filter(|(_, l)| l == label)
        .map(|(d, _)| format!("/dev/{d}"))
        .collect()
}

/// The device mounted at `target`, from `/proc/self/mounts`.
pub fn mounted_source(target: &str) -> Option<String> {
    let mounts = std::fs::read_to_string("/proc/self/mounts").ok()?;
    parse::mount_source(&mounts, target).map(String::from)
}

/// The whole disk of a partition (`sda1` -> `sda`, `vda` -> `vda`, `nvme0n1p1` -> `nvme0n1`).
fn parent_disk(dev: &str) -> String {
    let p = Path::new("/sys/class/block").join(dev);
    if let Ok(real) = std::fs::read_link(&p) {
        if let Some(parent) = real.parent().and_then(|p| p.file_name()) {
            let parent = parent.to_string_lossy().to_string();
            if parent != "block" {
                return parent;
            }
        }
    }
    dev.to_string()
}

fn tune(disk: &str) {
    for (knob, value) in [("scheduler", "mq-deadline"), ("read_ahead_kb", "4096")] {
        if let Err(e) = sys::write_file(&format!("/sys/block/{disk}/queue/{knob}"), value) {
            initwarn!("{disk}: {knob} {value}: {e}");
        }
    }
}

/// Whether `target` is a mount point (of type `fstype`, if given) according to `/proc/self/mounts`.
pub fn is_mounted(target: &str) -> bool {
    mounted_as(target, None)
}

pub fn mounted_as(target: &str, fstype: Option<&str>) -> bool {
    std::fs::read_to_string("/proc/self/mounts")
        .map(|m| parse::mounts_lists(&m, target, fstype))
        .unwrap_or(false)
}

/// Mounts every `azlin-data*` filesystem that is not mounted yet; returns the new mount points in
/// label order (all of them at boot; the hot-added ones on a rescan request, §7.14).
pub fn mount_data(uid: u32) -> Vec<String> {
    let mut mounts = Vec::new();
    if let Err(e) = std::fs::create_dir_all(DATA_ROOT) {
        initwarn!("{DATA_ROOT}: {e}");
    }
    let mut found: Vec<(String, String)> = probe_labels(&block_devices(), xfs_label, PROBE_LIMIT)
        .into_iter()
        .filter_map(|(d, label)| {
            if !label.starts_with("azlin-data") {
                return None;
            }
            if !parse::valid_data_label(&label) {
                initwarn!("/dev/{d}: XFS label {label:?} is not a data disk's (azlin-data and up to 2 of A-Z a-z 0-9 _ -); not mounted");
                return None;
            }
            Some((label, d))
        })
        .collect();
    found.sort();
    for (label, dev) in found {
        let target = format!("{DATA_ROOT}/{label}");
        if is_mounted(&target) {
            continue;
        }
        if let Err(e) = std::fs::create_dir_all(&target) {
            initwarn!("{target}: {e}");
            continue;
        }
        super::watchdog::alive();
        let (src, at) = (format!("/dev/{dev}"), target.clone());
        let mounted = sys::run_bounded("mount", MOUNT_LIMIT, move || {
            sys::mount(&src, &at, "xfs", libc::MS_NOATIME, "logbsize=256k")
        });
        match mounted {
            Some(Ok(())) => {
                if let Err(e) = sys::chown(&target, uid, uid) {
                    initwarn!("{target}: chown to s3d: {e}");
                }
                tune(&parent_disk(&dev));
                initlog!("mounted /dev/{dev} ({label}) at {target}");
                mounts.push(target);
            }
            Some(Err(e)) => initwarn!("mount /dev/{dev} ({label}): {e}"),
            None => initwarn!(
                "mount /dev/{dev} ({label}) did not finish within {} s; going on without it (it may still finish)",
                MOUNT_LIMIT.as_secs()
            ),
        }
    }
    mounts
}

/// s3d's requests under `/run/azlin/disks` (§7.14): `rescan` mounts disks that appeared since boot,
/// `umount-<label>` releases an evacuated disk so it can be pulled. Returns the new mount points.
pub fn handle_requests(uid: u32, mounts: &mut Vec<String>) -> Vec<String> {
    let dir = std::path::Path::new(crate::s3d::disks::REQUEST_DIR);
    let Ok(rd) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut added = Vec::new();
    // s3d makes these files: a few a tick at most
    for e in rd.flatten().take(64) {
        let name = e.file_name().to_string_lossy().to_string();
        if let Err(err) = std::fs::remove_file(e.path()) {
            initwarn!("{}: {err}; not acted on", e.path().display());
            continue;
        }
        if name == "rescan" {
            let new = mount_data(uid);
            initlog!("rescan: {} new disk(s)", new.len());
            mounts.extend(new.iter().cloned());
            added.extend(new);
            continue;
        }
        if let Some(label) = name.strip_prefix("umount-") {
            let target = format!("{DATA_ROOT}/{label}");
            if !parse::valid_data_label(label) || !mounts.contains(&target) {
                initwarn!("refused s3d's request {name:?}: not a data disk init mounted");
                continue;
            }
            // the log ring leaves the disk first (an open segment would keep it busy)
            super::ring::detach(&target);
            match sys::umount(&target) {
                Ok(()) => {
                    initlog!("unmounted {target} (evacuated; the disk can be pulled)");
                    mounts.retain(|m| m != &target);
                    // an empty mount point left behind is harmless (the next rescan reuses it)
                    let _ = std::fs::remove_dir(&target);
                }
                Err(e) => initwarn!("umount {target}: {e}"),
            }
        }
    }
    added
}

pub fn unmount_all(mounts: &[String]) {
    for m in mounts.iter().rev() {
        match sys::umount(m) {
            Ok(()) => initlog!("unmounted {m}"),
            Err(e) => initwarn!("umount {m}: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn slow(dev: &str) -> Option<String> {
        if dev == "sdb" {
            // a dying disk: the read sleeps in the kernel
            std::thread::sleep(Duration::from_secs(30));
        }
        (dev != "sdd").then(|| format!("label-{dev}"))
    }

    #[test]
    fn a_device_that_never_answers_is_skipped_and_the_others_are_read() {
        let devs: Vec<String> = ["sda", "sdb", "sdc", "sdd"]
            .iter()
            .map(|d| d.to_string())
            .collect();
        let start = Instant::now();
        let got = probe_labels(&devs, slow, Duration::from_millis(300));
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "waited {:?} for a disk that never answers",
            start.elapsed()
        );
        assert_eq!(
            got,
            vec![
                ("sda".to_string(), "label-sda".to_string()),
                ("sdc".to_string(), "label-sdc".to_string())
            ]
        );
    }
}

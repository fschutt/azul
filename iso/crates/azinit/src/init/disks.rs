//! Data disks (§4.8, §9): scan `/sys/class/block`, read the superblocks, mount XFS filesystems labelled
//! `azlin-data*` at `/data/<label>` with `noatime,logbsize=256k`, set `mq-deadline` and a 4 MiB
//! read-ahead on their disks. The FAT volume label is read the same way for the ESP.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::sys;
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
    let sb = read_at(dev, 0, 512)?;
    if &sb[0..4] != b"XFSB" {
        return None;
    }
    let name: Vec<u8> = sb[108..120]
        .iter()
        .copied()
        .take_while(|b| *b != 0)
        .collect();
    Some(String::from_utf8_lossy(&name).to_string())
}

/// The FAT volume label from the boot sector (FAT12/16 at 43, FAT32 at 71), trimmed.
pub fn fat_label(dev: &str) -> Option<String> {
    let bs = read_at(dev, 0, 512)?;
    if bs[510] != 0x55 || bs[511] != 0xAA {
        return None;
    }
    let fat32 = bs[0x0e..0x10] != [0, 0] && u16::from_le_bytes([bs[0x16], bs[0x17]]) == 0;
    let off = if fat32 { 71 } else { 43 };
    let label = String::from_utf8_lossy(&bs[off..off + 11])
        .trim()
        .to_string();
    (!label.is_empty() && bs[off - 5] == 0x29).then_some(label)
}

pub fn find_fat_label(label: &str) -> Option<String> {
    find_fat_labels(label).into_iter().next()
}

/// Every FAT volume labelled `label` (the ESP is copied to every disk, §4.5).
pub fn find_fat_labels(label: &str) -> Vec<String> {
    block_devices()
        .into_iter()
        .filter(|d| fat_label(d).as_deref() == Some(label))
        .map(|d| format!("/dev/{d}"))
        .collect()
}

/// The device mounted at `target`, from `/proc/mounts`.
pub fn mounted_source(target: &str) -> Option<String> {
    let mounts = std::fs::read_to_string("/proc/mounts").ok()?;
    mounts.lines().find_map(|l| {
        let mut parts = l.split_whitespace();
        let (src, at) = (parts.next()?, parts.next()?);
        (at == target).then(|| src.to_string())
    })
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
    let _ = sys::write_file(&format!("/sys/block/{disk}/queue/scheduler"), "mq-deadline");
    let _ = sys::write_file(&format!("/sys/block/{disk}/queue/read_ahead_kb"), "4096");
}

/// Whether `target` is a mount point according to `/proc/mounts`.
pub fn is_mounted(target: &str) -> bool {
    std::fs::read_to_string("/proc/mounts")
        .map(|m| {
            m.lines()
                .any(|l| l.split_whitespace().nth(1) == Some(target))
        })
        .unwrap_or(false)
}

/// Mounts every `azlin-data*` filesystem that is not mounted yet; returns the new mount points in
/// label order (all of them at boot; the hot-added ones on a rescan request, §7.14).
pub fn mount_data(uid: u32) -> Vec<String> {
    let mut mounts = Vec::new();
    let _ = std::fs::create_dir_all(DATA_ROOT);
    let mut found: Vec<(String, String)> = block_devices()
        .into_iter()
        .filter_map(|d| {
            xfs_label(&d)
                .filter(|l| l.starts_with("azlin-data"))
                .map(|l| (l, d))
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
        match sys::mount(
            &format!("/dev/{dev}"),
            &target,
            "xfs",
            libc::MS_NOATIME,
            "logbsize=256k",
        ) {
            Ok(()) => {
                let _ = sys::chown(&target, uid, uid);
                tune(&parent_disk(&dev));
                initlog!("mounted /dev/{dev} ({label}) at {target}");
                mounts.push(target);
            }
            Err(e) => initwarn!("mount /dev/{dev} ({label}): {e}"),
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
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let _ = std::fs::remove_file(e.path());
        if name == "rescan" {
            let new = mount_data(uid);
            initlog!("rescan: {} new disk(s)", new.len());
            mounts.extend(new.iter().cloned());
            added.extend(new);
            continue;
        }
        if let Some(label) = name.strip_prefix("umount-") {
            let target = format!("{DATA_ROOT}/{label}");
            match sys::umount(&target) {
                Ok(()) => {
                    initlog!("unmounted {target} (evacuated; the disk can be pulled)");
                    mounts.retain(|m| m != &target);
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

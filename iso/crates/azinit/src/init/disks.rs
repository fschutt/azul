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
    block_devices()
        .into_iter()
        .find(|d| fat_label(d).as_deref() == Some(label))
        .map(|d| format!("/dev/{d}"))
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

/// Mounts every `azlin-data*` filesystem; returns the mount points in label order.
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
    if mounts.is_empty() {
        initwarn!("no azlin-data* filesystem found; s3d will run without disks");
    }
    mounts
}

pub fn unmount_all(mounts: &[String]) {
    for m in mounts.iter().rev() {
        match sys::umount(m) {
            Ok(()) => initlog!("unmounted {m}"),
            Err(e) => initwarn!("umount {m}: {e}"),
        }
    }
}

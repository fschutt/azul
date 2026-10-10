//! Reads a disk's SMART data with an ATA PASS-THROUGH (16) command over `SG_IO`, because the image
//! has no smartctl. Linux only. The ioctl itself is in `util::sys_raw`. On anything that is not a
//! SATA disk (virtio in VMs) it returns None, which the caller treats as "no data".

use std::fs::File;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use rustix::fs::OFlags;

use super::repair::Smart;
use crate::util::safe_fs::open_flags;
use crate::util::sys_raw;

const ATA_PASS_THROUGH_16: u8 = 0x85;
const ATA_SMART: u8 = 0xB0;
const SMART_READ_DATA: u8 = 0xD0;
const SMART_RETURN_STATUS: u8 = 0xDA;

/// Issues one SMART command; `data` receives 512 bytes for READ DATA. Returns the sense buffer.
fn ata_smart(dev: &File, feature: u8, data: Option<&mut [u8; 512]>) -> Option<[u8; 32]> {
    let mut cdb = [0u8; 16];
    cdb[0] = ATA_PASS_THROUGH_16;
    let has_data = data.is_some();
    // protocol: PIO data-in (4) with data, non-data (3) without; byte 2: CK_COND | T_DIR | BYT_BLOK | T_LENGTH
    cdb[1] = if has_data { 4 << 1 } else { 3 << 1 };
    cdb[2] = if has_data {
        0x20 | 0x10 | 0x08 | 0x02
    } else {
        0x20
    };
    cdb[4] = feature;
    // Every SMART command carries 0x4F and 0xC2 in LBA mid and LBA high.
    cdb[6] = if has_data { 1 } else { 0 };
    cdb[10] = 0x4F;
    cdb[12] = 0xC2;
    cdb[14] = ATA_SMART;
    let mut sense = [0u8; 32];
    // The command went through when the ioctl returned 0 and the host adapter reports no error.
    match sys_raw::sg_io(dev, &cdb, data, &mut sense, 5000) {
        Ok((0, 0)) => Some(sense),
        _ => None,
    }
}

/// The raw value of SMART attribute `id`. The table holds 30 entries of 12 bytes from offset 2,
/// with the raw value little-endian in bytes 5..11.
fn attr_raw(data: &[u8; 512], id: u8) -> Option<i64> {
    (0..30)
        .map(|i| &data[2 + i * 12..2 + i * 12 + 12])
        .find(|a| a[0] == id)
        .map(|a| {
            a[5..11]
                .iter()
                .rev()
                .fold(0i64, |acc, b| (acc << 8) | *b as i64)
        })
}

/// Reads SMART from a raw disk device (`/dev/sda`).
pub fn read_device(path: &Path) -> Option<Smart> {
    let dev = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(open_flags(OFlags::NONBLOCK))
        .open(path)
        .ok()?;
    let mut data = [0u8; 512];
    ata_smart(&dev, SMART_READ_DATA, Some(&mut data))?;
    let sense = ata_smart(&dev, SMART_RETURN_STATUS, None);
    // The ATA return descriptor (type 0x09) in descriptor-format sense: LBA mid at +9, LBA high at
    // +11. A disk past its failure threshold answers 0xF4 and 0x2C there instead of 0x4F and 0xC2.
    let healthy = match sense {
        Some(s) if s[0] & 0x7f == 0x72 && s[8] == 0x09 => !(s[17] == 0xF4 && s[19] == 0x2C),
        _ => true,
    };
    Some(Smart {
        healthy,
        reallocated: attr_raw(&data, 5),
        pending: attr_raw(&data, 197),
        temp_c: attr_raw(&data, 194).map(|v| v & 0xff),
        power_on_hours: attr_raw(&data, 9).map(|v| v & 0xffff_ffff),
        io_errors: attr_raw(&data, 199),
    })
}

/// The disk behind a mounted data directory, from `/proc/self/mountinfo` (partition -> whole disk).
pub fn device_for_mount(dir: &Path) -> Option<std::path::PathBuf> {
    let info = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
    let want = dir.canonicalize().ok()?;
    let mut best: Option<(usize, String)> = None;
    for line in info.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        if f.len() < 10 {
            continue;
        }
        let mount_point = f[4];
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
    Some(std::path::PathBuf::from(format!("/dev/{whole}")))
}

pub fn read_for_mount(dir: &Path) -> Option<Smart> {
    read_device(&device_for_mount(dir)?)
}

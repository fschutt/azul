//! Reads a disk's SMART data with an ATA PASS-THROUGH (16) command over `SG_IO`, because the image
//! has no smartctl. Linux only. The `unsafe` here is only the ioctl and its `#[repr(C)]` header. On
//! anything that is not a SATA disk (virtio in VMs) it returns None, which the caller treats as
//! "no data".

#![allow(unsafe_code)]

use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::Path;

use super::repair::Smart;

const SG_IO: libc::c_ulong = 0x2285;
const SG_DXFER_FROM_DEV: libc::c_int = -3;
const ATA_PASS_THROUGH_16: u8 = 0x85;
const ATA_SMART: u8 = 0xB0;
const SMART_READ_DATA: u8 = 0xD0;
const SMART_RETURN_STATUS: u8 = 0xDA;

/// Linux's `sg_io_hdr_t` from `<scsi/sg.h>` (see `man 4 sg`). The fields must keep this order and
/// these types. [`ata_smart`] fills in the request and reads back `host_status`.
#[repr(C)]
struct SgIoHdr {
    /// Always `'S'`.
    interface_id: libc::c_int,
    /// `SG_DXFER_FROM_DEV` when data comes back, else none (-1).
    dxfer_direction: libc::c_int,
    /// The command's length (16).
    cmd_len: u8,
    /// The sense buffer's size.
    mx_sb_len: u8,
    /// 0: `dxferp` is one buffer, not a list.
    iovec_count: u16,
    /// The data buffer's size.
    dxfer_len: u32,
    /// The data buffer.
    dxferp: *mut libc::c_void,
    /// The command.
    cmdp: *mut u8,
    /// The sense buffer.
    sbp: *mut u8,
    /// In milliseconds.
    timeout: u32,
    /// Unused here (0).
    flags: u32,
    /// Unused here (0).
    pack_id: libc::c_int,
    /// Unused here.
    usr_ptr: *mut libc::c_void,
    /// The SCSI status (out).
    status: u8,
    /// Out, unused here.
    masked_status: u8,
    /// Out, unused here.
    msg_status: u8,
    /// How much sense data the kernel wrote (out).
    sb_len_wr: u8,
    /// Non-zero when the host adapter failed the command (out).
    host_status: u16,
    /// Out, unused here.
    driver_status: u16,
    /// Out, unused here.
    resid: libc::c_int,
    /// Out, unused here.
    duration: u32,
    /// Out, unused here.
    info: u32,
}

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
    let (ptr, len) = match data {
        Some(d) => (d.as_mut_ptr() as *mut libc::c_void, 512u32),
        None => (std::ptr::null_mut(), 0),
    };
    let mut hdr = SgIoHdr {
        interface_id: b'S' as libc::c_int,
        dxfer_direction: if has_data { SG_DXFER_FROM_DEV } else { -1 },
        cmd_len: 16,
        mx_sb_len: 32,
        iovec_count: 0,
        dxfer_len: len,
        dxferp: ptr,
        cmdp: cdb.as_mut_ptr(),
        sbp: sense.as_mut_ptr(),
        timeout: 5000,
        flags: 0,
        pack_id: 0,
        usr_ptr: std::ptr::null_mut(),
        status: 0,
        masked_status: 0,
        msg_status: 0,
        sb_len_wr: 0,
        host_status: 0,
        driver_status: 0,
        resid: 0,
        duration: 0,
        info: 0,
    };
    // SAFETY: `hdr` and every buffer it points to live for the duration of the call; the kernel only
    // writes within `dxfer_len` and `mx_sb_len`.
    let rc = unsafe { libc::ioctl(dev.as_raw_fd(), SG_IO as _, &mut hdr as *mut SgIoHdr) };
    if rc != 0 || hdr.host_status != 0 {
        return None;
    }
    Some(sense)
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
        .custom_flags(libc::O_NONBLOCK)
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

use std::os::unix::fs::OpenOptionsExt;

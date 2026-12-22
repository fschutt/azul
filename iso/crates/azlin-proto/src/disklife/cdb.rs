//! The commands the node sends a data disk, as SCSI command blocks (CDBs) for Linux's `SG_IO`.
//!
//! SATA disks get ATA commands wrapped in ATA PASS-THROUGH (16) from the SCSI / ATA translation
//! standard (SAT); SAS disks get plain SCSI commands. Only init sends them (it needs
//! `CAP_SYS_RAWIO`); building them here keeps the byte layouts testable on every platform.

use super::health::TestKind;

/// ATA PASS-THROUGH (16).
const ATA_16: u8 = 0x85;
/// The ATA SMART command and its features.
const ATA_SMART: u8 = 0xB0;
const SMART_READ_DATA: u8 = 0xD0;
const SMART_READ_LOG: u8 = 0xD5;
const SMART_EXECUTE_OFFLINE: u8 = 0xD4;
const SMART_RETURN_STATUS: u8 = 0xDA;
/// ATA IDENTIFY DEVICE.
const ATA_IDENTIFY: u8 = 0xEC;
/// The SMART self-test log's address.
pub const SELFTEST_LOG: u8 = 0x06;

/// One command: its CDB and whether it reads a sector's worth of data from the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub cdb: Vec<u8>,
    /// The disk returns data (at most 512 bytes); else the command moves none.
    pub data_in: bool,
}

/// An ATA command through ATA PASS-THROUGH (16). With `data_in` the disk returns one 512-byte
/// block (PIO data-in, the length counted in blocks in the sector count field); without, it is a
/// non-data command whose ATA registers come back in the sense data (CK_COND).
pub fn ata(
    command: u8,
    feature: u8,
    count: u8,
    lba_low: u8,
    smart: bool,
    data_in: bool,
) -> Command {
    // byte 1: the ATA protocol (PIO data-in 4, non-data 3); byte 2: for data, T_DIR (from the
    // disk), BYT_BLOK (counted in blocks) and T_LENGTH 2 (the count is in the sector count
    // field); without data, CK_COND so the registers come back in the sense data
    let (protocol, flags) = if data_in {
        (4u8, 0x08 | 0x04 | 0x02)
    } else {
        (3u8, 0x20)
    };
    // every SMART command carries 0x4F and 0xC2 in LBA mid and LBA high
    let (mid, high) = if smart { (0x4F, 0xC2) } else { (0, 0) };
    Command {
        cdb: vec![
            ATA_16,
            protocol << 1,
            flags,
            0,
            feature,
            0,
            count,
            0,
            lba_low,
            0,
            mid,
            0,
            high,
            0,
            command,
            0,
        ],
        data_in,
    }
}

/// SMART READ DATA: the attribute table and the self-test status (512 bytes).
pub fn smart_read_data() -> Command {
    ata(ATA_SMART, SMART_READ_DATA, 1, 0, true, true)
}

/// SMART RETURN STATUS: the disk's own verdict, in the returned registers.
pub fn smart_return_status() -> Command {
    ata(ATA_SMART, SMART_RETURN_STATUS, 0, 0, true, false)
}

/// SMART READ LOG of one sector at `log` (the self-test log is [`SELFTEST_LOG`]).
pub fn smart_read_log(log: u8) -> Command {
    ata(ATA_SMART, SMART_READ_LOG, 1, log, true, true)
}

/// SMART EXECUTE OFF-LINE IMMEDIATE: starts a self-test in the background (short or extended),
/// or with `None` aborts the one running.
pub fn ata_self_test(kind: Option<TestKind>) -> Command {
    let sub = match kind {
        Some(TestKind::Short) => 1,
        Some(TestKind::Long) => 2,
        None => 0x7F,
    };
    ata(ATA_SMART, SMART_EXECUTE_OFFLINE, 0, sub, true, false)
}

/// IDENTIFY DEVICE (512 bytes).
pub fn identify() -> Command {
    ata(ATA_IDENTIFY, 0, 1, 0, false, true)
}

/// LOG SENSE (10) of `page` / `subpage`, cumulative values, at most 512 bytes back.
pub fn log_sense(page: u8, subpage: u8) -> Command {
    // PC 01b (cumulative values) in the top bits of byte 2; 512 bytes at most (bytes 7-8)
    Command {
        cdb: vec![
            0x4D,
            0,
            0x40 | (page & 0x3F),
            subpage,
            0,
            0,
            0,
            0x02,
            0x00,
            0,
        ],
        data_in: true,
    }
}

/// INQUIRY (6): the standard data, or with `vpd` that VPD page.
pub fn inquiry(vpd: Option<u8>) -> Command {
    let cdb = match vpd {
        None => vec![0x12, 0, 0, 0, 96, 0],
        Some(page) => vec![0x12, 1, page, 0, 252, 0],
    };
    Command { cdb, data_in: true }
}

/// READ DEFECT DATA (10) of the grown list, its 4-byte header only (the count is all we use).
pub fn read_grown_defects() -> Command {
    // byte 2: the grown list (GLIST) in the bytes-from-index format (4); a disk that keeps
    // another format answers in it and says which in the header
    Command {
        cdb: vec![0x37, 0, 0x08 | 0x04, 0, 0, 0, 0, 0, 4, 0],
        data_in: true,
    }
}

/// SEND DIAGNOSTIC (6): starts a background self-test (short or extended), or with `None` aborts
/// the background self-test running.
pub fn scsi_self_test(kind: Option<TestKind>) -> Command {
    // the self-test code in the top 3 bits of byte 1: background short 1, background extended 2,
    // abort the background test 4
    let code: u8 = match kind {
        Some(TestKind::Short) => 1,
        Some(TestKind::Long) => 2,
        None => 4,
    };
    Command {
        cdb: vec![0x1D, code << 5, 0, 0, 0, 0],
        data_in: false,
    }
}

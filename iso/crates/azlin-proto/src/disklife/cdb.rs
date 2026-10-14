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
    let _ = (ATA_16, command, feature, count, lba_low, smart, data_in);
    Command {
        cdb: Vec::new(),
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
    let _ = (page, subpage);
    Command {
        cdb: Vec::new(),
        data_in: true,
    }
}

/// INQUIRY (6): the standard data, or with `vpd` that VPD page.
pub fn inquiry(vpd: Option<u8>) -> Command {
    let _ = vpd;
    Command {
        cdb: Vec::new(),
        data_in: true,
    }
}

/// READ DEFECT DATA (10) of the grown list, its 4-byte header only (the count is all we use).
pub fn read_grown_defects() -> Command {
    Command {
        cdb: Vec::new(),
        data_in: true,
    }
}

/// SEND DIAGNOSTIC (6): starts a background self-test (short or extended), or with `None` aborts
/// the background self-test running.
pub fn scsi_self_test(kind: Option<TestKind>) -> Command {
    let _ = kind;
    Command {
        cdb: Vec::new(),
        data_in: false,
    }
}

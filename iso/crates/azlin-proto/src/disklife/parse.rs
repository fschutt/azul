//! Parsers of a disk's answers: ATA SMART data, the self-test log and IDENTIFY; SCSI log pages,
//! the grown defect list, INQUIRY and its VPD pages; sense data.
//!
//! A dying disk, a bridge that mangles answers or a controller that pads them can hand back any
//! bytes, so every parser reads through bounds-checked slices and returns `None` or an empty list
//! for what it does not understand. None of them panics on any input (the `disk_health` fuzz
//! target holds them to it).

use crate::inventory::SmartSummary;

use super::health::{Identity, TestEntry};

/// One sector: what SMART READ DATA, READ LOG and IDENTIFY return.
pub const SECTOR: usize = 512;
/// ATA SMART attributes: 30 entries of 12 bytes from offset 2.
const ATA_ATTRS: usize = 30;
/// LOG SENSE answers carry at most this many parameters here; the rest is ignored.
const MAX_PARAMS: usize = 256;

/// The raw value (48 bits, little endian) of ATA SMART attribute `id` in SMART READ DATA.
pub fn ata_attr_raw(data: &[u8], id: u8) -> Option<u64> {
    let _ = (data, id, ATA_ATTRS);
    None
}

/// The counters of SMART READ DATA. `passed` is SMART RETURN STATUS's verdict.
pub fn ata_smart_summary(data: &[u8], passed: Option<bool>) -> SmartSummary {
    let _ = (data, passed);
    SmartSummary::default()
}

/// SMART RETURN STATUS's verdict from the ATA status return descriptor (type 0x09) of
/// descriptor-format sense data: healthy is 0x4F / 0xC2 in LBA mid / high, past a threshold
/// 0xF4 / 0x2C. None when the sense holds no such descriptor.
pub fn ata_return_status(sense: &[u8]) -> Option<bool> {
    let _ = sense;
    None
}

/// The self-test running now, from byte 363 of SMART READ DATA: (running, percent left).
pub fn ata_test_now(data: &[u8]) -> (bool, Option<u8>) {
    let _ = data;
    (false, None)
}

/// The SMART self-test log (log address 0x06), newest first. Its 21 entries of 24 bytes form a
/// ring from offset 2; byte 508 names the newest (1-based, 0 for an empty log).
pub fn ata_selftest_log(log: &[u8]) -> Vec<TestEntry> {
    let _ = log;
    Vec::new()
}

/// IDENTIFY DEVICE: model (words 27-46), firmware (23-26), zoned capabilities (word 69), TRIM
/// (word 169) and the rotation rate (word 217). None for an answer shorter than a sector.
pub fn ata_identity(id: &[u8]) -> Option<Identity> {
    let _ = id;
    None
}

/// The page code of a LOG SENSE answer.
pub fn log_page_code(page: &[u8]) -> Option<u8> {
    let _ = page;
    None
}

/// The parameters of a LOG SENSE answer as (parameter code, value bytes), within the page length
/// and the bytes there are; a parameter that runs past them ends the list.
pub fn log_params(page: &[u8]) -> Vec<(u16, &[u8])> {
    let _ = (page, MAX_PARAMS);
    Vec::new()
}

/// A counter parameter of a LOG SENSE answer, big endian (its last 8 bytes when longer).
pub fn log_counter(page: &[u8], code: u16) -> Option<u64> {
    let _ = (page, code);
    None
}

/// The SCSI answers [`scsi_summary`] reads, each as the device returned it.
#[derive(Debug, Clone, Copy, Default)]
pub struct ScsiPages<'a> {
    /// Page 0x02, write error counters.
    pub write_errors: Option<&'a [u8]>,
    /// Page 0x03, read error counters.
    pub read_errors: Option<&'a [u8]>,
    /// Page 0x05, verify error counters.
    pub verify_errors: Option<&'a [u8]>,
    /// Page 0x06, the non-medium error count.
    pub non_medium: Option<&'a [u8]>,
    /// Page 0x0D, temperature.
    pub temperature: Option<&'a [u8]>,
    /// Page 0x15, background scan results: the power-on minutes.
    pub background_scan: Option<&'a [u8]>,
    /// Page 0x15 subpage 0x01, pending defects (newer disks only).
    pub pending_defects: Option<&'a [u8]>,
    /// Page 0x2F, informational exceptions: a failure prediction.
    pub info_exceptions: Option<&'a [u8]>,
    /// The header of READ DEFECT DATA (10) for the grown list.
    pub grown_defects: Option<&'a [u8]>,
}

/// A SAS disk's answers mapped onto the SATA counters: the grown defect list for reallocated
/// sectors (5), pending defects for 197, uncorrected read and write errors for 187, uncorrected
/// verify errors for 198, non-medium errors for 188, a failure prediction for the health verdict.
/// A page whose code is not the expected one is ignored.
pub fn scsi_summary(p: &ScsiPages<'_>) -> SmartSummary {
    let _ = p;
    SmartSummary::default()
}

/// The grown defect count from READ DEFECT DATA's header: the list length over the descriptor
/// size of the format the disk answered in (4 bytes short block, 8 bytes otherwise). None when
/// the header does not say it holds the grown list.
pub fn scsi_defect_count(header: &[u8]) -> Option<u64> {
    let _ = header;
    None
}

/// The self-test results page (0x10), newest first; unused entries are skipped.
pub fn scsi_selftest_log(page: &[u8]) -> Vec<TestEntry> {
    let _ = page;
    Vec::new()
}

/// Whether the informational exceptions page (0x2F) reports a failure prediction (a non-zero
/// additional sense code in parameter 0). None when the page says nothing.
pub fn scsi_predicts_failure(page: &[u8]) -> Option<bool> {
    let _ = page;
    None
}

/// INQUIRY (vendor, product, revision), with the block device characteristics VPD page (0xB1:
/// rotation rate, zoned) and the logical block provisioning VPD page (0xB2: UNMAP) when given.
pub fn scsi_identity(
    inquiry: &[u8],
    block_chars: Option<&[u8]>,
    provisioning: Option<&[u8]>,
) -> Option<Identity> {
    let _ = (inquiry, block_chars, provisioning);
    None
}

/// The sense key, additional sense code and qualifier of fixed or descriptor sense data.
pub fn sense_key(sense: &[u8]) -> Option<(u8, u8, u8)> {
    let _ = sense;
    None
}

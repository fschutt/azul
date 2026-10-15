//! Parsers of a disk's answers: ATA SMART data, the self-test log and IDENTIFY; SCSI log pages,
//! the grown defect list, INQUIRY and its VPD pages; sense data.
//!
//! A dying disk, a bridge that mangles answers or a controller that pads them can hand back any
//! bytes, so every parser reads through bounds-checked slices and returns `None` or an empty list
//! for what it does not understand. None of them panics on any input (the `disk_health` fuzz
//! target holds them to it).

use crate::inventory::SmartSummary;

use super::health::{Identity, TestEntry, TestKind, TestOutcome};

/// One sector: what SMART READ DATA, READ LOG and IDENTIFY return.
pub const SECTOR: usize = 512;
/// ATA SMART attributes: 30 entries of 12 bytes from offset 2.
const ATA_ATTRS: usize = 30;
/// The ATA self-test log's ring: 21 entries of 24 bytes from offset 2; byte 508 names the newest.
const ATA_LOG_ENTRIES: usize = 21;
const ATA_LOG_INDEX: usize = 508;
/// LOG SENSE answers carry at most this many parameters here; the rest is ignored.
const MAX_PARAMS: usize = 256;

/// Little-endian bytes as a number (at most 8 of them are used).
fn le(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .take(8)
        .rev()
        .fold(0u64, |acc, b| (acc << 8) | u64::from(*b))
}

/// Big-endian bytes as a number: the last 8 when there are more.
fn be(bytes: &[u8]) -> u64 {
    let skip = bytes.len().saturating_sub(8);
    bytes
        .iter()
        .skip(skip)
        .fold(0u64, |acc, b| (acc << 8) | u64::from(*b))
}

fn byte(b: &[u8], i: usize) -> Option<u8> {
    b.get(i).copied()
}

fn be16(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_be_bytes([
        byte(b, i)?,
        byte(b, i.checked_add(1)?)?,
    ]))
}

/// ATA's word `w` of a 512-byte answer (little endian).
fn word(b: &[u8], w: usize) -> Option<u16> {
    let i = w.checked_mul(2)?;
    Some(u16::from_le_bytes([
        byte(b, i)?,
        byte(b, i.checked_add(1)?)?,
    ]))
}

/// Printable ASCII, trimmed: model strings come from firmware and may carry anything.
fn text(bytes: &[u8]) -> String {
    let s: String = bytes
        .iter()
        .map(|c| {
            if c.is_ascii_graphic() || *c == b' ' {
                char::from(*c)
            } else {
                ' '
            }
        })
        .collect();
    s.trim().to_string()
}

/// An ATA string over words `first..first + words`: two characters per word, the first in the
/// high byte.
fn ata_text(id: &[u8], first: usize, words: usize) -> Option<String> {
    let mut out = Vec::with_capacity(words * 2);
    for w in first..first.checked_add(words)? {
        let [lo, hi] = word(id, w)?.to_le_bytes();
        out.push(hi);
        out.push(lo);
    }
    Some(text(&out))
}

/// The raw value (48 bits, little endian) of ATA SMART attribute `id` in SMART READ DATA.
pub fn ata_attr_raw(data: &[u8], id: u8) -> Option<u64> {
    if id == 0 {
        return None;
    }
    for i in 0..ATA_ATTRS {
        let start = 2 + i * 12;
        let Some(entry) = data.get(start..start + 12) else {
            break;
        };
        if entry.first() == Some(&id) {
            return entry.get(5..11).map(le);
        }
    }
    None
}

/// The counters of SMART READ DATA. `passed` is SMART RETURN STATUS's verdict.
pub fn ata_smart_summary(data: &[u8], passed: Option<bool>) -> SmartSummary {
    let attr = |id| ata_attr_raw(data, id);
    // the temperature is the raw value's low byte (the rest holds minimum and maximum); some
    // disks report it as attribute 190 only
    let temp = attr(194).or_else(|| attr(190)).map(|v| (v & 0xff) as i64);
    SmartSummary {
        readable: data.len() >= SECTOR,
        passed,
        reallocated: attr(5),
        pending: attr(197),
        uncorrectable: attr(187),
        offline_uncorrectable: attr(198),
        command_timeouts: attr(188),
        crc_errors: attr(199),
        temp_c: temp,
        // power-on hours: the low 32 bits (some firmware keeps minutes or seconds above them)
        power_on_hours: attr(9).map(|v| v & 0xffff_ffff),
    }
}

/// The descriptors of descriptor-format sense data (response code 0x72 or 0x73).
fn sense_descriptors(sense: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let code = byte(sense, 0).map(|c| c & 0x7f);
    if code != Some(0x72) && code != Some(0x73) {
        return out;
    }
    let total = usize::from(byte(sense, 7).unwrap_or(0));
    let end = sense.len().min(8 + total);
    let mut at = 8;
    // a descriptor is at least 2 bytes; the bound keeps a broken length from looping
    while at + 2 <= end && out.len() < 32 {
        let len = usize::from(byte(sense, at + 1).unwrap_or(0));
        let Some(d) = sense.get(at..(at + 2 + len).min(end)) else {
            break;
        };
        out.push(d);
        at += 2 + len;
    }
    out
}

/// SMART RETURN STATUS's verdict from the ATA status return descriptor (type 0x09) of
/// descriptor-format sense data: healthy is 0x4F / 0xC2 in LBA mid / high, past a threshold
/// 0xF4 / 0x2C. None when the sense holds no such descriptor.
pub fn ata_return_status(sense: &[u8]) -> Option<bool> {
    let d = sense_descriptors(sense)
        .into_iter()
        .find(|d| d.first() == Some(&0x09) && d.len() >= 14)?;
    match (byte(d, 9)?, byte(d, 11)?) {
        (0x4F, 0xC2) => Some(true),
        (0xF4, 0x2C) => Some(false),
        _ => None,
    }
}

/// Whether the ATA registers in the sense data report an error (the status register's ERR bit
/// or a non-zero error register): the disk refused a non-data command. None without the
/// descriptor.
pub fn ata_status_error(sense: &[u8]) -> Option<bool> {
    let d = sense_descriptors(sense)
        .into_iter()
        .find(|d| d.first() == Some(&0x09) && d.len() >= 14)?;
    Some(byte(d, 13)? & 0x01 != 0 || byte(d, 3)? != 0)
}

/// The self-test running now, from byte 363 of SMART READ DATA: (running, percent left).
pub fn ata_test_now(data: &[u8]) -> (bool, Option<u8>) {
    match byte(data, 363) {
        Some(b) if b >> 4 == 0x0F => (true, Some((b & 0x0F).saturating_mul(10).min(100))),
        _ => (false, None),
    }
}

/// An ATA self-test execution status (the high nibble) as an outcome.
fn ata_outcome(status: u8) -> TestOutcome {
    match status >> 4 {
        0 => TestOutcome::Passed,
        1 => TestOutcome::Aborted,
        2 => TestOutcome::Interrupted,
        3..=8 => TestOutcome::Failed,
        0x0F => TestOutcome::Running,
        _ => TestOutcome::Unknown,
    }
}

/// The SMART self-test log (log address 0x06), newest first. Its 21 entries of 24 bytes form a
/// ring from offset 2; byte 508 names the newest (1-based, 0 for an empty log).
pub fn ata_selftest_log(log: &[u8]) -> Vec<TestEntry> {
    let mut out = Vec::new();
    if log.len() < SECTOR {
        return out;
    }
    let newest = usize::from(byte(log, ATA_LOG_INDEX).unwrap_or(0));
    if newest == 0 || newest > ATA_LOG_ENTRIES {
        return out;
    }
    for back in 0..ATA_LOG_ENTRIES {
        let slot = (newest - 1 + ATA_LOG_ENTRIES - back) % ATA_LOG_ENTRIES;
        let start = 2 + slot * 24;
        let Some(e) = log.get(start..start + 24) else {
            continue;
        };
        let test = byte(e, 0).unwrap_or(0);
        if test == 0 {
            continue;
        }
        let kind = match test {
            0x01 | 0x81 => Some(TestKind::Short),
            0x02 | 0x82 => Some(TestKind::Long),
            _ => None,
        };
        let outcome = ata_outcome(byte(e, 1).unwrap_or(0));
        let hours = word(e, 1).unwrap_or(0);
        let lba = e.get(5..9).map(le);
        out.push(TestEntry {
            kind,
            outcome,
            power_on_hours: u32::from(hours),
            failing_lba: lba.filter(|l| outcome == TestOutcome::Failed && *l != 0xFFFF_FFFF),
        });
    }
    out
}

fn zoned_name(bits: u16) -> &'static str {
    match bits & 0x3 {
        1 => "host-aware",
        2 => "device-managed",
        _ => "none",
    }
}

/// IDENTIFY DEVICE: model (words 27-46), firmware (23-26), zoned capabilities (word 69), TRIM
/// (word 169) and the rotation rate (word 217). None for an answer shorter than a sector.
pub fn ata_identity(id: &[u8]) -> Option<Identity> {
    if id.len() < SECTOR {
        return None;
    }
    let rpm = match word(id, 217)? {
        0 => None,
        1 => Some(1),
        v @ 0x0401..=0xFFFE => Some(v),
        _ => None,
    };
    Some(Identity {
        model: ata_text(id, 27, 20)?,
        firmware: ata_text(id, 23, 4)?,
        trim: word(id, 169)? & 1 == 1,
        rpm,
        zoned: zoned_name(word(id, 69)?).to_string(),
    })
}

/// The page code of a LOG SENSE answer.
pub fn log_page_code(page: &[u8]) -> Option<u8> {
    byte(page, 0).map(|b| b & 0x3f)
}

/// The page code and subpage, checked against what was asked for.
fn is_page(page: &[u8], code: u8, sub: u8) -> bool {
    log_page_code(page) == Some(code) && byte(page, 1).unwrap_or(0) == sub
}

/// The parameters of a LOG SENSE answer as (parameter code, value bytes), within the page length
/// and the bytes there are; a parameter that runs past them ends the list.
pub fn log_params(page: &[u8]) -> Vec<(u16, &[u8])> {
    let mut out = Vec::new();
    let Some(len) = be16(page, 2) else {
        return out;
    };
    let end = page.len().min(4 + usize::from(len));
    let mut at = 4;
    while at + 4 <= end && out.len() < MAX_PARAMS {
        let (Some(code), Some(n)) = (be16(page, at), byte(page, at + 3)) else {
            break;
        };
        let start = at + 4;
        let stop = start + usize::from(n);
        if stop > end {
            break;
        }
        let Some(value) = page.get(start..stop) else {
            break;
        };
        out.push((code, value));
        at = stop;
    }
    out
}

/// A counter parameter of a LOG SENSE answer, big endian (its last 8 bytes when longer).
pub fn log_counter(page: &[u8], code: u16) -> Option<u64> {
    log_params(page)
        .into_iter()
        .find(|(c, v)| *c == code && !v.is_empty())
        .map(|(_, v)| be(v))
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

/// `b` when it is the page asked for, else None.
fn page<'a>(b: Option<&'a [u8]>, code: u8, sub: u8) -> Option<&'a [u8]> {
    b.filter(|b| is_page(b, code, sub))
}

/// The "total uncorrected errors" parameter of an error counter page.
const UNCORRECTED: u16 = 0x0006;

/// A SAS disk's answers mapped onto the SATA counters: the grown defect list for reallocated
/// sectors (5), pending defects for 197, uncorrected read and write errors for 187, uncorrected
/// verify errors for 198, non-medium errors for 188, a failure prediction for the health verdict.
/// A page whose code is not the expected one is ignored.
pub fn scsi_summary(p: &ScsiPages<'_>) -> SmartSummary {
    let write = page(p.write_errors, 0x02, 0);
    let read = page(p.read_errors, 0x03, 0);
    let verify = page(p.verify_errors, 0x05, 0);
    let non_medium = page(p.non_medium, 0x06, 0);
    let temperature = page(p.temperature, 0x0D, 0);
    let scan = page(p.background_scan, 0x15, 0);
    let pending = page(p.pending_defects, 0x15, 0x01);
    let ie = page(p.info_exceptions, 0x2F, 0);
    let read_unc = read.and_then(|b| log_counter(b, UNCORRECTED));
    let write_unc = write.and_then(|b| log_counter(b, UNCORRECTED));
    let uncorrectable = match (read_unc, write_unc) {
        (None, None) => None,
        (r, w) => Some(r.unwrap_or(0).saturating_add(w.unwrap_or(0))),
    };
    let temp_c = temperature
        .and_then(|b| {
            log_params(b)
                .into_iter()
                .find(|(c, _)| *c == 0)
                .and_then(|(_, v)| byte(v, 1))
        })
        .filter(|t| *t != 0xFF)
        .map(i64::from);
    let power_on_hours = scan.and_then(|b| {
        log_params(b)
            .into_iter()
            .find(|(c, _)| *c == 0)
            .and_then(|(_, v)| v.get(0..4).map(be))
            .map(|minutes| minutes / 60)
    });
    let reallocated = p.grown_defects.and_then(scsi_defect_count);
    let readable = [
        write,
        read,
        verify,
        non_medium,
        temperature,
        scan,
        pending,
        ie,
    ]
    .iter()
    .any(Option::is_some)
        || reallocated.is_some();
    SmartSummary {
        readable,
        passed: ie.and_then(scsi_predicts_failure).map(|fails| !fails),
        reallocated,
        pending: pending.and_then(|b| log_counter(b, 0)),
        uncorrectable,
        offline_uncorrectable: verify.and_then(|b| log_counter(b, UNCORRECTED)),
        command_timeouts: non_medium.and_then(|b| log_counter(b, 0)),
        crc_errors: None,
        temp_c,
        power_on_hours,
    }
}

/// The grown defect count from READ DEFECT DATA's header: the list length over the descriptor
/// size of the format the disk answered in (4 bytes short block, 8 bytes otherwise). None when
/// the header does not say it holds the grown list.
pub fn scsi_defect_count(header: &[u8]) -> Option<u64> {
    let flags = byte(header, 1)?;
    let len = be16(header, 2)?;
    // GLISTV: the grown list is valid
    if flags & 0x08 == 0 {
        return None;
    }
    let size = if flags & 0x07 == 0 { 4 } else { 8 };
    Some(u64::from(len) / size)
}

/// A SCSI self-test result (the low nibble of a log entry's first byte) as an outcome.
fn scsi_outcome(result: u8) -> TestOutcome {
    match result {
        0 => TestOutcome::Passed,
        1 => TestOutcome::Aborted,
        2 => TestOutcome::Interrupted,
        3..=7 => TestOutcome::Failed,
        0x0F => TestOutcome::Running,
        _ => TestOutcome::Unknown,
    }
}

/// The self-test results page (0x10), newest first; unused entries are skipped.
pub fn scsi_selftest_log(page: &[u8]) -> Vec<TestEntry> {
    if !is_page(page, 0x10, 0) {
        return Vec::new();
    }
    log_params(page)
        .into_iter()
        .filter(|(code, v)| (1..=20).contains(code) && v.len() >= 12)
        .filter(|(_, v)| v.iter().any(|b| *b != 0))
        .map(|(_, v)| {
            let first = byte(v, 0).unwrap_or(0);
            let kind = match first >> 5 {
                1 | 5 => Some(TestKind::Short),
                2 | 6 => Some(TestKind::Long),
                _ => None,
            };
            let outcome = scsi_outcome(first & 0x0F);
            let lba = v.get(4..12).map(be);
            TestEntry {
                kind,
                outcome,
                power_on_hours: u32::from(be16(v, 2).unwrap_or(0)),
                failing_lba: lba.filter(|l| outcome == TestOutcome::Failed && *l != u64::MAX),
            }
        })
        .collect()
}

/// Whether the informational exceptions page (0x2F) reports a failure prediction (a non-zero
/// additional sense code in parameter 0). None when the page says nothing.
pub fn scsi_predicts_failure(page: &[u8]) -> Option<bool> {
    if !is_page(page, 0x2F, 0) {
        return None;
    }
    log_params(page)
        .into_iter()
        .find(|(c, _)| *c == 0)
        .and_then(|(_, v)| byte(v, 0))
        .map(|asc| asc != 0)
}

/// INQUIRY (vendor, product, revision), with the block device characteristics VPD page (0xB1:
/// rotation rate, zoned) and the logical block provisioning VPD page (0xB2: UNMAP) when given.
pub fn scsi_identity(
    inquiry: &[u8],
    block_chars: Option<&[u8]>,
    provisioning: Option<&[u8]>,
) -> Option<Identity> {
    let vendor = text(inquiry.get(8..16)?);
    let product = text(inquiry.get(16..32)?);
    let firmware = text(inquiry.get(32..36)?);
    // the same naming as the inventory: "ATA" is the translation layer, not the maker
    let model = if vendor.is_empty() || vendor == "ATA" || product.starts_with(&vendor) {
        product
    } else {
        format!("{vendor} {product}")
    };
    let b1 = block_chars.filter(|b| byte(b, 1) == Some(0xB1));
    let rpm = b1.and_then(|b| be16(b, 4)).and_then(|v| match v {
        1 => Some(1),
        0x0401..=0xFFFE => Some(v),
        _ => None,
    });
    let zoned = b1
        .and_then(|b| byte(b, 8))
        .map(|z| zoned_name(u16::from(z >> 4)))
        .unwrap_or("none");
    let trim = provisioning
        .filter(|b| byte(b, 1) == Some(0xB2))
        .and_then(|b| byte(b, 5))
        .is_some_and(|f| f & 0x80 != 0);
    Some(Identity {
        model,
        firmware,
        trim,
        rpm,
        zoned: zoned.to_string(),
    })
}

/// The sense key, additional sense code and qualifier of fixed or descriptor sense data.
pub fn sense_key(sense: &[u8]) -> Option<(u8, u8, u8)> {
    match byte(sense, 0)? & 0x7f {
        0x70 | 0x71 => Some((byte(sense, 2)? & 0x0F, byte(sense, 12)?, byte(sense, 13)?)),
        0x72 | 0x73 => Some((byte(sense, 1)? & 0x0F, byte(sense, 2)?, byte(sense, 3)?)),
        _ => None,
    }
}

//! The parsers of a disk's SMART and SCSI answers read what the specifications put where, and
//! never panic on bytes a dying disk or a bad bridge sends.

use crate::disklife::health::{TestKind, TestOutcome};
use crate::disklife::parse::*;

/// An ATA SMART attribute entry: id, flags, value, worst, the 6-byte raw value, reserved.
fn put_attr(data: &mut [u8], slot: usize, id: u8, raw: u64) {
    let e = &mut data[2 + slot * 12..2 + slot * 12 + 12];
    e[0] = id;
    e[3] = 100;
    e[4] = 100;
    e[5..11].copy_from_slice(&raw.to_le_bytes()[..6]);
}

fn smart_data() -> [u8; 512] {
    let mut d = [0u8; 512];
    put_attr(&mut d, 0, 5, 3);
    put_attr(&mut d, 1, 9, 0x0000_0001_0000_5000);
    put_attr(&mut d, 2, 187, 0);
    put_attr(&mut d, 3, 188, 4);
    put_attr(&mut d, 4, 194, 0x0000_0014_0000_0023);
    put_attr(&mut d, 5, 197, 2);
    put_attr(&mut d, 6, 198, 1);
    put_attr(&mut d, 7, 199, 7);
    d
}

#[test]
fn smart_read_data_gives_the_counters_admission_and_monitoring_look_at() {
    let d = smart_data();
    assert_eq!(ata_attr_raw(&d, 5), Some(3));
    assert_eq!(ata_attr_raw(&d, 199), Some(7));
    assert_eq!(
        ata_attr_raw(&d, 1),
        None,
        "an attribute the disk does not have"
    );
    assert_eq!(ata_attr_raw(&d, 0), None, "id 0 marks an empty entry");
    let s = ata_smart_summary(&d, Some(true));
    assert!(s.readable);
    assert_eq!(s.passed, Some(true));
    assert_eq!(s.reallocated, Some(3));
    assert_eq!(s.pending, Some(2));
    assert_eq!(s.uncorrectable, Some(0));
    assert_eq!(s.offline_uncorrectable, Some(1));
    assert_eq!(s.command_timeouts, Some(4));
    assert_eq!(s.crc_errors, Some(7));
    assert_eq!(
        s.temp_c,
        Some(35),
        "the temperature is the raw value's low byte"
    );
    assert_eq!(
        s.power_on_hours,
        Some(0x5000),
        "power-on hours are the low 32 bits"
    );
}

#[test]
fn a_short_answer_has_only_the_attributes_that_fit() {
    let d = smart_data();
    // the first three entries end at byte 38
    assert_eq!(ata_attr_raw(&d[..38], 187), Some(0));
    assert_eq!(ata_attr_raw(&d[..38], 197), None);
    assert_eq!(ata_attr_raw(&[], 5), None);
}

#[test]
fn the_returned_registers_say_whether_the_disk_refused_a_command() {
    let mut s = vec![0u8; 22];
    s[0] = 0x72;
    s[7] = 14;
    s[8] = 0x09;
    s[9] = 0x0c;
    s[21] = 0x50;
    assert_eq!(
        ata_status_error(&s),
        Some(false),
        "status 0x50: ready, no error"
    );
    s[21] = 0x51;
    s[11] = 0x04;
    assert_eq!(ata_status_error(&s), Some(true), "ERR, ABRT: aborted");
    assert_eq!(ata_status_error(&[0x70, 0, 0]), None);
}

#[test]
fn byte_363_says_whether_a_self_test_runs_and_how_much_is_left() {
    let mut d = [0u8; 512];
    d[363] = 0xF3;
    assert_eq!(ata_test_now(&d), (true, Some(30)));
    d[363] = 0x00;
    assert_eq!(ata_test_now(&d), (false, None));
    d[363] = 0x24;
    assert_eq!(ata_test_now(&d), (false, None), "interrupted, not running");
    assert_eq!(ata_test_now(&d[..100]), (false, None));
}

fn log_entry(log: &mut [u8], slot: usize, test: u8, status: u8, hours: u16, lba: u32) {
    let e = &mut log[2 + slot * 24..2 + slot * 24 + 24];
    e[0] = test;
    e[1] = status;
    e[2..4].copy_from_slice(&hours.to_le_bytes());
    e[5..9].copy_from_slice(&lba.to_le_bytes());
}

#[test]
fn the_self_test_log_is_read_newest_first_from_its_ring() {
    let mut log = [0u8; 512];
    log[0] = 1;
    log_entry(&mut log, 0, 0x01, 0x00, 100, 0);
    log_entry(&mut log, 1, 0x02, 0x70, 120, 0x0012_3456);
    log_entry(&mut log, 2, 0x81, 0x00, 130, 0);
    log[508] = 3;
    let got = ata_selftest_log(&log);
    assert_eq!(got.len(), 3);
    assert_eq!(got[0].kind, Some(TestKind::Short));
    assert_eq!(got[0].outcome, TestOutcome::Passed);
    assert_eq!(got[0].power_on_hours, 130);
    assert_eq!(got[1].kind, Some(TestKind::Long));
    assert_eq!(
        got[1].outcome,
        TestOutcome::Failed,
        "status 7: a read failure"
    );
    assert_eq!(got[1].failing_lba, Some(0x0012_3456));
    assert_eq!(got[2].power_on_hours, 100);
    assert_eq!(got[2].failing_lba, None, "a passed test names no sector");
}

#[test]
fn the_ring_wraps_and_an_empty_or_broken_index_reads_as_no_log() {
    let mut log = [0u8; 512];
    log_entry(&mut log, 0, 0x02, 0x00, 300, 0);
    log_entry(&mut log, 20, 0x01, 0x10, 290, 0);
    log[508] = 1;
    let got = ata_selftest_log(&log);
    assert_eq!(
        got.iter().map(|e| e.power_on_hours).collect::<Vec<_>>(),
        vec![300, 290]
    );
    assert_eq!(got[1].outcome, TestOutcome::Aborted);
    log[508] = 0;
    assert!(ata_selftest_log(&log).is_empty());
    log[508] = 22;
    assert!(ata_selftest_log(&log).is_empty());
    assert!(ata_selftest_log(&log[..300]).is_empty());
}

/// An ATA string: two characters per word, the first in the high byte.
fn put_ata_str(id: &mut [u8], word: usize, words: usize, s: &str) {
    let mut chars: Vec<u8> = s.bytes().collect();
    chars.resize(words * 2, b' ');
    for (i, pair) in chars.chunks(2).enumerate() {
        id[(word + i) * 2] = pair[1];
        id[(word + i) * 2 + 1] = pair[0];
    }
}

fn put_word(id: &mut [u8], word: usize, v: u16) {
    id[word * 2..word * 2 + 2].copy_from_slice(&v.to_le_bytes());
}

#[test]
fn identify_gives_model_firmware_zones_trim_and_rotation() {
    let mut id = [0u8; 512];
    put_ata_str(&mut id, 27, 20, "WDC WUH721816ALE6L4");
    put_ata_str(&mut id, 23, 4, "PCGNW232");
    put_word(&mut id, 69, 0x0002);
    put_word(&mut id, 169, 0x0001);
    put_word(&mut id, 217, 7200);
    let got = ata_identity(&id).unwrap();
    assert_eq!(got.model, "WDC WUH721816ALE6L4");
    assert_eq!(got.firmware, "PCGNW232");
    assert_eq!(got.zoned, "device-managed");
    assert!(got.trim);
    assert_eq!(got.rpm, Some(7200));

    put_word(&mut id, 69, 0x0001);
    put_word(&mut id, 169, 0);
    put_word(&mut id, 217, 1);
    let got = ata_identity(&id).unwrap();
    assert_eq!(got.zoned, "host-aware");
    assert!(!got.trim);
    assert_eq!(got.rpm, Some(1), "1 means it does not rotate");

    put_word(&mut id, 69, 0);
    put_word(&mut id, 217, 0);
    let got = ata_identity(&id).unwrap();
    assert_eq!(got.zoned, "none");
    assert_eq!(got.rpm, None, "0: not reported");
    assert_eq!(ata_identity(&id[..400]), None);
}

#[test]
fn smart_return_status_reads_the_ata_return_descriptor() {
    let mut s = vec![0u8; 22];
    s[0] = 0x72;
    s[7] = 14;
    s[8] = 0x09;
    s[9] = 0x0c;
    s[17] = 0x4F;
    s[19] = 0xC2;
    assert_eq!(ata_return_status(&s), Some(true));
    s[17] = 0xF4;
    s[19] = 0x2C;
    assert_eq!(ata_return_status(&s), Some(false));
    // another descriptor first (an information descriptor of 12 bytes)
    let mut two = vec![0x72, 0, 0, 0, 0, 0, 0, 26];
    two.extend_from_slice(&[0x00, 0x0a, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    two.extend_from_slice(&[0x09, 0x0c, 0, 0, 0, 0, 0, 0, 0, 0x4F, 0, 0xC2, 0, 0x50]);
    assert_eq!(ata_return_status(&two), Some(true));
    assert_eq!(ata_return_status(&[0x70, 0, 0, 0]), None, "fixed format");
    assert_eq!(ata_return_status(&[]), None);
    assert_eq!(ata_return_status(&s[..12]), None, "a descriptor cut short");
}

/// A LOG SENSE answer of page `code` (and `sub`) with the given parameters.
fn page(code: u8, sub: u8, params: &[(u16, Vec<u8>)]) -> Vec<u8> {
    let mut body = Vec::new();
    for (c, v) in params {
        body.extend_from_slice(&c.to_be_bytes());
        body.push(0x02);
        body.push(v.len() as u8);
        body.extend_from_slice(v);
    }
    let mut p = vec![code | if sub != 0 { 0x40 } else { 0 }, sub];
    p.extend_from_slice(&(body.len() as u16).to_be_bytes());
    p.extend_from_slice(&body);
    p
}

#[test]
fn log_pages_list_their_parameters_and_counters() {
    let p = page(
        0x03,
        0,
        &[(0x0000, vec![0, 9]), (0x0006, vec![0, 0, 0, 0, 0, 0, 0, 5])],
    );
    assert_eq!(log_page_code(&p), Some(0x03));
    let params = log_params(&p);
    assert_eq!(params.len(), 2);
    assert_eq!(params[1].0, 6);
    assert_eq!(log_counter(&p, 0x0006), Some(5));
    assert_eq!(log_counter(&p, 0x0000), Some(9));
    assert_eq!(log_counter(&p, 0x0001), None);
    // a counter longer than 8 bytes keeps its last 8
    let long = page(0x03, 0, &[(0x0006, vec![1, 2, 0, 0, 0, 0, 0, 0, 0, 7])]);
    assert_eq!(log_counter(&long, 6), Some(7));
}

#[test]
fn a_log_page_cut_short_keeps_only_the_parameters_that_fit() {
    let mut p = page(0x03, 0, &[(0x0000, vec![0, 9]), (0x0006, vec![0, 0, 0, 5])]);
    // the page claims more than there is
    p[3] = 200;
    assert_eq!(log_counter(&p, 0), Some(9));
    assert_eq!(log_counter(&p, 6), Some(5));
    p.truncate(p.len() - 2);
    assert_eq!(
        log_counter(&p, 6),
        None,
        "the second parameter runs past the end"
    );
    assert_eq!(log_counter(&p, 0), Some(9));
    assert!(log_params(&[0x03]).is_empty());
    assert!(log_params(&[]).is_empty());
}

#[test]
fn a_sas_disk_maps_onto_the_sata_counters() {
    let write = page(0x02, 0, &[(0x0006, vec![0, 0, 0, 1])]);
    let read = page(0x03, 0, &[(0x0006, vec![0, 0, 0, 2])]);
    let verify = page(0x05, 0, &[(0x0006, vec![0, 0, 0, 3])]);
    let non_medium = page(0x06, 0, &[(0x0000, vec![0, 0, 0, 4])]);
    let temp = page(0x0D, 0, &[(0x0000, vec![0, 38])]);
    let scan = page(
        0x15,
        0,
        &[(0x0000, vec![0, 0, 0x4E, 0x20, 0, 0, 0, 0, 0, 0, 0, 0])],
    );
    let pending = page(0x15, 0x01, &[(0x0000, vec![0, 0, 0, 2])]);
    let ie = page(0x2F, 0, &[(0x0000, vec![0, 0, 35, 0])]);
    let defects = [0u8, 0x0D, 0, 24];
    let s = scsi_summary(&ScsiPages {
        write_errors: Some(&write),
        read_errors: Some(&read),
        verify_errors: Some(&verify),
        non_medium: Some(&non_medium),
        temperature: Some(&temp),
        background_scan: Some(&scan),
        pending_defects: Some(&pending),
        info_exceptions: Some(&ie),
        grown_defects: Some(&defects),
    });
    assert!(s.readable);
    assert_eq!(s.reallocated, Some(3), "three 8-byte grown defects");
    assert_eq!(s.pending, Some(2));
    assert_eq!(s.uncorrectable, Some(3), "read plus write");
    assert_eq!(s.offline_uncorrectable, Some(3), "verify");
    assert_eq!(s.command_timeouts, Some(4), "non-medium errors");
    assert_eq!(s.temp_c, Some(38));
    assert_eq!(s.power_on_hours, Some(333), "20,000 minutes");
    assert_eq!(s.passed, Some(true));

    // a page in the wrong place is ignored, a failure prediction fails the verdict
    let ie_bad = page(0x2F, 0, &[(0x0000, vec![0x5D, 0x10, 40, 0])]);
    let s = scsi_summary(&ScsiPages {
        read_errors: Some(&write),
        write_errors: Some(&write),
        info_exceptions: Some(&ie_bad),
        ..ScsiPages::default()
    });
    assert_eq!(s.uncorrectable, Some(1));
    assert_eq!(s.passed, Some(false));
    assert_eq!(s.reallocated, None);
    assert!(!scsi_summary(&ScsiPages::default()).readable);
}

#[test]
fn the_grown_defect_count_follows_the_answered_format() {
    assert_eq!(scsi_defect_count(&[0, 0x0D, 0, 24]), Some(3));
    assert_eq!(
        scsi_defect_count(&[0, 0x08, 0, 24]),
        Some(6),
        "short block: 4 bytes each"
    );
    assert_eq!(
        scsi_defect_count(&[0, 0x05, 0, 24]),
        None,
        "not the grown list"
    );
    assert_eq!(scsi_defect_count(&[0, 0x0D]), None);
}

fn st_entry(code: u8, result: u8, number: u8, hours: u16, lba: u64) -> Vec<u8> {
    let mut v = vec![(code << 5) | result, number];
    v.extend_from_slice(&hours.to_be_bytes());
    v.extend_from_slice(&lba.to_be_bytes());
    v.extend_from_slice(&[0, 0, 0, 0]);
    v
}

#[test]
fn the_sas_self_test_log_is_newest_first_without_unused_entries() {
    let e1 = st_entry(2, 7, 1, 258, 0xAB_CDEF);
    let e2 = st_entry(1, 0, 2, 250, u64::MAX);
    let e3 = vec![0u8; 16];
    let p = page(0x10, 0, &[(1, e1.clone()), (2, e2), (3, e3)]);
    let got = scsi_selftest_log(&p);
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].kind, Some(TestKind::Long));
    assert_eq!(got[0].outcome, TestOutcome::Failed);
    assert_eq!(got[0].power_on_hours, 258);
    assert_eq!(got[0].failing_lba, Some(0xAB_CDEF));
    assert_eq!(got[1].kind, Some(TestKind::Short));
    assert_eq!(got[1].outcome, TestOutcome::Passed);
    assert_eq!(got[1].failing_lba, None);

    let running = page(0x10, 0, &[(1, st_entry(2, 0xF, 3, 260, 0))]);
    assert_eq!(scsi_selftest_log(&running)[0].outcome, TestOutcome::Running);
    assert!(scsi_selftest_log(&page(0x03, 0, &[(1, e1)])).is_empty());
}

#[test]
fn informational_exceptions_report_a_failure_prediction() {
    assert_eq!(
        scsi_predicts_failure(&page(0x2F, 0, &[(0, vec![0x5D, 0x10, 40])])),
        Some(true)
    );
    assert_eq!(
        scsi_predicts_failure(&page(0x2F, 0, &[(0, vec![0, 0, 40])])),
        Some(false)
    );
    assert_eq!(
        scsi_predicts_failure(&page(0x03, 0, &[(0, vec![0x5D])])),
        None
    );
}

#[test]
fn inquiry_and_its_vpd_pages_give_the_identity() {
    let mut inq = vec![0u8; 36];
    inq[8..16].copy_from_slice(b"SEAGATE ");
    inq[16..32].copy_from_slice(b"ST16000NM002G   ");
    inq[32..36].copy_from_slice(b"E002");
    let mut b1 = vec![0u8; 64];
    b1[1] = 0xB1;
    b1[3] = 0x3C;
    b1[4..6].copy_from_slice(&7200u16.to_be_bytes());
    b1[8] = 0x20;
    let mut b2 = vec![0u8; 8];
    b2[1] = 0xB2;
    b2[3] = 4;
    b2[5] = 0x80;
    let got = scsi_identity(&inq, Some(&b1), Some(&b2)).unwrap();
    assert_eq!(got.model, "SEAGATE ST16000NM002G");
    assert_eq!(got.firmware, "E002");
    assert_eq!(got.rpm, Some(7200));
    assert_eq!(got.zoned, "device-managed");
    assert!(got.trim);

    let got = scsi_identity(&inq, None, None).unwrap();
    assert_eq!(got.zoned, "none");
    assert!(!got.trim);
    assert_eq!(got.rpm, None);
    // a VPD page of another code is not read as the one asked for
    b2[1] = 0xB0;
    assert!(!scsi_identity(&inq, None, Some(&b2)).unwrap().trim);
    assert_eq!(scsi_identity(&inq[..20], None, None), None);
}

#[test]
fn sense_data_gives_key_code_and_qualifier_in_either_format() {
    let fixed = [0x70, 0, 0x05, 0, 0, 0, 0, 10, 0, 0, 0, 0, 0x24, 0x00];
    assert_eq!(sense_key(&fixed), Some((5, 0x24, 0)));
    let desc = [0x72, 0x05, 0x20, 0x00, 0, 0, 0, 0];
    assert_eq!(sense_key(&desc), Some((5, 0x20, 0)));
    assert_eq!(sense_key(&fixed[..5]), None);
    assert_eq!(sense_key(&[]), None);
}

#[test]
fn no_parser_panics_on_any_bytes() {
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    for len in 0..600usize {
        let mut buf = vec![0u8; len];
        for b in buf.iter_mut() {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *b = x as u8;
        }
        for bytes in [buf.clone(), vec![0xFF; len], vec![0; len]] {
            let b = bytes.as_slice();
            let _ = ata_smart_summary(b, None);
            let _ = ata_return_status(b);
            let _ = ata_status_error(b);
            let _ = ata_test_now(b);
            let _ = ata_selftest_log(b);
            let _ = ata_identity(b);
            let _ = log_params(b);
            let _ = log_counter(b, 6);
            let _ = scsi_defect_count(b);
            let _ = scsi_selftest_log(b);
            let _ = scsi_predicts_failure(b);
            let _ = scsi_identity(b, Some(b), Some(b));
            let _ = sense_key(b);
            let _ = scsi_summary(&ScsiPages {
                write_errors: Some(b),
                read_errors: Some(b),
                verify_errors: Some(b),
                non_medium: Some(b),
                temperature: Some(b),
                background_scan: Some(b),
                pending_defects: Some(b),
                info_exceptions: Some(b),
                grown_defects: Some(b),
            });
        }
    }
}

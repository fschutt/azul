#![no_main]
//! A disk's answers to SMART and SCSI log commands, and the files the node keeps about its disks:
//! any bytes parse or are refused, without a panic. A dying disk or a bad bridge can send
//! anything, and a health file or a burn-in marker can be damaged on disk.
use azlin_proto::disklife::burnin::{compare, Marker};
use azlin_proto::disklife::health::DiskHealth;
use azlin_proto::disklife::parse::*;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = ata_smart_summary(data, None);
    let _ = ata_return_status(data);
    let _ = ata_test_now(data);
    let _ = ata_selftest_log(data);
    let _ = ata_identity(data);
    let _ = log_params(data);
    let _ = log_counter(data, 6);
    let _ = scsi_defect_count(data);
    let _ = scsi_selftest_log(data);
    let _ = scsi_predicts_failure(data);
    let _ = sense_key(data);
    let half = data.len() / 2;
    let (a, b) = data.split_at(half);
    let _ = scsi_identity(a, Some(b), Some(data));
    let _ = scsi_summary(&ScsiPages {
        write_errors: Some(a),
        read_errors: Some(b),
        verify_errors: Some(data),
        non_medium: Some(a),
        temperature: Some(b),
        background_scan: Some(data),
        pending_defects: Some(a),
        info_exceptions: Some(b),
        grown_defects: Some(data),
    });
    let _ = Marker::parse(data);
    let _ = serde_json::from_slice::<DiskHealth>(data);
    let _ = compare(7, 4096, data);
});

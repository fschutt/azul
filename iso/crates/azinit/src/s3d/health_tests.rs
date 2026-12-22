//! s3d reads the health init leaves for it and leaves its requests where init looks.

use std::path::Path;

use azlin_proto::disklife::health::{DiskHealth, Protocol, TestKind, HEALTH_MAX_BYTES};
use azlin_proto::inventory::SmartSummary;

use super::super::platform::Platform;
use super::*;

fn reading(label: &str) -> DiskHealth {
    DiskHealth {
        label: label.into(),
        dev: "sdc".into(),
        at: 1_800_000_000,
        protocol: Protocol::Ata,
        smart: SmartSummary {
            readable: true,
            passed: Some(true),
            reallocated: Some(1),
            pending: Some(2),
            uncorrectable: Some(0),
            offline_uncorrectable: Some(0),
            command_timeouts: Some(0),
            crc_errors: Some(3),
            temp_c: Some(36),
            power_on_hours: Some(12_000),
        },
        ..DiskHealth::default()
    }
}

#[test]
fn every_request_has_a_file_name_that_parses_back() {
    let all = [
        HealthRequest::ReadNow {
            label: "azlin-data3".into(),
        },
        HealthRequest::SelfTest {
            label: "azlin-data3".into(),
            kind: Some(TestKind::Short),
        },
        HealthRequest::SelfTest {
            label: "azlin-data3".into(),
            kind: Some(TestKind::Long),
        },
        HealthRequest::SelfTest {
            label: "azlin-data3".into(),
            kind: None,
        },
    ];
    let names: Vec<String> = all.iter().map(|r| r.file_name()).collect();
    assert_eq!(
        names,
        vec![
            "health-azlin-data3",
            "selftest-short-azlin-data3",
            "selftest-long-azlin-data3",
            "selftest-abort-azlin-data3"
        ]
    );
    for r in &all {
        assert_eq!(HealthRequest::parse(&r.file_name()).as_ref(), Some(r));
        assert!(is_health_request(&r.file_name()));
        assert_eq!(r.label(), "azlin-data3");
    }
}

#[test]
fn inits_mount_requests_are_not_health_requests() {
    for name in [
        "rescan",
        "umount-azlin-data1",
        "selftest-bogus-azlin-data1",
        "selftest-long-",
        "health-",
        "",
    ] {
        assert_eq!(HealthRequest::parse(name), None, "{name:?}");
        assert!(!is_health_request(name));
    }
}

#[test]
fn the_reading_of_a_data_directory_is_inits_file_named_after_its_label() {
    let health = tempfile::tempdir().unwrap();
    let req = tempfile::tempdir().unwrap();
    let files = HealthFiles::at(health.path(), req.path());
    let data = Path::new("/data/azlin-data3");
    assert_eq!(files.read(data), Read::Absent, "init has not read it yet");
    let r = reading("azlin-data3");
    std::fs::write(
        health.path().join("azlin-data3.json"),
        serde_json::to_vec(&r).unwrap(),
    )
    .unwrap();
    assert_eq!(files.read(data), Read::Found(r));
    std::fs::write(health.path().join("azlin-data3.json"), b"{broken").unwrap();
    assert!(
        files.read(data).is_failed(),
        "K5-9: a broken reading is no reading"
    );
    std::fs::write(
        health.path().join("azlin-data3.json"),
        vec![b' '; HEALTH_MAX_BYTES.to_usize() + 1],
    )
    .unwrap();
    assert!(
        files.read(data).is_failed(),
        "an oversized file is not parsed"
    );
}

#[test]
fn a_request_is_a_file_in_inits_directory_and_process_mode_has_none() {
    let health = tempfile::tempdir().unwrap();
    let req = tempfile::tempdir().unwrap();
    let files = HealthFiles::at(health.path(), req.path());
    let r = HealthRequest::SelfTest {
        label: "azlin-data3".into(),
        kind: Some(TestKind::Long),
    };
    files.request(&r).unwrap();
    assert!(req.path().join("selftest-long-azlin-data3").exists());
    assert!(HealthFiles::process().request(&r).is_err());
}

#[test]
fn a_process_mode_directory_reads_its_fake_reading() {
    let dir = tempfile::tempdir().unwrap();
    let files = HealthFiles::process();
    assert_eq!(files.read(dir.path()), Read::Absent);
    let r = reading("whatever");
    std::fs::write(dir.path().join(FAKE_FILE), serde_json::to_vec(&r).unwrap()).unwrap();
    let got = files.read(dir.path()).required("the fake").unwrap();
    assert_eq!(got.smart, r.smart);
    assert_eq!(
        got.label,
        dir.path().file_name().unwrap().to_string_lossy(),
        "the label is the directory's name"
    );
}

#[test]
fn the_hourly_row_takes_its_values_from_the_reading() {
    let s = to_smart(Some(&reading("azlin-data3")));
    assert!(s.healthy);
    assert_eq!(s.reallocated, Some(1));
    assert_eq!(s.pending, Some(2));
    assert_eq!(s.temp_c, Some(36));
    assert_eq!(s.power_on_hours, Some(12_000));
    assert_eq!(s.io_errors, Some(3));
    let mut failed = reading("azlin-data3");
    failed.smart.passed = Some(false);
    assert!(!to_smart(Some(&failed)).healthy);
    let mut predicts = reading("azlin-data3");
    predicts.predicts_failure = true;
    assert!(!to_smart(Some(&predicts)).healthy);
    let none = to_smart(None);
    assert!(none.healthy);
    assert_eq!(none.pending, None);
}

/// K5 (TESTREVIEW27 health_tests.rs:138): the hourly `disk_health` row of a disk whose reading
/// exists but does not read is not healthy. Before the fix it went down the "no reading" path
/// (`to_smart(None)`, healthy) and the row said "healthy" for a disk nobody could read. No reading
/// yet still says nothing against the disk.
#[test]
fn a_reading_that_failed_is_not_reported_healthy() {
    use crate::s3d::repair::smart_of;
    let health = tempfile::tempdir().unwrap();
    let req = tempfile::tempdir().unwrap();
    let files = HealthFiles::at(health.path(), req.path());
    let data = Path::new("/data/azlin-data3");
    assert!(
        smart_of(files.read(data)).healthy,
        "setup: no reading yet is no word against the disk"
    );
    std::fs::write(health.path().join("azlin-data3.json"), b"{broken").unwrap();
    let read = files.read(data);
    assert!(
        read.is_failed(),
        "setup: the broken file fails (the fault fired)"
    );
    let s = smart_of(read);
    assert!(
        !s.healthy,
        "K5: a reading that did not read is reported healthy"
    );
    assert_eq!(s.pending, None, "and with no counters");
}

/// A local VM's data disks are a hypervisor's virtual disks: no firmware answers SMART, and no
/// model is on the enterprise list. node.toml's `[dev] virtual_disks` has s3d judge them the way
/// it judges process mode's directories (admitted as they are, burned in without self-tests, a
/// fake reading where a test leaves one), though it runs under init. A server's disks are read
/// from init's readings.
#[test]
fn a_local_vm_s_virtual_disks_are_judged_as_process_mode_directories() {
    assert!(HealthFiles::choose(Platform::of(true, true)).process_mode());
    assert!(!HealthFiles::choose(Platform::of(true, false)).process_mode());
    assert!(HealthFiles::choose(Platform::of(false, false)).process_mode());
}

/// init answers a rescan with the blank list carrying the request's token; a list from boot or
/// from a format carries none, and one written before lists had tokens reads as carrying none.
#[test]
fn the_blank_list_names_the_rescan_it_answers() {
    let l = BlankList {
        at: 1,
        disks: vec!["sdm".into()],
        rescan: "1800000000-3".into(),
    };
    let back: BlankList = serde_json::from_slice(&serde_json::to_vec(&l).unwrap()).unwrap();
    assert_eq!(back, l);
    let old: BlankList = serde_json::from_str(r#"{"at": 1, "disks": ["sdm"]}"#).unwrap();
    assert_eq!(old.rescan, "");
}

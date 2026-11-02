//! The burn-in: its progress, its pattern, its verdict, when it may start, and the marker that
//! lets the node store shards on a disk.

use crate::disklife::burnin::*;
use crate::disklife::health::TestOutcome;
use crate::inventory::{BurnInRecord, BurnInResult, SmartSummary, Verdict};
use crate::keys::Seed;
use crate::placement::DiskState;

#[test]
fn the_phases_share_the_whole_run_and_progress_adds_up() {
    let sum: u32 = Phase::ALL.iter().map(|p| p.share_permille()).sum();
    assert_eq!(sum, 1000);
    assert!(
        Phase::Write.share_permille() >= 300 && Phase::LongTest.share_permille() >= 300,
        "the passes and the long test are the days"
    );
    let mut p = Progress::start("br_1", "tag", "azlin-data3", 16_000_000_000_000, 100);
    assert_eq!(p.total_permille(), 0);
    p.phase = Phase::Write;
    p.phase_permille = 500;
    let before = Phase::Prepare.share_permille() + Phase::ShortTest.share_permille();
    assert_eq!(
        p.total_permille(),
        before + Phase::Write.share_permille() / 2
    );
    p.phase_permille = 5000;
    assert!(p.total_permille() <= 1000, "a phase past 1000 is capped");
    p.phase = Phase::Done;
    p.phase_permille = 0;
    assert_eq!(p.total_permille(), 1000);
}

#[test]
fn every_sector_of_the_pattern_names_its_place_and_the_run() {
    let seed = seed_of("br_one");
    assert_eq!(seed, seed_of("br_one"));
    assert_ne!(seed, seed_of("br_two"));
    let mut buf = vec![0u8; 3 * PATTERN_SECTOR];
    fill(seed, 8192, &mut buf);
    assert_eq!(&buf[0..8], &8192u64.to_le_bytes());
    assert_eq!(&buf[8..16], &seed.to_le_bytes());
    assert_eq!(
        &buf[PATTERN_SECTOR..PATTERN_SECTOR + 8],
        &(8192u64 + 4096).to_le_bytes()
    );
    assert_ne!(
        &buf[16..PATTERN_SECTOR],
        &buf[PATTERN_SECTOR + 16..2 * PATTERN_SECTOR],
        "each sector's stream is its own"
    );
    assert!(buf[16..].iter().any(|b| *b != 0));
    assert_eq!(compare(seed, 8192, &buf), Compare::default());
}

#[test]
fn a_compare_finds_a_flipped_byte_a_wrapped_disk_and_another_run() {
    let seed = seed_of("br_one");
    let mut buf = vec![0u8; 3 * PATTERN_SECTOR];
    fill(seed, 8192, &mut buf);
    let mut flipped = buf.clone();
    flipped[PATTERN_SECTOR + 1000] ^= 0x01;
    assert_eq!(
        compare(seed, 8192, &flipped),
        Compare {
            bad_sectors: 1,
            first_bad: Some(8192 + 4096)
        }
    );
    // a fake 16 TB disk answers a read at 1 TiB with what it stored at the start
    let wrapped = compare(seed, 1 << 40, &buf);
    assert_eq!(wrapped.bad_sectors, 3);
    assert_eq!(wrapped.first_bad, Some(1 << 40));
    assert_eq!(compare(seed_of("br_two"), 8192, &buf).bad_sectors, 3);
    // a buffer that ends inside a sector
    let mut part = vec![0u8; PATTERN_SECTOR + 100];
    fill(seed, 0, &mut part);
    assert_eq!(compare(seed, 0, &part).bad_sectors, 0);
    assert_eq!(
        &part[PATTERN_SECTOR..PATTERN_SECTOR + 8],
        &4096u64.to_le_bytes()
    );
}

fn clean() -> SmartSummary {
    SmartSummary {
        readable: true,
        passed: Some(true),
        reallocated: Some(0),
        pending: Some(0),
        uncorrectable: Some(0),
        offline_uncorrectable: Some(0),
        command_timeouts: Some(0),
        crc_errors: Some(0),
        temp_c: Some(35),
        power_on_hours: Some(30_000),
    }
}

/// A 16 TB disk that passed everything.
fn good() -> Facts {
    let disk = 16_000_000_000_000u64;
    Facts {
        smart_before: clean(),
        smart_after: clean(),
        short_test: Some(TestOutcome::Passed),
        long_test: Some(TestOutcome::Passed),
        tests_skipped: false,
        disk_bytes: disk,
        target: disk / 1000 * 995,
        written: disk / 1000 * 995,
        verified: disk / 1000 * 995,
        mismatches: 0,
        write_errors: 0,
        read_errors: 0,
        slow_reads: 2,
        write_mbps: Some(240),
        read_mbps: Some(250),
        siblings_write_mbps: Some(245),
        siblings_read_mbps: Some(252),
        process_mode: false,
    }
}

fn fails_with(f: &Facts, words: &str) {
    match judge(f) {
        Err(why) => assert!(why.contains(words), "{why:?} does not say {words:?}"),
        Ok(()) => panic!("passed, but should fail with {words:?}"),
    }
}

#[test]
fn a_disk_that_did_everything_right_passes() {
    assert_eq!(judge(&good()), Ok(()));
}

#[test]
fn smart_counters_that_grew_during_the_run_fail_it() {
    let mut f = good();
    f.smart_after.pending = Some(3);
    fails_with(&f, "197");
    let mut f = good();
    f.smart_after.reallocated = Some(1);
    fails_with(&f, "reallocated");
    let mut f = good();
    f.smart_after.offline_uncorrectable = Some(2);
    fails_with(&f, "198");
    let mut f = good();
    f.smart_after.uncorrectable = Some(1);
    fails_with(&f, "187");
    let mut f = good();
    f.smart_after.passed = Some(false);
    fails_with(&f, "health");
    let mut f = good();
    f.smart_after = SmartSummary::default();
    fails_with(&f, "SMART could not be read");
    // a counter that did not grow is fine, even if it is not zero
    let mut f = good();
    f.smart_before.reallocated = Some(4);
    f.smart_after.reallocated = Some(4);
    assert_eq!(judge(&f), Ok(()));
}

#[test]
fn the_passes_must_cover_the_disk_and_read_back_what_they_wrote() {
    let mut f = good();
    f.mismatches = 2;
    fails_with(&f, "read back other bytes");
    let mut f = good();
    f.write_errors = 1;
    fails_with(&f, "write");
    let mut f = good();
    f.read_errors = 1;
    fails_with(&f, "read");
    let mut f = good();
    f.verified = f.written / 2;
    fails_with(&f, "verified only");
    let mut f = good();
    f.written = f.disk_bytes / 100 * 97;
    f.verified = f.written;
    fails_with(&f, "covered only");
}

#[test]
fn more_than_a_handful_of_slow_reads_fail_the_run() {
    let mut f = good();
    f.slow_reads = MAX_SLOW_READS;
    assert_eq!(judge(&f), Ok(()));
    f.slow_reads = MAX_SLOW_READS + 1;
    fails_with(&f, "slower than 1 s");
}

#[test]
fn both_self_tests_must_pass_unless_they_cannot_run() {
    let mut f = good();
    f.long_test = Some(TestOutcome::Failed);
    fails_with(&f, "long self-test");
    let mut f = good();
    f.short_test = Some(TestOutcome::Aborted);
    fails_with(&f, "short self-test");
    let mut f = good();
    f.long_test = None;
    fails_with(&f, "long self-test");
    let mut f = good();
    f.short_test = None;
    f.long_test = None;
    f.tests_skipped = true;
    f.process_mode = true;
    assert_eq!(judge(&f), Ok(()));
}

#[test]
fn a_disk_much_slower_than_its_siblings_fails() {
    let mut f = good();
    f.write_mbps = Some(80);
    fails_with(&f, "much slower");
    let mut f = good();
    f.read_mbps = Some(100);
    fails_with(&f, "much slower");
    let mut f = good();
    f.write_mbps = Some(130);
    assert_eq!(judge(&f), Ok(()), "53 % of the median is slow, not suspect");
    let mut f = good();
    f.write_mbps = Some(10);
    f.siblings_write_mbps = None;
    assert_eq!(
        judge(&f),
        Ok(()),
        "without siblings there is nothing to compare"
    );
}

#[test]
fn every_reason_is_named() {
    let mut f = good();
    f.smart_after.pending = Some(1);
    f.mismatches = 1;
    let why = judge(&f).unwrap_err();
    assert!(why.contains("197") && why.contains("read back"), "{why}");
}

#[test]
fn a_process_mode_directory_is_judged_without_coverage_or_smart() {
    let mut f = good();
    f.process_mode = true;
    f.tests_skipped = true;
    f.short_test = None;
    f.long_test = None;
    f.smart_before = SmartSummary::default();
    f.smart_after = SmartSummary::default();
    f.disk_bytes = 1 << 40;
    f.target = 64 << 20;
    f.written = 64 << 20;
    f.verified = 64 << 20;
    assert_eq!(judge(&f), Ok(()));
    f.mismatches = 1;
    fails_with(&f, "read back");
}

/// Process mode's directories (and a local VM's virtual disks) share one device of the host:
/// how fast one of them reads or writes against the others is the host's scheduling, not a
/// disk's media. Twelve passes at once on a shared runner failed burn-ins at 41 MB/s against a
/// median of 91 MB/s, so stage 0 never came up there. A real disk is still compared.
#[test]
fn a_process_mode_directory_is_not_judged_against_its_siblings_speed() {
    let mut f = good();
    f.process_mode = true;
    f.tests_skipped = true;
    f.read_mbps = Some(41);
    f.siblings_read_mbps = Some(91);
    f.write_mbps = Some(10);
    assert_eq!(judge(&f), Ok(()));
    f.process_mode = false;
    f.tests_skipped = false;
    fails_with(&f, "much slower");
}

#[test]
fn the_median_needs_two_rates() {
    assert_eq!(median(&[]), None);
    assert_eq!(median(&[200]), None);
    assert_eq!(median(&[100, 200]), Some(150));
    assert_eq!(median(&[300, 100, 200]), Some(200));
}

fn start() -> StartFacts {
    StartFacts {
        map_state: Some(DiskState::New),
        live: 0,
        confirmed: true,
        running: false,
        admission: Verdict::Admit { weight_milli: 800 },
    }
}

#[test]
fn a_burn_in_starts_only_on_an_empty_unused_admitted_disk_with_the_wipe_confirmed() {
    for state in [
        None,
        Some(DiskState::New),
        Some(DiskState::BurnIn),
        Some(DiskState::Out),
    ] {
        let f = StartFacts {
            map_state: state,
            ..start()
        };
        assert_eq!(may_start(&f), Ok(()), "{state:?}");
    }
    for state in [DiskState::In, DiskState::Draining] {
        let f = StartFacts {
            map_state: Some(state),
            ..start()
        };
        assert_eq!(may_start(&f), Err(StartRefusal::InUse { state }));
    }
    let f = StartFacts {
        live: 3,
        map_state: Some(DiskState::Out),
        ..start()
    };
    assert_eq!(may_start(&f), Err(StartRefusal::NotEmpty { live: 3 }));
    let f = StartFacts {
        confirmed: false,
        ..start()
    };
    assert_eq!(may_start(&f), Err(StartRefusal::NotConfirmed));
    let f = StartFacts {
        admission: Verdict::Refuse {
            why: "sdc is a known SMR model".into(),
        },
        ..start()
    };
    assert!(matches!(
        may_start(&f),
        Err(StartRefusal::NotAdmitted { .. })
    ));
    let f = StartFacts {
        running: true,
        confirmed: false,
        ..start()
    };
    assert_eq!(
        may_start(&f),
        Err(StartRefusal::Running),
        "a run in progress comes first"
    );
}

fn record(seed: &Seed, result: BurnInResult) -> BurnInRecord {
    BurnInRecord {
        serial: "ZL2ABC12".into(),
        tag: crate::inventory::disk_tag(seed, "ZL2ABC12"),
        model: "WDC WUH721816ALE6L4".into(),
        capacity_bytes: 16_000_000_000_000,
        node_id: 7,
        run_id: "br_one".into(),
        started_at: 1000,
        finished_at: 300_000,
        result,
        smart_before: clean(),
        smart_after: clean(),
        reason: String::new(),
    }
}

#[test]
fn the_marker_of_a_passed_run_lets_this_node_write_to_this_disk_only() {
    let seed = Seed([7; 32]);
    let pk = seed.public_keys().0;
    let r = record(&seed, BurnInResult::Passed);
    let tag = r.tag.clone();
    let m = Marker::new(r.clone(), &seed);
    assert_eq!(m.check(7, &tag, &pk), Ok(()));
    assert!(m.check(8, &tag, &pk).is_err(), "another node's run");
    assert!(m.check(7, "0123456789abcdef", &pk).is_err(), "another disk");
    let other = Seed([8; 32]);
    assert!(
        m.check(7, &tag, &other.public_keys().0).is_err(),
        "another key"
    );
    let mut forged = m.clone();
    forged.record.capacity_bytes = 20_000_000_000_000;
    assert!(forged.check(7, &tag, &pk).is_err(), "a changed field");
    let failed = Marker::new(record(&seed, BurnInResult::Failed), &seed);
    assert!(failed.check(7, &tag, &pk).is_err(), "a failed run");
    let signed_elsewhere = Marker::new(r, &other);
    assert!(signed_elsewhere.check(7, &tag, &pk).is_err());
}

#[test]
fn a_marker_file_round_trips_and_garbage_or_huge_files_are_refused() {
    let seed = Seed([7; 32]);
    let m = Marker::new(record(&seed, BurnInResult::Passed), &seed);
    let bytes = serde_json::to_vec(&m).unwrap();
    assert_eq!(Marker::parse(&bytes), Ok(m));
    assert!(Marker::parse(b"{not json").is_err());
    assert!(Marker::parse(&vec![b' '; MARKER_MAX_BYTES.to_usize() + 1]).is_err());
}

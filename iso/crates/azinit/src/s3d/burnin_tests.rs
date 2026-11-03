//! A burn-in writes the disk's free space, reads every byte back, runs the self-tests through
//! init, compares SMART, and leaves a signed record and (when it passed) the marker.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::disklife::burnin::{Phase, MARKER_FILE};
use azlin_proto::disklife::health::{DiskHealth, Protocol, SelfTests, TestEntry, TestOutcome};
use azlin_proto::inventory::{BurnInResult, SmartSummary};
use azlin_proto::keys::Seed;

use super::*;
use crate::s3d::health::{HealthFiles, HealthRequest};
use crate::s3d::store::faults::{DiskFault, Faults};
use azlin_proto::units::Millis;

const NODE: u64 = 7;

fn seed() -> Seed {
    Seed([7; 32])
}

/// Small files and few bytes: a directory on the test machine stands in for a 16 TB disk.
fn small() -> Config {
    Config {
        file_bytes: 2 << 20,
        io_bytes: 256 << 10,
        reserve_min: 0,
        reserve_permille: 0,
        max_bytes: Some(8 << 20),
        direct: false,
        poll: Duration::from_millis(20),
        reading_wait: Duration::from_secs(5),
        short_max: Duration::from_secs(2),
        long_max: Duration::from_secs(2),
        halt_after: None,
    }
}

fn disk(dir: &Path, label: &str) -> BurnInDisk {
    BurnInDisk {
        label: label.into(),
        dir: dir.to_path_buf(),
        serial: format!("SER-{label}"),
        tag: azlin_proto::inventory::disk_tag(&seed(), &format!("SER-{label}")),
        model: "WDC WUH721816ALE6L4".into(),
        capacity_bytes: 16_000_000_000_000,
    }
}

fn process(cfg: Config) -> (Arc<BurnIns>, Arc<Faults>) {
    let faults = Arc::new(Faults::default());
    let b = BurnIns::new(NODE, seed(), HealthFiles::process(), faults.clone(), cfg);
    (b, faults)
}

fn finish(b: &BurnIns, label: &str) -> azlin_proto::disklife::burnin::Progress {
    b.wait(label, Duration::from_secs(60))
        .expect("the run finishes within a minute")
}

#[test]
fn a_clean_run_passes_and_leaves_the_marker_and_the_signed_record() {
    let tmp = tempfile::tempdir().unwrap();
    let (b, _) = process(small());
    let d = disk(tmp.path(), "d0");
    let run_id = b.start(d.clone()).unwrap();
    assert!(run_id.starts_with("br_"));
    let p = finish(&b, "d0");
    assert_eq!(p.result, Some(BurnInResult::Passed), "{}", p.reason);
    assert_eq!(p.phase, Phase::Done);
    assert_eq!(p.total_permille(), 1000);
    assert_eq!(p.written, 8 << 20);
    assert_eq!(p.verified, p.written);
    assert_eq!(p.mismatches, 0);
    assert!(p.tests_skipped, "a directory has no self-tests");
    assert!(p.write_mbps.is_some() && p.read_mbps.is_some());
    let pk = seed().public_keys().0;
    let marker = read_marker(tmp.path()).unwrap().unwrap();
    assert_eq!(marker.check(NODE, &d.tag, &pk), Ok(()));
    assert_eq!(marker.record.serial, d.serial);
    assert_eq!(marker.record.run_id, run_id);
    let pending = pending_records(tmp.path());
    assert_eq!(pending.len(), 1, "the record waits for Turso");
    assert_eq!(pending[0].1.record.result, BurnInResult::Passed);
    assert!(pending[0].1.record.verifies(&pk, &pending[0].1.sig));
    let left: Vec<PathBuf> = std::fs::read_dir(tmp.path().join(BURNIN_DIR))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "dat"))
        .collect();
    assert!(left.is_empty(), "the pattern files are gone: {left:?}");
}

#[test]
fn a_flipped_bit_on_the_way_back_fails_the_run_and_leaves_no_marker() {
    let tmp = tempfile::tempdir().unwrap();
    let (b, faults) = process(small());
    faults.set(
        "d0",
        DiskFault {
            bitflip_reads: 1,
            ..DiskFault::default()
        },
    );
    b.start(disk(tmp.path(), "d0")).unwrap();
    let p = finish(&b, "d0");
    assert_eq!(p.result, Some(BurnInResult::Failed));
    assert_eq!(p.mismatches, 1);
    assert!(p.reason.contains("read back"), "{}", p.reason);
    assert_eq!(read_marker(tmp.path()), Ok(None));
    assert_eq!(
        pending_records(tmp.path()).len(),
        1,
        "a failed run is recorded too"
    );
}

#[test]
fn failing_reads_and_writes_fail_the_run() {
    for fault in [
        DiskFault {
            fail_reads: true,
            ..DiskFault::default()
        },
        DiskFault {
            fail_writes: true,
            ..DiskFault::default()
        },
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (b, faults) = process(small());
        faults.set("d0", fault.clone());
        b.start(disk(tmp.path(), "d0")).unwrap();
        let p = finish(&b, "d0");
        assert_eq!(p.result, Some(BurnInResult::Failed), "{fault:?}");
        assert!(p.read_errors + p.write_errors > 0);
        assert_eq!(read_marker(tmp.path()), Ok(None));
    }
}

#[test]
fn a_disk_with_a_run_going_on_takes_no_second_one() {
    let tmp = tempfile::tempdir().unwrap();
    let (b, faults) = process(small());
    faults.set(
        "d0",
        DiskFault {
            slow_io_ms: Some(Millis::new(30)),
            ..DiskFault::default()
        },
    );
    b.start(disk(tmp.path(), "d0")).unwrap();
    assert!(b.running("d0"));
    assert!(b.start(disk(tmp.path(), "d0")).is_err());
    assert!(b.abort("d0"));
    let p = finish(&b, "d0");
    assert_eq!(p.result, Some(BurnInResult::Aborted));
    assert_eq!(read_marker(tmp.path()), Ok(None));
    assert_eq!(
        pending_records(tmp.path()).len(),
        1,
        "an aborted run is recorded"
    );
    assert!(!b.running("d0"));
}

#[test]
fn a_new_run_removes_the_marker_of_the_old_one_first() {
    let tmp = tempfile::tempdir().unwrap();
    let (b, faults) = process(small());
    b.start(disk(tmp.path(), "d0")).unwrap();
    assert_eq!(finish(&b, "d0").result, Some(BurnInResult::Passed));
    assert!(tmp.path().join(MARKER_FILE).exists());
    faults.set(
        "d0",
        DiskFault {
            bitflip_reads: 1,
            ..DiskFault::default()
        },
    );
    b.start(disk(tmp.path(), "d0")).unwrap();
    assert_eq!(finish(&b, "d0").result, Some(BurnInResult::Failed));
    assert_eq!(
        read_marker(tmp.path()),
        Ok(None),
        "a disk whose re-run failed takes no shards"
    );
}

#[test]
fn a_run_cut_off_by_a_restart_resumes_where_it_was() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = Config {
        halt_after: Some(Phase::Write),
        ..small()
    };
    let (b, _) = process(cfg);
    b.start(disk(tmp.path(), "d0")).unwrap();
    let cut = finish(&b, "d0");
    assert_eq!(cut.result, None, "it stopped as if s3d died");
    assert_eq!(cut.phase, Phase::Read);
    assert_eq!(cut.written, 8 << 20);
    // a new s3d finds the state on the disk and goes on with the read pass
    let (b2, _) = process(small());
    let resumed = b2.resume(disk(tmp.path(), "d0"));
    assert_eq!(resumed.as_deref(), Some(cut.run_id.as_str()));
    let p = finish(&b2, "d0");
    assert_eq!(p.result, Some(BurnInResult::Passed), "{}", p.reason);
    assert_eq!(p.run_id, cut.run_id);
    assert_eq!(p.verified, 8 << 20);
    // nothing to resume once it finished
    let (b3, _) = process(small());
    assert_eq!(b3.resume(disk(tmp.path(), "d0")), None);
}

#[test]
fn the_siblings_rates_are_the_median_of_finished_runs_of_the_same_model() {
    let (b, _) = process(small());
    let dirs: Vec<tempfile::TempDir> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    for (i, d) in dirs.iter().enumerate() {
        let label = format!("d{i}");
        b.start(disk(d.path(), &label)).unwrap();
        finish(&b, &label);
    }
    let (w, r) = b.sibling_rates("WDC WUH721816ALE6L4", "d9");
    assert!(w.is_some() && r.is_some());
    assert_eq!(b.sibling_rates("ST16000NM001G", "d9"), (None, None));
    assert_eq!(b.all().len(), 3);
}

/// init as the burn-in sees it: it answers health and self-test requests from the request
/// directory and writes readings. Reading `n` (from 0) reports `pending(n)` pending sectors.
struct FakeInit {
    stop: Arc<AtomicBool>,
    reads: Arc<AtomicU64>,
    requests: Arc<std::sync::Mutex<Vec<String>>>,
}

impl FakeInit {
    fn start(
        health: PathBuf,
        req: PathBuf,
        label: &str,
        pending: fn(u64) -> u64,
        run_tests: bool,
    ) -> FakeInit {
        let stop = Arc::new(AtomicBool::new(false));
        let reads = Arc::new(AtomicU64::new(0));
        let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (s, n, seen, label) = (
            stop.clone(),
            reads.clone(),
            requests.clone(),
            label.to_string(),
        );
        std::thread::spawn(move || {
            let mut log: Vec<TestEntry> = Vec::new();
            let mut hours = 1000u32;
            while !s.load(Ordering::Relaxed) {
                for e in std::fs::read_dir(&req).unwrap().flatten() {
                    let name = e.file_name().to_string_lossy().to_string();
                    // a request still being written is not one yet, as for the real init
                    if crate::util::durable::is_staging(&name) {
                        continue;
                    }
                    let _ = std::fs::remove_file(e.path());
                    seen.lock().unwrap().push(name.clone());
                    let Some(r) = HealthRequest::parse(&name) else {
                        continue;
                    };
                    if let (
                        HealthRequest::SelfTest {
                            kind: Some(kind), ..
                        },
                        true,
                    ) = (r, run_tests)
                    {
                        hours += 1;
                        log.insert(
                            0,
                            TestEntry {
                                kind: Some(kind),
                                outcome: TestOutcome::Passed,
                                power_on_hours: hours,
                                failing_lba: None,
                            },
                        );
                    }
                    let i = n.fetch_add(1, Ordering::Relaxed);
                    let h = DiskHealth {
                        label: label.clone(),
                        dev: "sdc".into(),
                        at: crate::util::now(),
                        protocol: Protocol::Ata,
                        smart: SmartSummary {
                            readable: true,
                            passed: Some(true),
                            reallocated: Some(0),
                            pending: Some(pending(i)),
                            uncorrectable: Some(0),
                            offline_uncorrectable: Some(0),
                            command_timeouts: Some(0),
                            crc_errors: Some(0),
                            temp_c: Some(35),
                            power_on_hours: Some(u64::from(hours)),
                        },
                        tests: SelfTests {
                            running: false,
                            remaining_pct: None,
                            log: log.clone(),
                        },
                        ..DiskHealth::default()
                    };
                    std::fs::write(
                        health.join(format!("{label}.json")),
                        serde_json::to_vec(&h).unwrap(),
                    )
                    .unwrap();
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        FakeInit {
            stop,
            reads,
            requests,
        }
    }
}

impl Drop for FakeInit {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// A data disk under a fake init, sized like the pass, so the pass covers all of it.
fn under_init(
    pending: fn(u64) -> u64,
    run_tests: bool,
) -> (tempfile::TempDir, Arc<BurnIns>, FakeInit, BurnInDisk) {
    let root = tempfile::tempdir().unwrap();
    let (health, req, data) = (
        root.path().join("health"),
        root.path().join("req"),
        root.path().join("azlin-data3"),
    );
    for d in [&health, &req, &data] {
        std::fs::create_dir_all(d).unwrap();
    }
    let init = FakeInit::start(
        health.clone(),
        req.clone(),
        "azlin-data3",
        pending,
        run_tests,
    );
    let b = BurnIns::new(
        NODE,
        seed(),
        HealthFiles::at(&health, &req),
        Arc::new(Faults::default()),
        small(),
    );
    let d = BurnInDisk {
        capacity_bytes: 8 << 20,
        ..disk(&data, "azlin-data3")
    };
    (root, b, init, d)
}

#[test]
fn on_a_real_disk_both_self_tests_run_through_init_and_smart_is_read_before_and_after() {
    let (_root, b, init, d) = under_init(|_| 0, true);
    b.start(d).unwrap();
    let p = finish(&b, "azlin-data3");
    assert_eq!(p.result, Some(BurnInResult::Passed), "{}", p.reason);
    assert!(!p.tests_skipped);
    assert_eq!(p.short_test, Some(TestOutcome::Passed));
    assert_eq!(p.long_test, Some(TestOutcome::Passed));
    assert!(p.smart_before.is_some() && p.smart_after.is_some());
    let asked = init.requests.lock().unwrap().clone();
    assert!(
        asked.contains(&"selftest-short-azlin-data3".to_string()),
        "{asked:?}"
    );
    assert!(
        asked.contains(&"selftest-long-azlin-data3".to_string()),
        "{asked:?}"
    );
    assert!(init.reads.load(Ordering::Relaxed) >= 4);
}

#[test]
fn pending_sectors_that_appear_during_the_run_fail_it() {
    // the first reading (before) says 0, every later one 3
    let (_root, b, _init, d) = under_init(|n| if n == 0 { 0 } else { 3 }, true);
    let dir = d.dir.clone();
    b.start(d).unwrap();
    let p = finish(&b, "azlin-data3");
    assert_eq!(p.result, Some(BurnInResult::Failed));
    assert!(p.reason.contains("197"), "{}", p.reason);
    assert_eq!(read_marker(&dir), Ok(None));
}

#[test]
fn a_self_test_that_never_runs_fails_the_run() {
    let (_root, b, _init, d) = under_init(|_| 0, false);
    b.start(d).unwrap();
    let p = finish(&b, "azlin-data3");
    assert_eq!(p.result, Some(BurnInResult::Failed));
    assert!(p.reason.contains("self-test"), "{}", p.reason);
}

#[test]
fn a_disk_init_never_reads_fails_before_anything_is_written() {
    let root = tempfile::tempdir().unwrap();
    let (health, req, data) = (
        root.path().join("health"),
        root.path().join("req"),
        root.path().join("azlin-data3"),
    );
    for d in [&health, &req, &data] {
        std::fs::create_dir_all(d).unwrap();
    }
    // nobody answers: no reading, no self-test
    let cfg = Config {
        reading_wait: Duration::from_millis(200),
        ..small()
    };
    let b = BurnIns::new(
        NODE,
        seed(),
        HealthFiles::at(&health, &req),
        Arc::new(Faults::default()),
        cfg,
    );
    b.start(disk(&data, "azlin-data3")).unwrap();
    let p = finish(&b, "azlin-data3");
    assert_eq!(p.result, Some(BurnInResult::Failed));
    assert!(p.reason.contains("SMART"), "{}", p.reason);
    assert_eq!(p.written, 0, "a disk nobody can read is not written");
}

/// A node judged in process mode (directories, a local VM's virtual disks) writes the small
/// pass; a server's disks get the image's, which fills each disk's free space.
#[test]
fn process_mode_writes_the_small_pass_and_a_server_the_whole_disk() {
    assert_eq!(config_for(true), Config::process());
    assert_eq!(config_for(false).max_bytes, None);
}

/// The write pass leaves the node's reserve free: on the first data disk of a server without a
/// metadata SSD, meta.db and raft.db grow into it while the pattern files fill the rest. Every
/// other burn-in test runs with no reserve at all, so this half was never run.
#[test]
fn the_write_pass_leaves_the_reserve_free() {
    const GIB: u64 = 1 << 30;
    let cfg = Config {
        reserve_min: GIB,
        reserve_permille: 5,
        max_bytes: None,
        ..small()
    };
    // a 16 TB disk with 100 GiB free: 5 per mille of it (80 GB) is more than the 1 GiB minimum
    let total = 16_000_000_000_000u64;
    let avail = 100 * GIB;
    let reserve = (total / 1000 * 5).max(GIB);
    let want = (avail - reserve) / ALIGN as u64 * ALIGN as u64;
    assert_eq!(write_target(&cfg, avail, total), Some(want));
    assert!(
        want <= avail - reserve,
        "the pattern files take the reserve"
    );
    // a small disk: the minimum holds
    let small_total = 100 * GIB;
    assert_eq!(
        write_target(&cfg, 10 * GIB, small_total),
        Some((10 * GIB - GIB) / ALIGN as u64 * ALIGN as u64)
    );
    // nothing above the reserve: the run fails, it never writes into it
    assert_eq!(write_target(&cfg, reserve, total), None);
    assert_eq!(write_target(&cfg, reserve - 1, total), None);
    // max_bytes still caps it
    let capped = Config {
        max_bytes: Some(8 << 20),
        ..cfg.clone()
    };
    assert_eq!(write_target(&capped, avail, total), Some(8 << 20));
}

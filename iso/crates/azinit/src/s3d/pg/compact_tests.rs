//! Maintenance compaction on one server: the disk leaves, its live shards are rewritten in group
//! order and checked, the dead space goes, and it comes back; refused while a group is short;
//! an abort or a restart leaves nothing behind.

use std::time::Duration;

use super::*;
use crate::s3d::pg::tests::{chunk, chunks, put_on, read, skey, write, Chunk, Stage0};
use crate::s3d::store::faults::DiskFault;
use crate::s3d::store::shard::{flaky, volume};
use azlin_proto::pghealth::AwayMark;
use azlin_proto::shard::Held;

const NOW: i64 = 4_000_000_000;

async fn wait_end(s: &Stage0, disk: DiskId) -> CompactProgress {
    for _ in 0..1200 {
        if let Some(p) = s.engine.compaction(disk) {
            if !p.status.starts_with("running") && !p.status.starts_with("aborting") {
                return p;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the compaction did not end");
}

/// 60 chunks written, every other one deleted on all its homes: dead bytes on every disk.
async fn half_deleted(s: &Stage0) -> Vec<Chunk> {
    let cs = chunks(60);
    for c in &cs {
        write(s, c, &[]).await;
    }
    for c in cs.iter().step_by(2) {
        let p = s.placement(c.pg);
        for pos in 0..6u8 {
            s.store
                .delete(p.disks[pos as usize], &skey(c, pos))
                .await
                .unwrap();
        }
    }
    cs.into_iter().skip(1).step_by(2).collect()
}

/// The disk with the most sealed volumes.
async fn busiest(s: &Stage0) -> DiskId {
    let mut best = (0usize, 1u32);
    for d in 1..=12u32 {
        let n = s
            .store
            .volumes(d)
            .await
            .unwrap()
            .iter()
            .filter(|v| v.sealed)
            .count();
        if n > best.0 {
            best = (n, d);
        }
    }
    best.1
}

fn volume_of(path: &Path) -> u32 {
    let name = path.file_name().unwrap().to_string_lossy().to_string();
    u32::from_str_radix(&name[1..9], 16).unwrap()
}

#[tokio::test]
async fn a_compaction_rewrites_the_live_shards_in_group_order_and_brings_the_disk_back() {
    let s = Stage0::with_volume(64 * 1024);
    let live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    let before = s.store.volumes(disk).await.unwrap();
    let old: BTreeSet<u32> = before.iter().filter(|v| v.sealed).map(|v| v.id).collect();
    let newest = before.iter().map(|v| v.id).max().unwrap();
    assert!(
        before.iter().any(|v| v.sealed && v.dead > 0),
        "dead bytes to free"
    );
    let r = s.pass(NOW).await;
    assert!(r.tasks.is_empty(), "every group whole: {:?}", r.tasks);
    s.engine
        .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
        .unwrap();
    let end = wait_end(&s, disk).await;
    assert_eq!(end.status, "done");
    assert_eq!(end.permille, 1000);
    assert!(s.store.has_disk(disk), "back in service");
    let after = s.store.volumes(disk).await.unwrap();
    assert!(
        after.iter().all(|v| !old.contains(&v.id)),
        "the old volumes are gone"
    );
    // the volumes the compaction wrote hold live shards only; the volume that was being
    // written before it keeps its tombstones (dead from the start) until a later compaction
    assert!(after
        .iter()
        .filter(|v| v.sealed && v.id > newest)
        .all(|v| v.dead == 0));
    let mut moved: Vec<(u32, u32, u64)> = Vec::new();
    for c in &live {
        let p = s.placement(c.pg);
        for pos in 0..6u8 {
            if p.disks[pos as usize] != disk {
                continue;
            }
            let got = read(&s, disk, c, pos).await;
            assert_eq!(got.as_deref(), Some(&c.shards[pos as usize][..]));
            let (path, offset, _) = s.store.locate(disk, &skey(c, pos)).await.unwrap();
            let v = volume_of(&path);
            if v > newest {
                moved.push((c.pg, v, offset));
            }
        }
    }
    assert!(!moved.is_empty());
    moved.sort();
    let places: Vec<(u32, u64)> = moved.iter().map(|(_, v, o)| (*v, *o)).collect();
    let mut sorted = places.clone();
    sorted.sort();
    assert_eq!(places, sorted, "group order on the disk");
    let (dir, _) = s.store.paths(disk).unwrap();
    assert!(
        s.engine.scrub.get(disk, &dir).deep_done_at.is_some(),
        "every shard was checked: it counts as a deep scrub"
    );
    // TESTREVIEW27 (compact_tests.rs:67): the deleted chunks stay deleted once the compaction
    // dropped their tombstones: unreadable on every disk, and the next pass rebuilds none
    let dead: Vec<Chunk> = chunks(60).into_iter().step_by(2).collect();
    for c in &dead {
        let p = s.placement(c.pg);
        for pos in 0..6u8 {
            let d = p.disks[pos as usize];
            assert_eq!(
                read(&s, d, c, pos).await,
                None,
                "deleted chunk read back on disk {d}"
            );
        }
    }
    let report = s.pass(NOW).await;
    let rebuilt: u64 = report.healed.iter().map(|(_, h)| h.rebuilt).sum();
    assert_eq!(rebuilt, 0, "a deleted chunk is not rebuilt");
    for c in &dead {
        let p = s.placement(c.pg);
        for pos in 0..6u8 {
            assert_eq!(read(&s, p.disks[pos as usize], c, pos).await, None);
        }
    }
    let line = s
        .engine
        .health()
        .disks
        .into_iter()
        .find(|d| d.disk == disk)
        .unwrap();
    assert_eq!(line.condition, azlin_proto::pghealth::DiskCondition::In);
    assert_eq!(line.compaction.map(|c| c.status), Some("done".to_string()));
}

#[tokio::test]
async fn a_compaction_is_refused_while_a_group_is_short_of_a_shard_or_unsurveyed() {
    let s = Stage0::with_volume(64 * 1024);
    let c = chunk(1);
    write(&s, &c, &[2]).await;
    let disk = s.placement(c.pg).disks[0];
    let unsurveyed = s
        .engine
        .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
        .unwrap_err();
    assert!(unsurveyed.contains("no survey"), "{unsurveyed}");
    // paused, the pass surveys and repairs nothing: the group stays at 5 of 6
    s.engine.pause(NOW + 3600);
    s.pass(NOW).await;
    let short = s
        .engine
        .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
        .unwrap_err();
    assert!(short.contains("below 6 of 6"), "{short}");
    assert!(s.store.has_disk(disk), "nothing was taken out");
}

fn job(abort: bool) -> Arc<Job> {
    Arc::new(Job {
        started_at: NOW,
        bytes_total: AtomicU64::new(0),
        bytes_done: AtomicU64::new(0),
        abort: AtomicBool::new(abort),
        status: Mutex::new((Status::Running, None)),
        taken_out: AtomicU64::new(0),
        failed_checks: AtomicU64::new(0),
        over_cap: AtomicBool::new(false),
    })
}

fn file(stop_at: u32, window: Option<Window>) -> JobFile {
    JobFile {
        v: 1,
        started_at: NOW,
        status: Status::Running,
        stop_at,
        bytes_total: 0,
        bytes_done: 0,
        verified: 0,
        bad: 0,
        window,
        ended_at: None,
        why: None,
        abandoned: 0,
    }
}

/// TESTREVIEW27 (review27/pg.rs:268, compact.rs:870-881): a running job's watch aborts it when a
/// partner goes down in the committed liveness, whether the metadata group committed the disk,
/// its server (powered off: `Server`, never "out" at stage 1') or its datacenter. The watch
/// matched `Disk` only, so a partner server down left the job running with its groups at 3 of 6.
/// A subject that is no partner, or a partner that is up, leaves the job alone.
#[tokio::test(start_paused = true)]
async fn r25_a_compaction_aborts_when_a_partner_server_goes_down() {
    let down = Liveness::Down {
        since: NOW - 30,
        io_errors: false,
    };
    let partners = Partners {
        disks: [6u32, 9].into_iter().collect(),
        servers: [2u32, 3].into_iter().collect(),
        dcs: [2u32, 3].into_iter().collect(),
    };
    for subject in [Subject::Server(2), Subject::Dc(3), Subject::Disk(6)] {
        let s = Stage0::new();
        let disk: DiskId = 1;
        let j = job(false);
        s.engine
            .compactions
            .jobs
            .lock()
            .unwrap()
            .insert(disk, j.clone());
        // strangers down and the partner up: the job runs on
        s.engine
            .set_cluster_view(crate::s3d::pg::ClusterView::committed(
                vec![
                    (Subject::Server(7), down),
                    (Subject::Disk(5), down),
                    (Subject::Dc(9), down),
                    (subject, Liveness::Up),
                ],
                AwayMark::NEVER,
            ));
        let watch = s
            .engine
            .clone()
            .watch(s.store.clone(), disk, partners.clone());
        tokio::time::sleep(WATCH * 3).await;
        assert!(
            !j.abort.load(Ordering::Relaxed),
            "{subject:?} up, strangers down: the job runs on"
        );
        s.engine
            .set_cluster_view(crate::s3d::pg::ClusterView::committed(
                vec![(subject, down)],
                AwayMark::NEVER,
            ));
        tokio::time::timeout(WATCH * 4, watch)
            .await
            .unwrap_or_else(|_| panic!("{subject:?} down: the watch did not abort the job"))
            .unwrap();
        assert!(
            j.abort.load(Ordering::Relaxed),
            "{subject:?} down: the job is aborted"
        );
        let status = s.engine.compaction(disk).unwrap().status;
        assert!(status.starts_with("aborting"), "{subject:?}: {status}");
    }
}

/// The rule the watch applies, subject by subject.
#[test]
fn a_partner_is_down_when_its_disk_server_or_datacenter_is() {
    let p = Partners {
        disks: [6u32].into_iter().collect(),
        servers: [2u32].into_iter().collect(),
        dcs: [2u32].into_iter().collect(),
    };
    let down = Liveness::Down {
        since: NOW,
        io_errors: false,
    };
    let maint = Liveness::Maintenance { until: NOW + 60 };
    assert_eq!(p.down(&[(Subject::Disk(6), down)]), Some(Subject::Disk(6)));
    assert_eq!(
        p.down(&[(Subject::Server(2), maint)]),
        Some(Subject::Server(2))
    );
    assert_eq!(p.down(&[(Subject::Dc(2), down)]), Some(Subject::Dc(2)));
    assert_eq!(p.down(&[(Subject::Server(2), Liveness::Up)]), None);
    assert_eq!(
        p.down(&[
            (Subject::Disk(7), down),
            (Subject::Server(3), down),
            (Subject::Dc(3), down)
        ]),
        None
    );
}

#[tokio::test]
async fn an_aborted_compaction_leaves_the_disk_as_it_was() {
    let s = Stage0::with_volume(64 * 1024);
    let live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    let before = s.store.volumes(disk).await.unwrap();
    let spec = s.store.spec(disk).unwrap();
    let (dir, ix) = s.store.paths(disk).unwrap();
    let cfg = s.store.config();
    drop(s.store.detach(disk));
    let w = Work {
        disk,
        shard_dir: dir,
        index_path: ix,
        cfg,
        job: job(true),
        faults: Arc::new(Faults::default()),
        label: "d".into(),
        ask: AskDelete::always(),
    };
    let stop = before.iter().map(|v| v.id).max().unwrap();
    let mut f = file(stop, None);
    assert_eq!(compact(&w, &mut f), Ok(Status::Aborted));
    s.store.attach(&spec).unwrap();
    assert_eq!(s.store.volumes(disk).await.unwrap(), before);
    for c in &live {
        let p = s.placement(c.pg);
        for pos in 0..6u8 {
            if p.disks[pos as usize] == disk {
                let got = read(&s, disk, c, pos).await;
                assert_eq!(got.as_deref(), Some(&c.shards[pos as usize][..]));
            }
        }
    }
}

/// REVIEW28 C4-1 (work order T1): an aborted compaction reports EXACTLY `aborted`, as
/// `CompactProgress` documents (`running`, `aborting`, `done`, `aborted` or `failed: <why>`). It
/// reported `aborted: aborted` (the reason, appended to the word), which no consumer's exact match
/// ever equalled: the scenario that waited for the word failed after its whole bound on a CORRECT
/// abort, and only a job that ended before its first watch tick could pass.
#[tokio::test]
async fn c4_1_an_aborted_compaction_reports_exactly_aborted() {
    let s = Stage0::with_volume(64 * 1024);
    let _live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    let r = s.pass(NOW).await;
    assert!(r.tasks.is_empty(), "every group whole: {:?}", r.tasks);
    s.engine
        .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
        .unwrap();
    // no await since the spawn: on this test's current-thread runtime the job has not run yet
    assert!(s.engine.abort_compaction(disk, "a test"));
    assert_eq!(wait_end(&s, disk).await.status, "aborted");
}

/// REVIEW28 C4-1 (work order T2): the watch aborts a running compaction when ANOTHER disk of this
/// server fails: the local branch of the watch, which no test covered (the partner branch has
/// `r25_`; the scenario that was this branch's only guard passed with the watch deleted, because
/// its job was over before the first tick). Red when the branch is gone and the watch never ends.
#[tokio::test(start_paused = true)]
async fn c4_1_a_compaction_aborts_when_another_disk_of_this_server_fails() {
    let s = Stage0::new();
    let disk: DiskId = 1;
    let j = job(false);
    s.engine
        .compactions
        .jobs
        .lock()
        .unwrap()
        .insert(disk, j.clone());
    let watch = s
        .engine
        .clone()
        .watch(s.store.clone(), disk, Partners::default());
    tokio::time::sleep(WATCH * 3).await;
    assert!(
        !j.abort.load(Ordering::Relaxed),
        "no disk failed: the job runs on"
    );
    assert!(s.store.fail_disk(2, "a test"));
    tokio::time::timeout(WATCH * 2, watch)
        .await
        .unwrap_or_else(|_| panic!("disk 2 failed: the watch did not abort the job"))
        .unwrap();
    assert!(j.abort.load(Ordering::Relaxed), "the job is aborted");
    let status = s.engine.compaction(disk).unwrap().status;
    assert!(status.starts_with("aborting"), "{status}");
}

/// REVIEW28 C4-1 (work order T3): a disk's latency fault slows its compaction as it slows every
/// other I/O of the disk - the job asks the fault layer once per shard it reads. It asked nobody,
/// so `slow_io_ms` on the disk left a compaction as fast as ever and no scenario could keep one
/// running until it was aborted. Red when the pause is gone: the fault is asked no time at all.
#[tokio::test]
async fn c4_1_a_disks_latency_fault_slows_its_compaction() {
    let s = Stage0::with_volume(64 * 1024);
    let _live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    let before = s.store.volumes(disk).await.unwrap();
    let spec = s.store.spec(disk).unwrap();
    let (dir, ix) = s.store.paths(disk).unwrap();
    let cfg = s.store.config();
    let label = spec.label();
    s.store.faults().set(
        &label,
        DiskFault {
            slow_io_ms: Some(azlin_proto::units::Millis::new(100)),
            ..Default::default()
        },
    );
    drop(s.store.detach(disk));
    let w = Work {
        disk,
        shard_dir: dir,
        index_path: ix,
        cfg,
        job: job(false),
        faults: s.store.faults().clone(),
        label: label.clone(),
        ask: AskDelete::always(),
    };
    let stop = before.iter().map(|v| v.id).max().unwrap();
    let mut f = file(stop, None);
    let began = std::time::Instant::now();
    assert_eq!(compact(&w, &mut f), Ok(Status::Done));
    let took = began.elapsed();
    let hits = s
        .store
        .faults()
        .status()
        .disks
        .get(&label)
        .map_or(0, |d| d.hits);
    assert!(
        hits >= 5,
        "the compaction asked the fault layer {hits} times: it never reads through it"
    );
    assert!(
        took >= Duration::from_millis(100) * u32::try_from(hits).unwrap(),
        "{hits} paused reads of 100 ms took {took:?}"
    );
}

/// The pause of a latency fault does not hold an abort back: it is cut short, and the job ends as
/// aborted at once instead of waiting out the whole delay (a fault of 5 s an I/O here).
#[tokio::test]
async fn c4_1_an_abort_cuts_the_pause_of_a_slowed_compaction_short() {
    let s = Stage0::with_volume(64 * 1024);
    let _live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    let before = s.store.volumes(disk).await.unwrap();
    let spec = s.store.spec(disk).unwrap();
    let (dir, ix) = s.store.paths(disk).unwrap();
    let cfg = s.store.config();
    let label = spec.label();
    s.store.faults().set(
        &label,
        DiskFault {
            slow_io_ms: Some(azlin_proto::units::Millis::new(5000)),
            ..Default::default()
        },
    );
    drop(s.store.detach(disk));
    let j = job(false);
    let w = Work {
        disk,
        shard_dir: dir,
        index_path: ix,
        cfg,
        job: j.clone(),
        faults: s.store.faults().clone(),
        label,
        ask: AskDelete::always(),
    };
    let stop = before.iter().map(|v| v.id).max().unwrap();
    let aborter = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        j.abort.store(true, Ordering::Relaxed);
    });
    let began = std::time::Instant::now();
    let mut f = file(stop, None);
    assert_eq!(compact(&w, &mut f), Ok(Status::Aborted));
    aborter.join().unwrap();
    assert!(
        began.elapsed() < Duration::from_secs(3),
        "the abort waited out the pause: {:?}",
        began.elapsed()
    );
}

#[tokio::test]
async fn a_restart_in_the_middle_of_a_window_removes_its_half_written_volume_and_goes_on() {
    let s = Stage0::with_volume(64 * 1024);
    let live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    let before = s.store.volumes(disk).await.unwrap();
    let spec = s.store.spec(disk).unwrap();
    let (dir, ix) = s.store.paths(disk).unwrap();
    let cfg = s.store.config();
    drop(s.store.detach(disk));
    let first = before.iter().find(|v| v.sealed).unwrap().id;
    let stop = before.iter().map(|v| v.id).max().unwrap();
    // what a crash during the first window leaves: a new volume the index knows nothing of
    let left = Volume::create(&dir, 999, cfg.volume_bytes, false).unwrap();
    drop(left);
    let w = Work {
        disk,
        shard_dir: dir.clone(),
        index_path: ix,
        cfg,
        job: job(false),
        faults: Arc::new(Faults::default()),
        label: "d".into(),
        ask: AskDelete::always(),
    };
    let window = Window {
        lo: first,
        hi: first,
        fresh: vec![999],
        relocated: false,
    };
    let mut f = file(stop, Some(window));
    assert_eq!(compact(&w, &mut f), Ok(Status::Done));
    assert!(
        !volume_path(&dir, 999).exists(),
        "the half-written volume is gone"
    );
    s.store.attach(&spec).unwrap();
    for c in &live {
        let p = s.placement(c.pg);
        for pos in 0..6u8 {
            if p.disks[pos as usize] == disk {
                let got = read(&s, disk, c, pos).await;
                assert_eq!(got.as_deref(), Some(&c.shards[pos as usize][..]));
            }
        }
    }
}

/// n33: the compaction's check places every group of the map (`Placer::all`); its async callers
/// (the admin call, the night schedule, the restart's resume) ran it on a runtime worker, the class
/// of the `/health` stall e730c06a fixed. They run it on the blocking pool.
///
/// REVIEW28 B6-TS5: the scan read compact.rs only, did not look at `.resume_compactions(`, and
/// passed vacuously when the calls were renamed or moved (no call found was no failure). Now it
/// reads every file azinit compiles (the shared gate: test items and comments left out by the
/// lexer), counts the calls it expects - may_compact once, start_compaction twice, resume_compactions
/// once, all in compact.rs - so a renamed or moved call fails on its count, and no call of the three
/// entry points stands outside `off_runtime(move || pg...)`.
#[test]
fn the_compaction_check_runs_off_the_runtime() {
    use azlin_proto::pins::gate::{self, Allow, Gate, Needle, Root};
    /// The entry points, each with a line that calls it as the production code does.
    const CALLS: [(&str, &str); 3] = [
        (
            ".may_compact(",
            "    let r = off_runtime(move || pg.may_compact(&store, &map, me, disk, now()));",
        ),
        (
            ".start_compaction(",
            "    let r = off_runtime(move || pg.start_compaction(store, &map, me, disk, now()));",
        ),
        (
            ".resume_compactions(",
            "    let r = off_runtime(move || pg.resume_compactions(&store, &map, me, now()));",
        ),
    ];
    const ROOTS: &[Root] = &[Root {
        dir: "iso/crates/azinit/src",
        min_files: 100,
    }];
    /// The lines where one of the entry points is called with no `off_runtime(move || pg` before
    /// it on its line: a call on a runtime worker.
    fn on_the_runtime(code: &str) -> Vec<usize> {
        let mut out = Vec::new();
        for (n, line) in code.lines().enumerate() {
            for (call, _) in CALLS {
                for (i, _) in line.match_indices(call) {
                    if !line[..i].contains("off_runtime(move || pg") {
                        out.push(n + 1);
                    }
                }
            }
        }
        out
    }
    let mut needles: Vec<Needle> = vec![Needle::spanning(
        "a compaction entry point called on a runtime worker",
        on_the_runtime,
        &["    let r = pg.may_compact(&store, &map, me, disk, now());".to_string()],
        &[CALLS[0].1.to_string()],
    )];
    for (call, line) in CALLS {
        needles.push(Needle::text(
            call,
            &[line],
            &["    pub fn compaction_gate(&self) {}"],
        ));
    }
    gate::self_test(&needles);
    Gate {
        name: "n33: the compaction's check runs on the blocking pool",
        roots: ROOTS,
        needles,
        allows: &[
            Allow::exactly(
                "iso/crates/azinit/src/s3d/pg/compact.rs",
                ".may_compact(",
                1,
                "the night schedule's look, in off_runtime",
            ),
            Allow::exactly(
                "iso/crates/azinit/src/s3d/pg/compact.rs",
                ".start_compaction(",
                2,
                "the night schedule's start and the admin call's, each in off_runtime",
            ),
            Allow::exactly(
                "iso/crates/azinit/src/s3d/pg/compact.rs",
                ".resume_compactions(",
                1,
                "the restart's resume, in off_runtime",
            ),
        ],
    }
    .run();
}

/// K4-5: a compaction a restart interrupted was launched again at the first look, with no gate
/// and no partners: it took the disk out with a group short (4 of 6 and below with one more
/// disk away), and the R25 watch could not abort it. It now waits for the same gate as a new job.
#[tokio::test]
async fn k4_5_an_interrupted_compaction_resumes_only_through_the_gate() {
    let s = Stage0::with_volume(64 * 1024);
    let c = chunk(1);
    write(&s, &c, &[2]).await;
    let disk = s.placement(c.pg).disks[0];
    // what the restart left: the disk's job file says running
    let (dir, _) = s.store.paths(disk).unwrap();
    save(&dir, &file(0, None)).unwrap();
    // nothing surveyed yet: it waits, and the disk stays in
    let r = s.engine.resume_compactions(&s.store, &s.map, 1, NOW);
    assert!(r.launched.is_empty(), "{r:?}");
    assert!(
        r.waiting
            .iter()
            .any(|(d, why)| *d == disk && why.contains("no survey")),
        "{r:?}"
    );
    assert!(s.store.has_disk(disk));
    assert!(s.engine.compaction(disk).is_none(), "launched anyway");
    // surveyed with the group at 5 of 6: still waits
    s.engine.pause(NOW + 3600);
    s.pass(NOW).await;
    let r = s.engine.resume_compactions(&s.store, &s.map, 1, NOW);
    assert!(
        r.waiting
            .iter()
            .any(|(d, why)| *d == disk && why.contains("below 6 of 6")),
        "{r:?}"
    );
    assert!(s.store.has_disk(disk), "taken out with a group short");
    assert_eq!(
        load(&dir).unwrap().map(|f| f.status),
        Some(Status::Running),
        "the job was dropped"
    );
    // repaired and surveyed again: it goes on
    s.engine.resume();
    s.pass(NOW + 30).await;
    s.pass(NOW + 60).await;
    // the partners the watch must abort on: the gate's for this disk now (K4-5's other half:
    // the resumed job used to get none, and a partner going down never aborted it)
    let want = s
        .engine
        .compaction_gate(&s.store, &s.map, 1, disk, NOW + 60)
        .expect("the gate opens");
    assert!(!want.disks.is_empty(), "setup: the disk shares groups");
    let r = s.engine.resume_compactions(&s.store, &s.map, 1, NOW + 60);
    assert_eq!(r.launched, vec![(disk, want)], "{r:?}");
    let end = wait_end(&s, disk).await;
    assert!(end.status.starts_with("done"), "{end:?}");
}

/// The volumes an index copy names, read from a copy of it: the disk's own file is not opened.
fn copy_names(copy: &Path) -> BTreeSet<u32> {
    let tmp = tempfile::tempdir().unwrap();
    let at = tmp.path().join(INDEX_COPY);
    std::fs::copy(copy, &at).unwrap();
    let rows = Index::open_reader(&at, IndexConfig::default())
        .unwrap()
        .volumes()
        .unwrap();
    rows.into_iter().map(|v| v.id).collect()
}

/// A restart after a window's index commit (`relocate`, the copy refreshed) and before `settle`
/// removed its old volumes: the job goes on from `relocated: true`. The window is the job's last,
/// so only `settle` removes the old volumes, forgets their rows and refreshes the copy that still
/// names them (d4cd390c); no later window does it instead.
#[tokio::test]
async fn a_restart_after_a_window_relocated_settles_it_and_every_shard_reads() {
    let s = Stage0::with_volume(64 * 1024);
    let live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    let before = s.store.volumes(disk).await.unwrap();
    let sealed: Vec<u32> = before.iter().filter(|v| v.sealed).map(|v| v.id).collect();
    let (lo, hi) = (*sealed.first().unwrap(), *sealed.last().unwrap());
    assert_eq!(sealed, (lo..=hi).collect::<Vec<u32>>());
    let spec = s.store.spec(disk).unwrap();
    let (dir, ix_path) = s.store.paths(disk).unwrap();
    let cfg = s.store.config();
    drop(s.store.detach(disk));
    // the first run up to the crash: the live shards of lo..=hi copied into new volumes (one per
    // old volume: its live shards fit, they did before), the rows moved, the copy refreshed
    let mut next = volume_numbers(&dir).unwrap().last().copied().unwrap() + 1;
    let (mut ix, rebuilt) = Index::open(&ix_path, cfg.index).unwrap();
    assert!(!rebuilt);
    let mut files: HashMap<u32, File> = HashMap::new();
    let (mut moved, mut fresh, mut rows) = (Vec::new(), Vec::new(), Vec::new());
    for old in lo..=hi {
        let (mut items, mut bad) = (Vec::new(), Vec::new());
        live_items(&ix, &dir, old, &mut items, &mut bad).unwrap();
        assert_eq!(bad.len(), 0, "volume {old}: rows the scan cannot reach");
        if items.is_empty() {
            continue;
        }
        let mut v = Volume::create(&dir, next, cfg.volume_bytes, false).unwrap();
        next += 1;
        let mut live_bytes = 0u64;
        for it in &items {
            let (h, table, payload) = read_needle(&mut files, &dir, it, false).unwrap();
            let offset = v.append(&h, &table, &payload).unwrap();
            moved.push(Moved {
                key: it.key,
                blake3: it.blake3,
                volume: v.number,
                offset,
            });
            live_bytes += shard_needle_size(h.len);
        }
        v.sync().unwrap();
        rows.push(VolumeRow {
            id: v.number,
            bytes: v.end,
            live: live_bytes,
            dead: 0,
            sealed: true,
        });
        fresh.push(v.number);
    }
    drop(files);
    assert!(!moved.is_empty(), "live shards in the window");
    ix.relocate(&moved, &[], &rows, lo, hi).unwrap();
    refresh_index_copy(&ix, &dir).unwrap();
    drop(ix);
    let copy = dir.join(INDEX_COPY);
    let named = copy_names(&copy);
    assert!(
        (lo..=hi).all(|n| named.contains(&n)),
        "the copy names the old volumes: {named:?}"
    );
    // the restart: the job goes on with the window it kept
    let w = Work {
        disk,
        shard_dir: dir.clone(),
        index_path: ix_path,
        cfg,
        job: job(false),
        faults: Arc::new(Faults::default()),
        label: "d".into(),
        ask: AskDelete::always(),
    };
    let window = Window {
        lo,
        hi,
        fresh: fresh.clone(),
        relocated: true,
    };
    let mut f = file(hi, Some(window));
    assert_eq!(compact(&w, &mut f), Ok(Status::Done));
    assert_eq!(f.window, None);
    let on_disk: BTreeSet<u32> = volume_numbers(&dir).unwrap().into_iter().collect();
    assert!(
        (lo..=hi).all(|n| !on_disk.contains(&n)),
        "the old volumes are gone: {on_disk:?}"
    );
    assert!(
        fresh.iter().all(|n| on_disk.contains(n)),
        "the new volumes stay: {fresh:?}, on the disk {on_disk:?}"
    );
    let named = copy_names(&copy);
    assert!(
        named.is_subset(&on_disk),
        "the copy names only volumes held: {named:?}, on the disk {on_disk:?}"
    );
    assert!(
        fresh.iter().all(|n| named.contains(n)),
        "the copy names the new volumes: {named:?}"
    );
    s.store.attach(&spec).unwrap();
    let after: Vec<u32> = s
        .store
        .volumes(disk)
        .await
        .unwrap()
        .iter()
        .map(|v| v.id)
        .collect();
    assert!(
        after.iter().all(|n| !(lo..=hi).contains(n)),
        "the index forgot the old volumes: {after:?}"
    );
    let mut relocated = 0usize;
    for c in &live {
        let p = s.placement(c.pg);
        for pos in 0..6u8 {
            if p.disks[pos as usize] != disk {
                continue;
            }
            let got = read(&s, disk, c, pos).await;
            assert_eq!(got.as_deref(), Some(&c.shards[pos as usize][..]));
            let (path, _, _) = s.store.locate(disk, &skey(c, pos)).await.unwrap();
            if fresh.contains(&volume_of(&path)) {
                relocated += 1;
            }
        }
    }
    assert_eq!(
        relocated,
        moved.len(),
        "every moved shard reads from its new volume"
    );
}

/// Test review 3: a damaged compact.json read as "no job". The interrupted window (relocated or
/// not) was forgotten: resume skipped it, and a new start wrote a fresh job over it. It is an error
/// now: resume names it and launches nothing, a start is refused, and the file stays.
#[tokio::test]
async fn a_damaged_job_file_is_reported_and_starts_no_job_over_its_window() {
    let s = Stage0::with_volume(64 * 1024);
    let c = chunk(2);
    write(&s, &c, &[]).await;
    let disk = s.placement(c.pg).disks[0];
    let (dir, _) = s.store.paths(disk).unwrap();
    std::fs::write(dir.join(COMPACT_FILE), b"{torn").unwrap();
    assert!(load(&dir).is_err(), "a damaged job file read as none");
    s.pass(NOW).await;
    let r = s.engine.resume_compactions(&s.store, &s.map, 1, NOW);
    assert!(r.launched.is_empty(), "{r:?}");
    assert!(
        r.damaged
            .iter()
            .any(|(d, why)| *d == disk && why.contains(COMPACT_FILE)),
        "{r:?}"
    );
    let refused = s
        .engine
        .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
        .unwrap_err();
    assert!(refused.contains("does not read"), "{refused}");
    assert_eq!(
        std::fs::read(dir.join(COMPACT_FILE)).unwrap(),
        b"{torn",
        "the file was replaced"
    );
    assert!(s.store.has_disk(disk), "the disk was taken out");
}

/// REVIEW28 B6-3 (K2): "one disk at a time" is one step. Four starts for four different disks at
/// the same instant launch exactly one job; the others are refused with the node's reason, leave
/// no job file, and their disks stay in service.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn b6_3_simultaneous_starts_of_different_disks_launch_one_compaction() {
    let s = Stage0::with_volume(64 * 1024);
    half_deleted(&s).await;
    s.pass(NOW).await; // the survey: every group whole
    let disks = [1u32, 2, 3, 4];
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(disks.len()));
    let starts: Vec<_> = disks
        .iter()
        .map(|&d| {
            let (engine, store, map, barrier) = (
                s.engine.clone(),
                s.store.clone(),
                s.map.clone(),
                barrier.clone(),
            );
            tokio::task::spawn_blocking(move || {
                barrier.wait();
                (d, engine.start_compaction(store, &map, 1, d, NOW))
            })
        })
        .collect();
    let mut launched = Vec::new();
    for start in starts {
        match start.await.unwrap() {
            (d, Ok(_)) => launched.push(d),
            (d, Err(why)) => {
                assert!(why.contains("one disk at a time"), "disk {d}: {why}");
                let (dir, _) = s.store.paths(d).expect("a refused disk stays in service");
                assert!(
                    !dir.join(COMPACT_FILE).exists(),
                    "disk {d}: a refused start left a job file"
                );
            }
        }
    }
    assert_eq!(launched.len(), 1, "started: {launched:?}");
    wait_end(&s, launched[0]).await;
}

/// REVIEW28 B6-3: the same disk four times: one job, which ends done (not "failed: new volume N:
/// File exists"), the disk back in service.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn b6_3_simultaneous_starts_of_one_disk_launch_one_compaction() {
    let s = Stage0::with_volume(64 * 1024);
    half_deleted(&s).await;
    s.pass(NOW).await;
    let disk = busiest(&s).await;
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));
    let starts: Vec<_> = (0..4)
        .map(|_| {
            let (engine, store, map, barrier) = (
                s.engine.clone(),
                s.store.clone(),
                s.map.clone(),
                barrier.clone(),
            );
            tokio::task::spawn_blocking(move || {
                barrier.wait();
                engine.start_compaction(store, &map, 1, disk, NOW)
            })
        })
        .collect();
    let mut results = Vec::new();
    for start in starts {
        results.push(start.await.unwrap());
    }
    assert_eq!(
        results.iter().filter(|r| r.is_ok()).count(),
        1,
        "{results:?}"
    );
    let end = wait_end(&s, disk).await;
    assert_eq!(end.status, "done", "{end:?}");
    assert!(s.store.has_disk(disk));
}

/// REVIEW28 B6-3, deterministic: a reserved place refuses every other start, a dropped one frees
/// it, and a start the gate refuses gives it back.
#[tokio::test]
async fn b6_3_a_reserved_place_refuses_other_starts_and_a_refused_start_gives_it_back() {
    let jobs = Jobs::default();
    let place = jobs.reserve(3).unwrap();
    assert_eq!(jobs.running(), Some(3));
    let refused = jobs.reserve(5).expect_err("a second place is refused");
    assert!(
        refused.contains("disk 3 is being compacted; one disk at a time"),
        "{refused}"
    );
    drop(place);
    assert_eq!(jobs.running(), None);
    assert!(jobs.reserve(5).is_ok());
    // through the engine: unsurveyed, so the gate refuses, and the place is free again
    let s = Stage0::with_volume(64 * 1024);
    let unsurveyed = s
        .engine
        .start_compaction(s.store.clone(), &s.map, 1, 1, NOW)
        .unwrap_err();
    assert!(unsurveyed.contains("no survey"), "{unsurveyed}");
    assert_eq!(s.engine.compactions.running(), None);
}

/// ARCH28 RF25 (folds REVIEW28 B6-3's `Place`): the place is a guard the job's task holds, not a
/// reservation that ends at the launch and leaves the job's status in a map to say "running". With
/// the guard in a spawned task and nothing in the jobs map, the disk still counts as being
/// compacted, another start is refused with the disk's name, and the place is free when the task
/// ends - or when it panics, which a status left `Running` never was. RED by reasoning: the old
/// `Place<'_>` borrowed the `Jobs` and could not move into a task, and `running()` read the map.
#[tokio::test]
async fn rf25_the_place_lives_as_long_as_the_task_that_holds_it() {
    let jobs = std::sync::Arc::new(Jobs::default());
    let run = jobs.reserve(3).unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let _run = run;
        let _ = rx.await;
    });
    tokio::task::yield_now().await;
    assert_eq!(
        jobs.running(),
        Some(3),
        "held by the task, though no job is in the map"
    );
    let refused = jobs
        .reserve(5)
        .expect_err("refused while the job's task lives");
    assert!(
        refused.contains("disk 3 is being compacted; one disk at a time"),
        "{refused}"
    );
    tx.send(()).unwrap();
    task.await.unwrap();
    assert_eq!(jobs.running(), None, "the task ended");
    // a task that panics gives the place back
    let run = jobs.reserve(4).unwrap();
    let doomed = tokio::spawn(async move {
        let _run = run;
        panic!("the job failed");
    });
    assert!(doomed.await.is_err());
    assert_eq!(jobs.running(), None, "a panicked job kept the place");
    assert!(jobs.reserve(5).is_ok());
}

/// REVIEW28 B6-7: one disk's compact.json that did not read kept `interrupted` true for every disk
/// (the loop slept 30 s and went on before ever reaching the night window), so no compaction started
/// anywhere until an operator edited the file. Only a job that waits for its gate holds the loop
/// in its resume pass; a damaged file blocks its own disk and no other. RED by reasoning: on the old
/// code `interrupted` was `!waiting.is_empty() || !damaged.is_empty()`, and the first assertion fails.
#[test]
fn b6_7_a_damaged_job_file_blocks_its_own_disk_and_no_other() {
    let damaged_only = Resumed {
        damaged: vec![(3, "compact.json: torn".into())],
        ..Default::default()
    };
    let after = after_resume(&damaged_only);
    assert!(
        !after.interrupted,
        "a damaged file held the night compaction of every disk"
    );
    assert_eq!(after.damaged, [3].into_iter().collect());
    // a job that waits for its gate still holds the loop in its resume pass
    let waiting = Resumed {
        waiting: vec![(5, "no survey".into())],
        damaged: vec![(3, "torn".into())],
        ..Default::default()
    };
    assert!(after_resume(&waiting).interrupted);
    assert!(!after_resume(&Resumed::default()).interrupted);

    // the pick: the disk with the most dead bytes over the threshold, never a damaged one
    let sealed = [
        (1, 100, 900),  // 90 % dead, 900 bytes
        (2, 800, 200),  // 20 % dead: under the threshold
        (3, 100, 9000), // the most dead of all, and damaged
        (4, 10, 400),   // 97 % dead, 400 bytes
        (5, 0, 0),      // nothing sealed
    ];
    let none = BTreeSet::new();
    assert_eq!(
        night_pick(&sealed, &none),
        Some(3),
        "without a damaged file the most dead wins"
    );
    let damaged: BTreeSet<DiskId> = [3].into_iter().collect();
    assert_eq!(
        night_pick(&sealed, &damaged),
        Some(1),
        "the damaged disk is left out, the next goes"
    );
    let all: BTreeSet<DiskId> = [1, 3, 4].into_iter().collect();
    assert_eq!(
        night_pick(&sealed, &all),
        None,
        "nothing else is over the threshold"
    );
}

/// A live shard of `live` on `disk` whose needle lies in a sealed volume (the compaction's window):
/// its chunk's index in `live`, its position, its volume file, its offset and its payload length.
async fn a_live_shard_in_a_sealed_volume(
    s: &Stage0,
    live: &[Chunk],
    disk: DiskId,
) -> (usize, u8, PathBuf, u64, u32) {
    let sealed: BTreeSet<u32> = s
        .store
        .volumes(disk)
        .await
        .unwrap()
        .iter()
        .filter(|v| v.sealed)
        .map(|v| v.id)
        .collect();
    for (i, c) in live.iter().enumerate() {
        let p = s.placement(c.pg);
        for pos in 0..6u8 {
            if p.disks[pos as usize] != disk {
                continue;
            }
            let (path, offset, len) = s.store.locate(disk, &skey(c, pos)).await.unwrap();
            if sealed.contains(&volume_of(&path)) {
                return (i, pos, path, offset, len);
            }
        }
    }
    panic!("no live shard of disk {disk} in a sealed volume");
}

/// Every live shard of `disk` reads its bytes.
async fn every_live_shard_reads(s: &Stage0, live: &[Chunk], disk: DiskId, what: &str) {
    for c in live {
        let p = s.placement(c.pg);
        for pos in 0..6u8 {
            if p.disks[pos as usize] == disk {
                assert_eq!(
                    read(s, disk, c, pos).await.as_deref(),
                    Some(&c.shards[pos as usize][..]),
                    "{what}: shard {pos} of a chunk of group {} is gone",
                    c.pg
                );
            }
        }
    }
}

/// X-DELTA-NODE2-1: the compaction read each live needle ONCE, through the page cache, and a read
/// that failed (an EIO, one flipped bit) counted the shard bad: its row was dropped in the window's
/// index commit and its old volume was deleted with it. A disk behind a flaky cable lost the shards
/// it read in those minutes, irreversibly. The first read of one needle fails, or comes back with a
/// bit flipped, while the bytes on the disk are whole: it is read again from the device, and moved
/// like every other shard. RED by the fix reverted: the shard counted bad, dropped and gone.
#[tokio::test]
async fn x_delta_node2_1_a_needle_the_compaction_reads_wrong_once_is_moved_not_taken_out() {
    for hit in [flaky::Hit::Eio, flaky::Hit::Flip] {
        let s = Stage0::with_volume(64 * 1024);
        let live = half_deleted(&s).await;
        let disk = busiest(&s).await;
        let (_, _, path, offset, len) = a_live_shard_in_a_sealed_volume(&s, &live, disk).await;
        let size = usize::try_from(shard_needle_size(len)).unwrap();
        // the compaction reads a needle whole, from its first byte, in one read
        let planted = flaky::plant_sized(&path, offset, offset + 1, size, hit, Some(1));
        let r = s.pass(NOW).await;
        assert!(r.tasks.is_empty(), "every group whole: {:?}", r.tasks);
        s.engine
            .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
            .unwrap();
        let end = wait_end(&s, disk).await;
        assert_eq!(end.status, "done", "{hit:?}");
        assert_eq!(planted.fired(), 1, "{hit:?}: the fault did not fire");
        let (dir, _) = s.store.paths(disk).unwrap();
        let file = load(&dir).unwrap().unwrap();
        assert_eq!(
            file.bad, 0,
            "{hit:?}: a shard read wrong once was counted bad"
        );
        every_live_shard_reads(&s, &live, disk, &format!("{hit:?}")).await;
    }
}

/// The reads that make the compaction's window meet a shard the disk hands over once and then fails
/// again: its two reads of the window's first round fail, the policy's look at it (a header and a
/// payload read) is whole, and the second round's two reads fail again. Two plans over the needle's
/// bytes: the first fails two reads, the second lets two through and fails two. Dropped, they are gone.
fn a_needle_that_fails_reads_whole_and_fails_again(
    path: &Path,
    offset: u64,
    len: u32,
) -> (flaky::Planted, flaky::Planted) {
    let end = offset + shard_needle_size(len);
    // the window's walk reads each needle's header once first: that read passes
    (
        flaky::plant_after(path, offset, end, flaky::Hit::Eio, 1, Some(2)),
        flaky::plant_after(path, offset, end, flaky::Hit::Eio, 2, Some(2)),
    )
}

/// A needle the disk will not hand over from the window's first read of it on: its walk's header read
/// passes, every read after it fails.
fn a_needle_the_disk_will_not_read(path: &Path, offset: u64, len: u32) -> flaky::Planted {
    let end = offset + shard_needle_size(len);
    flaky::plant_after(path, offset, end, flaky::Hit::Eio, 1, None)
}

/// X-DELTA-NODE2-1, a window that cannot decide about a needle stops and deletes nothing: the
/// disk fails the window's two reads of a needle, hands it over whole at the policy's look and fails
/// it again when the window reads it to move it - a disk that flip-flops. No verdict is made on it:
/// the job fails naming the volume file, every old volume is on the disk as it was (the window's
/// half-written new ones are gone), the disk is back in service and every live shard still reads.
/// (X-DELTA-NODE3-2 changed the case this test pinned first, an EIO that stays on every read: that
/// shard is judged by the policy and unlisted, so the window finishes - the test below.) RED by the
/// fix reverted (the old arm, which abandoned on the first double failure, is the same here): the
/// window counted the shard bad, finished, and deleted the old volume with the shard in it.
#[tokio::test]
async fn x_delta_node2_1_a_needle_the_disk_hands_over_once_and_fails_again_stops_the_window_and_deletes_nothing(
) {
    let s = Stage0::with_volume(64 * 1024);
    let live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    let before: BTreeSet<u32> = s
        .store
        .volumes(disk)
        .await
        .unwrap()
        .iter()
        .map(|v| v.id)
        .collect();
    let (_, _, path, offset, len) = a_live_shard_in_a_sealed_volume(&s, &live, disk).await;
    let (stuck, again) = a_needle_that_fails_reads_whole_and_fails_again(&path, offset, len);
    let r = s.pass(NOW).await;
    assert!(r.tasks.is_empty(), "every group whole: {:?}", r.tasks);
    s.engine
        .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
        .unwrap();
    let end = wait_end(&s, disk).await;
    assert!(
        end.status.starts_with("failed"),
        "the window went on past a needle the disk would not read: {end:?}"
    );
    let file = format!("v{:08x}.dat", volume_of(&path));
    assert!(
        end.status.contains(&file),
        "the error names no file: {end:?}"
    );
    assert_eq!(
        (stuck.fired(), again.fired()),
        (2, 2),
        "the window's two reads, the policy's whole look, the second round's two reads"
    );
    drop((stuck, again));
    let after: BTreeSet<u32> = s
        .store
        .volumes(disk)
        .await
        .unwrap()
        .iter()
        .map(|v| v.id)
        .collect();
    assert_eq!(
        after, before,
        "an old volume went, or a half-written one stayed"
    );
    assert!(volume_path(&s.store.paths(disk).unwrap().0, volume_of(&path)).exists());
    assert!(s.store.has_disk(disk), "back in service as it was");
    every_live_shard_reads(&s, &live, disk, "after the failed window").await;
}

/// X-DELTA-NODE3-2: a window that meets a needle the disk will not hand over at all (a latent sector
/// error, an EIO that stays on every read) abandoned the window, and the night loop picked the same
/// disk again every ten minutes all night with the disk out of service for each run. The window judges
/// the needle by the one policy of the shard store - the window's two reads are the first looks, two
/// more follow, 30 s apart - and a shard no look could read is UNLISTED: taken out with the bad ones,
/// so the window finishes, and its group rebuilds the position from the other five. The old volumes
/// are replaced as for any window (the needle's bytes go with its old file); every other live shard
/// reads; the next pass rebuilds the position at its home. RED by the fix reverted: the job fails.
#[tokio::test]
async fn x_delta_node3_2_a_needle_the_disk_will_not_hand_over_is_unlisted_and_the_window_finishes()
{
    let s = Stage0::with_volume(64 * 1024);
    let live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    let old: BTreeSet<u32> = s
        .store
        .volumes(disk)
        .await
        .unwrap()
        .iter()
        .filter(|v| v.sealed)
        .map(|v| v.id)
        .collect();
    let (i, pos, path, offset, len) = a_live_shard_in_a_sealed_volume(&s, &live, disk).await;
    let planted = a_needle_the_disk_will_not_read(&path, offset, len);
    let r = s.pass(NOW).await;
    assert!(r.tasks.is_empty(), "every group whole: {:?}", r.tasks);
    s.engine
        .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
        .unwrap();
    let end = wait_end(&s, disk).await;
    assert_eq!(
        end.status, "done",
        "the window stopped at the needle: {end:?}"
    );
    let (dir, _) = s.store.paths(disk).unwrap();
    assert_eq!(
        flaky::pauses(&dir),
        vec![volume::UNREAD_GAP, volume::UNREAD_GAP],
        "the policy waited between its looks, once for the window"
    );
    // the window's two reads, then the policy's two looks (a header read and a payload read each)
    assert!(planted.fired() >= 4, "fired {}", planted.fired());
    drop(planted);
    let file = load(&dir).unwrap().unwrap();
    assert_eq!(
        file.bad, 1,
        "the unlisted shard is taken out with the bad ones"
    );
    let after = s.store.volumes(disk).await.unwrap();
    assert!(
        after.iter().all(|v| !old.contains(&v.id)),
        "the old volumes are replaced"
    );
    assert_eq!(read(&s, disk, &live[i], pos).await, None, "taken out");
    let held = s.store.peek(disk, vec![skey(&live[i], pos)]).await.unwrap();
    assert_eq!(held[0], Held::Absent, "its row went");
    // every other live shard of the disk reads
    for (j, c) in live.iter().enumerate() {
        let p = s.placement(c.pg);
        for q in 0..6u8 {
            if p.disks[usize::from(q)] != disk || (j, q) == (i, pos) {
                continue;
            }
            assert_eq!(
                read(&s, disk, c, q).await.as_deref(),
                Some(&c.shards[usize::from(q)][..]),
                "shard {q} of a chunk of group {}",
                c.pg
            );
        }
    }
    // and the group rebuilds the unlisted position at its home
    let r = s.pass(NOW).await;
    let rebuilt: u64 = r
        .healed
        .iter()
        .filter(|(pg, _)| *pg == live[i].pg)
        .map(|(_, h)| h.rebuilt)
        .sum();
    assert_eq!(rebuilt, 1, "{:?}", r.healed);
    assert_eq!(
        read(&s, disk, &live[i], pos).await.as_deref(),
        Some(&live[i].shards[usize::from(pos)][..])
    );
}

/// X-DELTA-NODE3-2, the policy's other verdicts in the window: a needle whose first two reads fail and
/// that reads whole at the policy's look is moved like every other (second round): no shard is taken
/// out, the job is done, every live shard reads. The pause was kept once, for one look.
#[tokio::test]
async fn x_delta_node3_2_a_needle_that_reads_whole_at_the_policys_look_is_moved() {
    let s = Stage0::with_volume(64 * 1024);
    let live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    let (_, _, path, offset, len) = a_live_shard_in_a_sealed_volume(&s, &live, disk).await;
    let planted = flaky::plant_after(
        &path,
        offset,
        offset + shard_needle_size(len),
        flaky::Hit::Eio,
        1,
        Some(2),
    );
    let r = s.pass(NOW).await;
    assert!(r.tasks.is_empty(), "every group whole: {:?}", r.tasks);
    s.engine
        .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
        .unwrap();
    let end = wait_end(&s, disk).await;
    assert_eq!(end.status, "done", "{end:?}");
    assert_eq!(planted.fired(), 2);
    let (dir, _) = s.store.paths(disk).unwrap();
    assert_eq!(flaky::pauses(&dir), vec![volume::UNREAD_GAP]);
    assert_eq!(load(&dir).unwrap().unwrap().bad, 0, "nothing was taken out");
    every_live_shard_reads(&s, &live, disk, "after the window").await;
}

/// The plants of a needle that the window's two reads fail (its walk's header read passes) and that
/// the policy's look hands over with WRONG bytes, once: the case D-NODE4 1 decided to delete on (the
/// window took the shard out with the old volume's rows on that one wrong read) and X-DELTA-NODE5-3
/// changed. The flip covers the payload of the needle: the policy's look reads the payload from its
/// own first byte, and the window's reads of the whole needle start before it.
fn a_needle_that_fails_twice_and_reads_wrong_at_the_look(
    path: &Path,
    offset: u64,
    len: u32,
) -> (flaky::Planted, flaky::Planted) {
    let from = offset + shard_payload_at(len);
    (
        flaky::plant_after(
            path,
            offset,
            offset + shard_needle_size(len),
            flaky::Hit::Eio,
            1,
            Some(2),
        ),
        flaky::plant(path, from, from + u64::from(len), flaky::Hit::Flip, Some(1)),
    )
}

/// X-DELTA-NODE5-3 (b), X-DELTA-INTEGRITY3-9 (b): the policy's `Bad` verdict in the window. A needle the
/// disk fails on both of the window's reads and hands over with WRONG bytes at the policy's look is ONE
/// wrong read of a disk that is not itself - the scrub asks for a further wrong read (the writer's own
/// look) before it voids a shard, the recovery scan never voids on it - and the window used to delete the
/// old file the shard lies in on that read (D-NODE4 1 kept the three answers). It is a doubt for one more
/// look now: read again, from the device, like a needle that read whole, and (a) when that is whole - the
/// cable flipped one bit at one look - the shard is MOVED like every other and nothing is taken out. The
/// pause was kept once, for the one look of the policy. RED by the old arm (the shard counted bad on that
/// one wrong read): `bad` is 1 and the shard is gone with the old volume.
#[tokio::test]
async fn x_delta_node5_3_a_needle_that_fails_twice_and_reads_wrong_once_is_read_once_more_and_moved_when_it_reads_whole(
) {
    let s = Stage0::with_volume(64 * 1024);
    let live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    let (_, _, path, offset, len) = a_live_shard_in_a_sealed_volume(&s, &live, disk).await;
    let (failed, flipped) =
        a_needle_that_fails_twice_and_reads_wrong_at_the_look(&path, offset, len);
    let r = s.pass(NOW).await;
    assert!(r.tasks.is_empty(), "every group whole: {:?}", r.tasks);
    s.engine
        .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
        .unwrap();
    let end = wait_end(&s, disk).await;
    assert_eq!(end.status, "done", "{end:?}");
    assert_eq!(
        (failed.fired(), flipped.fired()),
        (2, 1),
        "the window's two reads failed and the policy's look read the payload wrong"
    );
    let (dir, _) = s.store.paths(disk).unwrap();
    assert_eq!(
        flaky::pauses(&dir),
        vec![volume::UNREAD_GAP],
        "the verdict came at the first look: one pause"
    );
    assert_eq!(
        load(&dir).unwrap().unwrap().bad,
        0,
        "a shard that read wrong at ONE look was taken out with the bad ones"
    );
    drop((failed, flipped));
    every_live_shard_reads(&s, &live, disk, "after the window").await;
}

/// X-DELTA-NODE5-3 (b), the one more look comes back wrong too: the needle failed both reads of the
/// window, was handed over wrong at the policy's look and fails its checks again on both reads of the
/// second round - three wrong reads from the device, which is the disk's word - and is taken out with the
/// old volume's rows as a shard that fails its checks twice always was: counted, its row gone, its group
/// rebuilds the position from the other five. The second round's two reads are the ones whose first byte
/// is flipped (`plant_sized`: the whole-needle read, not the policy's look).
#[tokio::test]
async fn x_delta_node5_3_a_needle_that_reads_wrong_again_at_the_one_more_look_is_taken_out_with_the_bad_ones(
) {
    let s = Stage0::with_volume(64 * 1024);
    let live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    let (i, pos, path, offset, len) = a_live_shard_in_a_sealed_volume(&s, &live, disk).await;
    let size = usize::try_from(shard_needle_size(len)).unwrap();
    let (failed, flipped) =
        a_needle_that_fails_twice_and_reads_wrong_at_the_look(&path, offset, len);
    // the second round's reads of the whole needle come back wrong, every time
    let wrong_again = flaky::plant_sized(&path, offset, offset + 1, size, flaky::Hit::Flip, None);
    let r = s.pass(NOW).await;
    assert!(r.tasks.is_empty(), "every group whole: {:?}", r.tasks);
    s.engine
        .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
        .unwrap();
    let end = wait_end(&s, disk).await;
    assert_eq!(end.status, "done", "{end:?}");
    assert_eq!((failed.fired(), flipped.fired()), (2, 1));
    assert_eq!(wrong_again.fired(), 2, "the second round's two reads");
    drop((failed, flipped, wrong_again));
    let (dir, _) = s.store.paths(disk).unwrap();
    assert_eq!(
        load(&dir).unwrap().unwrap().bad,
        1,
        "a shard wrong at three reads from the device was not taken out"
    );
    let held = s.store.peek(disk, vec![skey(&live[i], pos)]).await.unwrap();
    assert_eq!(held[0], Held::Absent, "its row went with the old volume's");
    assert_eq!(read(&s, disk, &live[i], pos).await, None);
    // the group rebuilds the position at its home, and every other shard of the disk reads
    let r = s.pass(NOW).await;
    let rebuilt: u64 = r
        .healed
        .iter()
        .filter(|(pg, _)| *pg == live[i].pg)
        .map(|(_, h)| h.rebuilt)
        .sum();
    assert_eq!(rebuilt, 1, "{:?}", r.healed);
    every_live_shard_reads(&s, &live, disk, "after the window").await;
}

/// X-DELTA-NODE8-2: the second round's error-then-wrong. A shard that failed both reads of the first round, read WHOLE at
/// the policy's look and in the second round fails its first read and reads wrong from the device is a flaky disk, not
/// two wrong reads: ONE wrong read decides nothing (round one keeps it as a doubt, X-DELTA-NODE6-3), so the window is
/// given up with every old volume as it was - no shard is taken out, no old file is deleted - and the schedule asks
/// again. RED by the old arm (taken out on that one wrong read): `bad` is 1 and the shard is gone with the old volume.
#[tokio::test]
async fn x_delta_node8_2_an_error_then_one_wrong_read_in_the_second_round_keeps_the_shard_and_gives_the_window_up(
) {
    let s = Stage0::with_volume(64 * 1024);
    let live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    let (i, pos, path, offset, len) = a_live_shard_in_a_sealed_volume(&s, &live, disk).await;
    let size = usize::try_from(shard_needle_size(len)).unwrap();
    // round one: the walk's header read of the needle passes and both of the window's reads fail; the policy's look reads
    // the payload whole
    let first_round = flaky::plant_after(&path, offset, offset + 1, flaky::Hit::Eio, 1, Some(2));
    // round two: the first read fails, the read from the device comes back wrong
    let error = flaky::plant_sized(&path, offset, offset + 1, size, flaky::Hit::Eio, Some(1));
    let wrong = flaky::plant_sized(&path, offset, offset + 1, size, flaky::Hit::Flip, Some(1));
    let r = s.pass(NOW).await;
    assert!(r.tasks.is_empty(), "every group whole: {:?}", r.tasks);
    s.engine
        .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
        .unwrap();
    let end = wait_end(&s, disk).await;
    assert!(
        end.status.starts_with("failed") && end.status.contains("was read at a later look"),
        "{end:?}"
    );
    assert_eq!(
        (first_round.fired(), error.fired(), wrong.fired()),
        (2, 1, 1),
        "the plants fired where they were meant to"
    );
    drop((first_round, error, wrong));
    let (dir, _) = s.store.paths(disk).unwrap();
    assert_eq!(
        load(&dir).unwrap().unwrap().bad,
        0,
        "one wrong read after an error took the shard out"
    );
    let held = s.store.peek(disk, vec![skey(&live[i], pos)]).await.unwrap();
    assert!(
        !matches!(held[0], Held::Absent),
        "its row went with the old volume's: {:?}",
        held[0]
    );
    every_live_shard_reads(&s, &live, disk, "after the window").await;
}

/// X-DELTA-NODE5-3 (b), the one more look does not read at all: wrong bytes at the policy's look and then
/// an I/O error at both reads of the second round decide nothing - the window stops, naming the file, every
/// old volume is on the disk as it was (its half-written new ones are gone), no shard is taken out and every
/// live shard still reads: the shard is kept and the window fails, as one that read whole and fails again
/// always did.
#[tokio::test]
async fn x_delta_node5_3_a_needle_that_reads_wrong_at_the_look_and_then_does_not_read_stops_the_window_and_deletes_nothing(
) {
    let s = Stage0::with_volume(64 * 1024);
    let live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    let before: BTreeSet<u32> = s
        .store
        .volumes(disk)
        .await
        .unwrap()
        .iter()
        .map(|v| v.id)
        .collect();
    let (_, _, path, offset, len) = a_live_shard_in_a_sealed_volume(&s, &live, disk).await;
    // fails twice, a wrong look, fails twice again: the helper's second plan lets the policy's look (a
    // header and a payload read) through and fails the two reads after it
    let (stuck, again) = a_needle_that_fails_reads_whole_and_fails_again(&path, offset, len);
    let from = offset + shard_payload_at(len);
    let flipped = flaky::plant(
        &path,
        from,
        from + u64::from(len),
        flaky::Hit::Flip,
        Some(1),
    );
    let r = s.pass(NOW).await;
    assert!(r.tasks.is_empty(), "every group whole: {:?}", r.tasks);
    s.engine
        .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
        .unwrap();
    let end = wait_end(&s, disk).await;
    assert!(
        end.status.starts_with("failed"),
        "the window went on past a needle it could not decide about: {end:?}"
    );
    let file = format!("v{:08x}.dat", volume_of(&path));
    assert!(
        end.status.contains(&file),
        "the error names no file: {end:?}"
    );
    assert_eq!(
        (stuck.fired(), again.fired(), flipped.fired()),
        (2, 2, 1),
        "the window's two reads, the policy's look (wrong), the second round's two reads"
    );
    drop((stuck, again, flipped));
    let after: BTreeSet<u32> = s
        .store
        .volumes(disk)
        .await
        .unwrap()
        .iter()
        .map(|v| v.id)
        .collect();
    assert_eq!(
        after, before,
        "an old volume went, or a half-written one stayed"
    );
    assert_eq!(
        load(&s.store.paths(disk).unwrap().0).unwrap().unwrap().bad,
        0
    );
    assert!(s.store.has_disk(disk), "back in service as it was");
    every_live_shard_reads(&s, &live, disk, "after the failed window").await;
}

/// `n` strays on `disk` - position 0 of chunks of their own, written to a disk their group does not
/// place them on, so the volumes (64 KiB, about fifteen needles each) seal as they fill - and where each
/// one that lies in a SEALED volume is: its key, its volume file, its offset and its payload's length.
/// [`compact`] reads a disk and its index, not a group, so a test that calls it needs no gate.
async fn strays_in_the_sealed_volumes_of(
    s: &Stage0,
    disk: DiskId,
    n: u32,
) -> Vec<(ShardKey, PathBuf, u64, u32)> {
    for i in 0..n {
        let c = chunk(20_000 + i);
        put_on(s, &c, 0, disk, &c.shards[0]).await;
    }
    let sealed: BTreeSet<u32> = s
        .store
        .volumes(disk)
        .await
        .unwrap()
        .iter()
        .filter(|v| v.sealed)
        .map(|v| v.id)
        .collect();
    let mut out = Vec::new();
    for i in 0..n {
        let c = chunk(20_000 + i);
        let (path, offset, len) = s.store.locate(disk, &skey(&c, 0)).await.unwrap();
        if sealed.contains(&volume_of(&path)) {
            out.push((skey(&c, 0), path, offset, len));
        }
    }
    out
}

/// X-NODE3-L-3, X-DELTA-INTEGRITY3-9 (a), the window's guard: a window that meets MORE unreadable needles
/// than the take-out cap ([`volume::TAKE_OUT_MAX`]: the one number the writer's cap and this guard share)
/// is a rotting disk or a cable that is out, and nothing is unlisted wholesale - the window is given up
/// naming the first file, every old volume stays as it was (the half-written new ones are gone), no
/// shard is taken out and the policy never makes a look. At the cap itself the window finishes and
/// unlists exactly those. The test calls `compact`, the window the job runs, on a detached disk, so 129
/// stuck needles need no gate that is whole (a group of strays has none). RED by the guard removed: the 129
/// are unlisted, the window is done and the old volumes are gone; by `>=` for `>`: the 128 stop the window.
#[tokio::test]
async fn x_node3_l_3_a_window_with_more_unreadable_needles_than_the_take_out_cap_is_given_up_and_unlists_none(
) {
    let cap = usize::try_from(volume::TAKE_OUT_MAX).unwrap();
    for (stuck, given_up) in [(cap, false), (cap + 1, true)] {
        let s = Stage0::with_volume(64 * 1024);
        let disk: DiskId = 1;
        let needles = strays_in_the_sealed_volumes_of(&s, disk, 190).await;
        assert!(
            needles.len() > cap + 1,
            "setup: {} needles in sealed volumes",
            needles.len()
        );
        // the first `stuck` needles fail every read but their walk's header read
        let planted: Vec<flaky::Planted> = needles
            .iter()
            .take(stuck)
            .map(|(_, path, offset, len)| a_needle_the_disk_will_not_read(path, *offset, *len))
            .collect();
        let spec = s.store.spec(disk).unwrap();
        let (dir, index_path) = s.store.paths(disk).unwrap();
        let cfg = s.store.config();
        let before = volume_numbers(&dir).unwrap();
        drop(s.store.detach(disk));
        let w = Work {
            disk,
            shard_dir: dir.clone(),
            index_path,
            cfg,
            job: job(false),
            faults: Arc::new(Faults::default()),
            label: "d".into(),
            ask: AskDelete::always(),
        };
        let mut f = file(*before.last().unwrap(), None);
        let outcome = compact(&w, &mut f);
        let pauses = flaky::pauses(&dir);
        drop(planted);
        s.store.attach(&spec).unwrap();
        let held = s
            .store
            .peek(disk, needles.iter().map(|n| n.0).collect())
            .await
            .unwrap();
        let listed = held
            .iter()
            .filter(|h| matches!(h, Held::Live { .. }))
            .count();
        if given_up {
            let why = outcome.expect_err(
                "the window went on past more unreadable needles than the take-out cap",
            );
            assert!(
                why.contains(&format!("{stuck} shards of the window")),
                "{why}"
            );
            assert!(why.contains("no old volume is deleted"), "{why}");
            assert_eq!(
                f.bad, 0,
                "a shard was taken out of a window that was given up"
            );
            assert!(
                pauses.is_empty(),
                "the policy made looks for a window it gave up: {pauses:?}"
            );
            assert_eq!(
                volume_numbers(&dir).unwrap(),
                before,
                "an old volume went, or a half-written one stayed"
            );
            assert_eq!(listed, needles.len(), "a shard lost its row");
            assert!(f.window.is_none(), "the window is still named");
        } else {
            assert_eq!(
                outcome,
                Ok(Status::Done),
                "the window stopped at the cap itself"
            );
            assert_eq!(f.bad, u64::try_from(stuck).unwrap());
            assert_eq!(
                pauses,
                vec![volume::UNREAD_GAP, volume::UNREAD_GAP],
                "one pause for the whole window"
            );
            assert_eq!(
                listed,
                needles.len() - stuck,
                "exactly the unreadable needles were unlisted"
            );
        }
    }
}

/// One tick of the night schedule: the disk the night chooses ([`night_choice`], with the memory of
/// the failed jobs it has told), started as the loop starts it.
async fn tick(
    s: &Stage0,
    t: i64,
    none: &BTreeSet<DiskId>,
    told: &mut BTreeSet<(DiskId, i64)>,
) -> Option<DiskId> {
    let sealed = sealed_bytes(&s.store).await;
    let disk = night_choice(&s.store, UnixSecs::new(t), &sealed, none, told)?;
    s.engine
        .start_compaction(s.store.clone(), &s.map, 1, disk, t)
        .unwrap();
    Some(disk)
}

/// X-DELTA-NODE3-2, the schedule: the night loop (every 10 minutes inside its window) picked the disk
/// with the most dead bytes, a window of it failed, nothing was reclaimed, and at the next tick the
/// same disk was the one with the most dead bytes again - all night, every night, each run with the
/// disk out of service, and no other disk of the server ever compacted. The job file already holds
/// what the night needs (status, when it ended, why): a disk whose last job FAILED within a day is
/// left for a later night, the failure is told once (an Error event with the job's own words, which
/// name the file), and the NEXT disk is taken. Here the first pick's window fails for real (a disk
/// that hands a needle over once and fails it again), the second tick takes another disk, the third
/// another still, one event is told for the one failed job, and a day after the failure the disk is
/// a disk like any other and is compacted. RED by the fix reverted: the second tick takes the first
/// disk again.
#[tokio::test]
async fn x_delta_node3_2_a_schedule_run_twice_takes_the_next_disk_after_a_failed_window() {
    let s = Stage0::with_volume(64 * 1024);
    let live = half_deleted(&s).await;
    let r = s.pass(NOW).await;
    assert!(r.tasks.is_empty(), "every group whole: {:?}", r.tasks);
    let none = BTreeSet::new();
    let mut told = BTreeSet::new();
    let sealed = sealed_bytes(&s.store).await;
    let first = night_pick(&sealed, &none).expect("a disk over the threshold");
    let (_, _, path, offset, len) = a_live_shard_in_a_sealed_volume(&s, &live, first).await;
    let plans = a_needle_that_fails_reads_whole_and_fails_again(&path, offset, len);
    // the first tick takes the disk with the most dead bytes, and its window fails
    assert_eq!(tick(&s, NOW, &none, &mut told).await, Some(first));
    let end = wait_end(&s, first).await;
    assert!(end.status.starts_with("failed"), "{end:?}");
    assert!(told.is_empty(), "nothing failed before the first tick");
    // the job ended ten minutes before the next tick, as it does in the night
    let (dir, _) = s.store.paths(first).unwrap();
    let mut file = load(&dir).unwrap().unwrap();
    assert_eq!(file.status, Status::Failed);
    file.ended_at = Some(NOW - 600);
    save(&dir, &file).unwrap();
    // the second tick takes ANOTHER disk
    s.pass(NOW).await;
    let sealed = sealed_bytes(&s.store).await;
    assert_eq!(
        night_pick(&sealed, &none),
        Some(first),
        "setup: the failed disk is still the one with the most dead bytes"
    );
    let second = tick(&s, NOW, &none, &mut told).await.expect("a pick");
    assert_ne!(
        second, first,
        "the night took the disk whose window had just failed"
    );
    assert_eq!(
        told,
        [(first, NOW - 600)].into_iter().collect(),
        "the failed job is told once"
    );
    assert_eq!(wait_end(&s, second).await.status, "done");
    // the third tick: not the failed disk either, and no second event for the one failed job
    s.pass(NOW + 600).await;
    if let Some(third) = tick(&s, NOW + 600, &none, &mut told).await {
        assert_ne!(third, first);
        assert_eq!(wait_end(&s, third).await.status, "done");
    }
    assert_eq!(told.len(), 1, "one event for one failed job");
    drop(plans);
    // a day after the failure: a disk like any other, compacted now
    let later = NOW + 86_400;
    s.pass(later).await;
    assert_eq!(
        tick(&s, later, &none, &mut told).await,
        Some(first),
        "the failed disk was left for good"
    );
    assert_eq!(wait_end(&s, first).await.status, "done");
    every_live_shard_reads(&s, &live, first, "after its night").await;
}

/// The disks that have a compaction job (running or the last one since start).
fn compacted(s: &Stage0) -> BTreeSet<DiskId> {
    (1..=12u32)
        .filter(|d| s.engine.compaction(*d).is_some())
        .collect()
}

/// X-DELTA-INTEGRITY3-10: `schedule_loop` itself, the loop a node runs, driven pass by pass with a
/// clock of the test's own ([`PgHost`]): the pass that sees a disk whose window failed leaves it for the
/// next disk and does not come back to it before a day has passed. The finding: the schedule was
/// pinned through `night_choice` only (`x_delta_node3_2_a_schedule_run_twice...`), so a change that made the
/// loop call `night_pick` again, or dropped its memory of the failed jobs, left every test green and
/// brought back the all-night loop on a disk whose window fails (X-DELTA-NODE3-2: the same disk
/// every ten minutes, each run with the disk out of service). RED by the loop calling `night_pick(&sealed,
/// &damaged_disks)` for `night_choice`: the third pass starts a second job on the failed disk.
#[tokio::test]
async fn x_delta_integrity3_10_the_night_loop_takes_the_next_disk_after_a_failed_window_and_the_failed_one_a_day_later(
) {
    let s = Stage0::with_volume(64 * 1024);
    let live = half_deleted(&s).await;
    let t0 = crate::util::now();
    let host = s.host(t0, 600);
    let sealed = sealed_bytes(&s.store).await;
    let first = night_pick(&sealed, &BTreeSet::new()).expect("a disk over the threshold");
    // the window of the disk with the most dead bytes fails: its needle is handed over once, fails again
    let (_, _, path, offset, len) = a_live_shard_in_a_sealed_volume(&s, &live, first).await;
    let plans = a_needle_that_fails_reads_whole_and_fails_again(&path, offset, len);
    // the users are idle (it is night): the engine's run loop tells the budgets so
    s.engine.budgets.set_active(false);
    let looper = tokio::spawn(schedule_loop(host.clone()));
    // pass 1: the restart's resume pass (no job was interrupted): nothing is started
    s.pass(host.at() + 600).await;
    host.pass().await;
    assert!(compacted(&s).is_empty(), "{:?}", compacted(&s));
    // pass 2: the night's first start is the disk with the most dead bytes, and its window fails
    s.pass(host.at() + 600).await;
    host.pass().await;
    assert_eq!(compacted(&s), [first].into_iter().collect());
    let end = wait_end(&s, first).await;
    assert!(end.status.starts_with("failed"), "{end:?}");
    let failed_run = end.started_at;
    // pass 3, ten minutes later: ANOTHER disk, and the failed one is not started again
    s.pass(host.at() + 600).await;
    host.pass().await;
    let started = compacted(&s);
    assert_eq!(
        started.len(),
        2,
        "the night did not take the next disk: {started:?}"
    );
    let second = *started.iter().find(|d| **d != first).unwrap();
    assert_eq!(wait_end(&s, second).await.status, "done");
    assert_eq!(
        s.engine.compaction(first).unwrap().started_at,
        failed_run,
        "the night started the disk whose window had just failed again"
    );
    // the cable is back, a day passes: the failed disk is a disk like any other, compacted now
    drop(plans);
    host.advance(86_400);
    s.pass(host.at() + 600).await;
    host.pass().await;
    let again = wait_end(&s, first).await;
    assert_eq!(again.status, "done", "{again:?}");
    assert_ne!(
        again.started_at, failed_run,
        "the failed disk was left for good"
    );
    looper.abort();
    every_live_shard_reads(&s, &live, first, "after its night").await;
}

/// X-NODE3-L-2: the shards a compaction window takes out of a disk's index - here one it unlists because the
/// disk would not hand it over in any look - count toward the disk's weekly count of bad needles, the
/// count the drain rule reads, like the ones a scrub finds. The job's windows told nobody: the engine
/// holds no record of the disks, so a disk that was compacted and meanwhile unlisted shards stayed
/// under the drain limit for as long as only compactions found them. The count reaches the node's
/// record through the scrub's loop (`scrub_loop`, the loop a node runs, on a stage), once: what the
/// compaction took out is not found again by the scrub that follows it. RED by the job not telling its
/// shards (`taken_out` never added or never noted): the record stays at 0.
#[tokio::test]
async fn x_node3_l_2_the_shards_a_compaction_unlists_reach_the_weekly_count_of_bad_needles_through_the_scrub_loop(
) {
    let s = Stage0::with_volume(64 * 1024);
    let live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    let (_, _, path, offset, len) = a_live_shard_in_a_sealed_volume(&s, &live, disk).await;
    let planted = a_needle_the_disk_will_not_read(&path, offset, len);
    let r = s.pass(NOW).await;
    assert!(r.tasks.is_empty(), "every group whole: {:?}", r.tasks);
    s.engine
        .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
        .unwrap();
    assert_eq!(wait_end(&s, disk).await.status, "done");
    drop(planted);
    let (dir, _) = s.store.paths(disk).unwrap();
    assert_eq!(
        load(&dir).unwrap().unwrap().bad,
        1,
        "setup: the window unlisted the shard"
    );
    let label = s
        .store
        .stats()
        .into_iter()
        .find(|d| d.disk == disk)
        .unwrap()
        .label;
    let host = s.host(NOW, 10);
    assert_eq!(host.life.scrub_bad_of(&label), 0, "setup: nothing told yet");
    let looper = tokio::spawn(crate::s3d::pg::scrub_loop(host.clone()));
    host.pass().await;
    assert_eq!(
        host.life.scrub_bad_of(&label),
        1,
        "the shard the compaction unlisted is not in the disk's weekly count"
    );
    // told once: the scrub that follows the compaction finds nothing of it, and the tally is empty
    host.pass().await;
    host.pass().await;
    looper.abort();
    assert_eq!(host.life.scrub_bad_of(&label), 1, "counted again");
    assert_eq!(s.engine.scrub.take_bad(disk), 0, "the tally was not taken");
}

/// X-DELTA-NODE3-2: which failed jobs the night leaves a disk for: one that FAILED within a day (an
/// aborted or finished one is not a failure; a failure a day old or older is not recent), and a stamp
/// in the future - a clock that stepped back - is stale, never fresh.
#[test]
fn x_delta_node3_2_only_a_job_that_failed_within_a_day_is_recent() {
    let job = |status: Status, ended_at: Option<i64>| JobFile {
        v: 1,
        started_at: NOW - 1000,
        status,
        stop_at: 0,
        bytes_total: 0,
        bytes_done: 0,
        verified: 0,
        bad: 0,
        window: None,
        ended_at,
        why: None,
        abandoned: 0,
    };
    let at = |t: i64| UnixSecs::<NodeClock>::new(t);
    let day = FAILED_SKIP.to_i64();
    assert_eq!(
        failed_recently(&job(Status::Failed, Some(NOW - 600)), at(NOW)),
        Some(NOW - 600)
    );
    assert_eq!(
        failed_recently(&job(Status::Failed, Some(NOW - day + 1)), at(NOW)),
        Some(NOW - day + 1),
        "just inside the day"
    );
    assert_eq!(
        failed_recently(&job(Status::Failed, Some(NOW - day)), at(NOW)),
        None
    );
    assert_eq!(
        failed_recently(&job(Status::Failed, Some(NOW + 60)), at(NOW)),
        None
    );
    assert_eq!(failed_recently(&job(Status::Failed, None), at(NOW)), None);
    for status in [Status::Done, Status::Aborted, Status::Running] {
        assert_eq!(
            failed_recently(&job(status, Some(NOW - 600)), at(NOW)),
            None,
            "{status:?}"
        );
    }
}

/// X-DELTA-NODE2-1, the control at the same size: a needle whose bytes come back wrong on both
/// reads IS bad on the disk - counted, taken out to be rebuilt, the job done - as before.
#[tokio::test]
async fn x_delta_node2_1_a_needle_that_reads_bad_twice_is_still_counted_bad_and_taken_out() {
    let s = Stage0::with_volume(64 * 1024);
    let live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    let (i, pos, path, offset, len) = a_live_shard_in_a_sealed_volume(&s, &live, disk).await;
    let size = usize::try_from(shard_needle_size(len)).unwrap();
    let planted = flaky::plant_sized(&path, offset, offset + 1, size, flaky::Hit::Flip, None);
    let r = s.pass(NOW).await;
    assert!(r.tasks.is_empty(), "every group whole: {:?}", r.tasks);
    s.engine
        .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
        .unwrap();
    let end = wait_end(&s, disk).await;
    assert_eq!(end.status, "done");
    assert!(planted.fired() >= 1, "the fault did not fire");
    drop(planted);
    let (dir, _) = s.store.paths(disk).unwrap();
    assert_eq!(load(&dir).unwrap().unwrap().bad, 1);
    assert_eq!(
        read(&s, disk, &live[i], pos).await,
        None,
        "a shard bad on the device twice was moved"
    );
}

/// A characterization, not the RED of a fix (X-DELTA-INTEGRITY3-14: the first doc of this test narrated a
/// defect and a fix the diff of cbbe0aaf1 does not contain - its message says "NOT a defect", and
/// `index.rs` changed one doc line there). What the window does with a shard it counts bad - one whose
/// bytes failed their checks on two reads - is what `relocate` and `forget_volumes` did before and do
/// now: the window's index commit marks the row dead and moves the group's digest, the old volume's
/// file is deleted and its rows are forgotten, so the position reads as ABSENT (`Held::Absent`) and the
/// next pass rebuilds it at its home. It must not read as a DELETED shard (`Held::Dead`: the heal leaves
/// a home that holds a deleted shard alone, "a shard that was deleted there must not come back", and the
/// chunk would stay at 5 of 6 for good). The test passes on the code before cbbe0aaf1 too; it pins the
/// property the compaction's "taken out to be rebuilt" rests on.
#[tokio::test]
async fn x_delta_integrity3_14_a_shard_the_window_counted_bad_reads_as_absent_and_is_rebuilt_by_the_next_pass(
) {
    let s = Stage0::with_volume(64 * 1024);
    let live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    let (i, pos, path, offset, len) = a_live_shard_in_a_sealed_volume(&s, &live, disk).await;
    let size = usize::try_from(shard_needle_size(len)).unwrap();
    let planted = flaky::plant_sized(&path, offset, offset + 1, size, flaky::Hit::Flip, None);
    let r = s.pass(NOW).await;
    assert!(r.tasks.is_empty(), "every group whole: {:?}", r.tasks);
    s.engine
        .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
        .unwrap();
    let end = wait_end(&s, disk).await;
    assert_eq!(end.status, "done");
    drop(planted);
    let (dir, _) = s.store.paths(disk).unwrap();
    assert_eq!(load(&dir).unwrap().unwrap().bad, 1);
    assert_eq!(read(&s, disk, &live[i], pos).await, None, "taken out");
    let held = s.store.peek(disk, vec![skey(&live[i], pos)]).await.unwrap();
    assert_eq!(
        held[0],
        Held::Absent,
        "the position must read as absent - a deleted shard (`Held::Dead`) is left alone by the repair"
    );
    let r = s.pass(NOW).await;
    let rebuilt: u64 = r
        .healed
        .iter()
        .filter(|(pg, _)| *pg == live[i].pg)
        .map(|(_, h)| h.rebuilt)
        .sum();
    assert_eq!(rebuilt, 1, "the position was not rebuilt: {:?}", r.healed);
    assert_eq!(
        read(&s, disk, &live[i], pos).await.as_deref(),
        Some(&live[i].shards[usize::from(pos)][..])
    );
}

/// X-DELTA-NODE2-1, the window's own scan: it walks a volume's headers to list the live shards and
/// stopped at the first header that did not decode; every live row after it was "not reached" and
/// counted bad - dropped, and the old file deleted with them. One header read wrong - here twice,
/// the walk's own second look included - cut a whole volume's worth of shards out. Those rows are
/// read whole like every other, and only a needle that fails on the device is bad: here none is.
/// RED by the fix reverted: every live shard of that volume after the header gone.
#[tokio::test]
async fn x_delta_node2_1_a_header_the_windows_scan_reads_wrong_does_not_condemn_the_rest_of_the_volume(
) {
    let s = Stage0::with_volume(64 * 1024);
    let live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    let sealed: BTreeSet<u32> = s
        .store
        .volumes(disk)
        .await
        .unwrap()
        .iter()
        .filter(|v| v.sealed)
        .map(|v| v.id)
        .collect();
    // the live shard with the lowest offset of the first sealed volume that holds two or more
    let mut by_volume: std::collections::BTreeMap<u32, Vec<(u64, PathBuf)>> = Default::default();
    for c in &live {
        let p = s.placement(c.pg);
        for pos in 0..6u8 {
            if p.disks[pos as usize] != disk {
                continue;
            }
            let (path, offset, _) = s.store.locate(disk, &skey(c, pos)).await.unwrap();
            let v = volume_of(&path);
            if sealed.contains(&v) {
                by_volume.entry(v).or_default().push((offset, path));
            }
        }
    }
    let (v, mut shards) = by_volume
        .into_iter()
        .find(|(_, shards)| shards.len() >= 2)
        .expect("a sealed volume with two live shards");
    shards.sort();
    let (offset, path) = shards[0].clone();
    let planted = flaky::plant(&path, offset, offset + 1, flaky::Hit::Flip, Some(2));
    let r = s.pass(NOW).await;
    assert!(r.tasks.is_empty(), "every group whole: {:?}", r.tasks);
    s.engine
        .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
        .unwrap();
    let end = wait_end(&s, disk).await;
    assert_eq!(end.status, "done", "volume {v}");
    let (dir, _) = s.store.paths(disk).unwrap();
    assert_eq!(
        load(&dir).unwrap().unwrap().bad,
        0,
        "rows the walk did not reach were counted bad"
    );
    every_live_shard_reads(&s, &live, disk, "after the window").await;
    assert!(planted.fired() >= 1, "the walk's header read did not fail");
}

/// X-DELTA-NODE5-2, the window. An I/O error on a needle's HEADER page was an `Err` of the window's scan
/// (`live_items`), so the job ended `Failed` at the first window that held the volume, the night
/// schedule left the disk for a day and tried it again the next one: the disk's dead bytes were never
/// reclaimed. The scan ends at the page now - the rows from there on are `unreached`, and every row is
/// read whole - and the row of the needle whose header the disk will not hand over is judged by the one
/// policy, three looks from the device, 30 s apart, and UNLISTED: the window finishes, the old volumes
/// are replaced (the needle's bytes go with the old file), every other live shard reads, and the next
/// pass rebuilds the position at its home. Every other plant of the unlisting policy covers a payload;
/// here the first byte of the needle fails every read that starts there: the scan's header read, the
/// window's read of the whole needle and the policy's looks. RED by the fix reverted: the job fails
/// with the error of the read and no volume is replaced.
#[tokio::test]
async fn x_delta_node5_2_a_window_that_meets_a_needle_header_the_disk_will_not_read_finishes_and_unlists_the_shard(
) {
    let s = Stage0::with_volume(64 * 1024);
    let live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    let old: BTreeSet<u32> = s
        .store
        .volumes(disk)
        .await
        .unwrap()
        .iter()
        .filter(|v| v.sealed)
        .map(|v| v.id)
        .collect();
    let (i, pos, path, offset, _) = a_live_shard_in_a_sealed_volume(&s, &live, disk).await;
    let planted = flaky::plant(&path, offset, offset + 1, flaky::Hit::Eio, None);
    let r = s.pass(NOW).await;
    assert!(r.tasks.is_empty(), "every group whole: {:?}", r.tasks);
    s.engine
        .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
        .unwrap();
    let end = wait_end(&s, disk).await;
    assert_eq!(
        end.status, "done",
        "the window stopped at a header page the disk will not hand over: {end:?}"
    );
    let (dir, _) = s.store.paths(disk).unwrap();
    assert_eq!(
        flaky::pauses(&dir),
        vec![volume::UNREAD_GAP, volume::UNREAD_GAP],
        "the policy waited between its looks, once for the window"
    );
    // the scan's two header reads, the window's two reads of the needle, the policy's two looks
    assert!(planted.fired() >= 4, "fired {}", planted.fired());
    drop(planted);
    let file = load(&dir).unwrap().unwrap();
    assert_eq!(
        file.bad, 1,
        "the unlisted shard is taken out with the bad ones"
    );
    let after = s.store.volumes(disk).await.unwrap();
    assert!(
        after.iter().all(|v| !old.contains(&v.id)),
        "the old volumes are replaced"
    );
    let held = s.store.peek(disk, vec![skey(&live[i], pos)]).await.unwrap();
    assert_eq!(held[0], Held::Absent, "its row went");
    // every other live shard of the disk reads: nothing behind the page was condemned
    for (j, c) in live.iter().enumerate() {
        let p = s.placement(c.pg);
        for q in 0..6u8 {
            if p.disks[usize::from(q)] != disk || (j, q) == (i, pos) {
                continue;
            }
            assert_eq!(
                read(&s, disk, c, q).await.as_deref(),
                Some(&c.shards[usize::from(q)][..]),
                "shard {q} of a chunk of group {}",
                c.pg
            );
        }
    }
    // and the group rebuilds the unlisted position at its home
    let r = s.pass(NOW).await;
    let rebuilt: u64 = r
        .healed
        .iter()
        .filter(|(pg, _)| *pg == live[i].pg)
        .map(|(_, h)| h.rebuilt)
        .sum();
    assert_eq!(rebuilt, 1, "{:?}", r.healed);
    assert_eq!(
        read(&s, disk, &live[i], pos).await.as_deref(),
        Some(&live[i].shards[usize::from(pos)][..])
    );
}

/// X-DELTA-NODE5-3 (a): the window's cap of [`volume::TAKE_OUT_MAX`] shards taken out counted only the
/// needles the disk would not hand over (`unread`); the needles whose bytes failed their checks on two
/// reads (`bad`) were uncapped. A controller or a bus that corrupts what it hands over - the very case
/// the writer's own cap exists for ("every read fails its check, the bytes are intact on the disk") -
/// made every needle of a window of up to 200,000 shards `bad`: the commit dropped every row and
/// `settle` deleted every old volume, and the group rebuilt the whole window from five others, which may
/// sit behind the same controller. Both kinds count now, together: at the cap itself the window finishes
/// and takes those out; one more - or every needle of the window - and it is given up naming the first
/// file and the one past the cap, every old volume as it was, no row dropped, and the job's file counts
/// none (the counts move with the commit). The window is the one the job runs (`compact`, on a detached
/// disk: 190 strays need no gate that is whole). RED by the old guard (`unread` only): the 129 flipped
/// needles are all dropped and the old volumes deleted, and a mixed window of 100 flipped and 29
/// unreadable ones is done.
#[tokio::test]
async fn x_delta_node5_3_a_window_with_more_shards_failing_their_checks_than_the_take_out_cap_is_given_up_and_deletes_nothing(
) {
    let cap = usize::try_from(volume::TAKE_OUT_MAX).unwrap();
    // (flipped, unreadable, whether the window is given up); `usize::MAX` flips every needle there is
    for (flipped, unreadable, given_up) in [
        (cap, 0, false),
        (cap + 1, 0, true),
        (cap / 2, cap / 2 + 1, true),
        (usize::MAX, 0, true),
    ] {
        let s = Stage0::with_volume(64 * 1024);
        let disk: DiskId = 1;
        let needles = strays_in_the_sealed_volumes_of(&s, disk, 190).await;
        assert!(
            needles.len() > cap + 1,
            "setup: {} needles in sealed volumes",
            needles.len()
        );
        let flipped = flipped.min(needles.len());
        // the first `flipped` needles fail their checks on every read of the whole needle (the walk's
        // header read is another size and passes); the next `unreadable` fail every read but the walk's
        let mut planted: Vec<flaky::Planted> = Vec::new();
        for (_, path, offset, len) in needles.iter().take(flipped) {
            let size = usize::try_from(shard_needle_size(*len)).unwrap();
            planted.push(flaky::plant_sized(
                path,
                *offset,
                *offset + 1,
                size,
                flaky::Hit::Flip,
                None,
            ));
        }
        for (_, path, offset, len) in needles.iter().skip(flipped).take(unreadable) {
            planted.push(a_needle_the_disk_will_not_read(path, *offset, *len));
        }
        let taken = flipped + unreadable;
        let spec = s.store.spec(disk).unwrap();
        let (dir, index_path) = s.store.paths(disk).unwrap();
        let cfg = s.store.config();
        let before = volume_numbers(&dir).unwrap();
        drop(s.store.detach(disk));
        let w = Work {
            disk,
            shard_dir: dir.clone(),
            index_path,
            cfg,
            job: job(false),
            faults: Arc::new(Faults::default()),
            label: "d".into(),
            ask: AskDelete::always(),
        };
        let mut f = file(*before.last().unwrap(), None);
        let outcome = compact(&w, &mut f);
        let pauses = flaky::pauses(&dir);
        // the reads the window made of the shards that fail their checks (two each: the read and the one from the
        // device): the window stops at the first one past the cap, it does not read on to its end (X-DELTA-NODE6-4)
        let fired: u32 = planted.iter().map(flaky::Planted::fired).sum();
        let counted = w.job.failed_checks.load(Ordering::Relaxed);
        drop(planted);
        s.store.attach(&spec).unwrap();
        let held = s
            .store
            .peek(disk, needles.iter().map(|n| n.0).collect())
            .await
            .unwrap();
        let listed = held
            .iter()
            .filter(|h| matches!(h, Held::Live { .. }))
            .count();
        let what = format!("{flipped} flipped, {unreadable} unreadable");
        if given_up {
            let why = outcome.expect_err(&format!(
                "{what}: the window went on past more shards than the take-out cap"
            ));
            // the window stops at the first shard past the cap: it counts the 129th, however many more there are
            assert!(
                why.contains(&format!("{} shards of the window", taken.min(cap + 1))),
                "{what}: {why}"
            );
            assert_eq!(
                counted,
                u64::try_from(taken.min(cap + 1)).unwrap(),
                "{what}: the weekly count of bad needles is told the shards of the window that was given up"
            );
            if flipped == needles.len() {
                assert_eq!(
                    fired,
                    u32::try_from(2 * (cap + 1)).unwrap(),
                    "{what}: the window read on past the 129th shard that failed its checks"
                );
            }
            assert!(why.contains("more than the 128"), "{what}: {why}");
            assert!(why.contains("the one past the cap"), "{what}: {why}");
            assert!(why.contains("no old volume is deleted"), "{what}: {why}");
            assert_eq!(
                f.bad, 0,
                "{what}: the job's file counted shards of a window that was given up"
            );
            assert!(
                pauses.is_empty(),
                "{what}: the policy made looks for a window it gave up: {pauses:?}"
            );
            assert_eq!(
                volume_numbers(&dir).unwrap(),
                before,
                "{what}: an old volume went, or a half-written one stayed"
            );
            assert_eq!(listed, needles.len(), "{what}: a shard lost its row");
            assert!(f.window.is_none(), "{what}: the window is still named");
        } else {
            assert_eq!(
                counted, 0,
                "{what}: a finished window told the weekly count nothing of its own (the commit does)"
            );
            assert_eq!(
                outcome,
                Ok(Status::Done),
                "{what}: the window stopped at the cap itself"
            );
            assert_eq!(f.bad, u64::try_from(taken).unwrap(), "{what}");
            assert_eq!(
                listed,
                needles.len() - taken,
                "{what}: exactly the shards that failed their checks were taken out"
            );
        }
    }
}

/// X-DELTA-NODE5-4, the compaction after an index was rebuilt over an unlisted shard. The shard S was
/// unlisted (the disk would not hand its needle N over; the row dropped, N left in its volume) and
/// written again (the fresh needle M, in the volume that takes appends); then the disk's index was lost
/// and rebuilt from the volumes - N's volume is not among the two newest, so the rebuild does not read it.
/// The row pointed at N and counted M dead: the window then read N, could not read it, and unlisted the
/// shard a second time, while the readable copy M stayed dead in a volume the next window drops. The row
/// is M's now (the later needle that reads takes it): the window does not read N at all - it is dead
/// bytes in a volume that goes - nothing is taken out, and S still reads. The index is restored from a copy
/// that predates the unlisting in the second case. The window is the one the job runs (`compact` on a
/// detached disk). RED by the fix reverted: `bad` is 1, the shard is absent.
#[tokio::test]
async fn x_delta_node5_4_the_next_compaction_keeps_the_fresh_needle_of_a_shard_whose_index_was_rebuilt_over_its_unlisting(
) {
    for copy in [false, true] {
        let s = Stage0::with_volume(64 * 1024);
        let disk: DiskId = 1;
        let c = chunk(30_000);
        let k = skey(&c, 0);
        let blake3 = *blake3::hash(&c.shards[0]).as_bytes();
        // S first on the disk, then enough strays to seal a few volumes (about fifteen needles each)
        put_on(&s, &c, 0, disk, &c.shards[0]).await;
        for i in 0..60u32 {
            let x = chunk(30_001 + i);
            put_on(&s, &x, 0, disk, &x.shards[0]).await;
        }
        if copy {
            s.store.copy_index(disk).await.unwrap();
        }
        let (path_n, offset_n, len) = s.store.locate(disk, &k).await.unwrap();
        assert!(
            s.store
                .unlist_at(disk, &k, blake3, (volume_of(&path_n), offset_n))
                .await
                .unwrap(),
            "copy {copy}: the unlisting found no row"
        );
        put_on(&s, &c, 0, disk, &c.shards[0]).await;
        let (path_m, offset_m, _) = s.store.locate(disk, &k).await.unwrap();
        assert_ne!((path_m.clone(), offset_m), (path_n.clone(), offset_n));
        // the old needle cannot be read: its payload (a look at it) and every whole-needle read of it
        let (from, size) = (
            offset_n + shard_payload_at(len),
            usize::try_from(shard_needle_size(len)).unwrap(),
        );
        let payload = flaky::plant(&path_n, from, from + u64::from(len), flaky::Hit::Eio, None);
        let whole =
            flaky::plant_sized(&path_n, offset_n, offset_n + 1, size, flaky::Hit::Eio, None);
        // the disk's index lost: its files gone, the disk opened again
        let spec = s.store.spec(disk).unwrap();
        let (dir, index_path) = s.store.paths(disk).unwrap();
        drop(s.store.detach(disk));
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", index_path.display()));
        }
        s.store.attach(&spec).unwrap();
        let opened = s
            .store
            .stats()
            .into_iter()
            .find(|d| d.disk == disk)
            .unwrap()
            .opened;
        assert_eq!(
            opened,
            if copy {
                crate::s3d::store::shard::Opened::FromCopy
            } else {
                crate::s3d::store::shard::Opened::Rebuilt
            },
            "copy {copy}"
        );
        let (path2, offset2, _) = s.store.locate(disk, &k).await.unwrap();
        assert_eq!(
            (path2, offset2),
            (path_m.clone(), offset_m),
            "copy {copy}: the row points at the old needle N, which the disk will not read"
        );
        // the window the job runs
        let (dir_now, index_now) = s.store.paths(disk).unwrap();
        assert_eq!(dir_now, dir);
        let cfg = s.store.config();
        let before = volume_numbers(&dir).unwrap();
        drop(s.store.detach(disk));
        let w = Work {
            disk,
            shard_dir: dir.clone(),
            index_path: index_now,
            cfg,
            job: job(false),
            faults: Arc::new(Faults::default()),
            label: "d".into(),
            ask: AskDelete::always(),
        };
        let mut f = file(*before.last().unwrap(), None);
        let outcome = compact(&w, &mut f);
        drop((payload, whole));
        s.store.attach(&spec).unwrap();
        assert_eq!(outcome, Ok(Status::Done), "copy {copy}");
        assert_eq!(
            f.bad, 0,
            "copy {copy}: the window took the shard out: it read the old needle, which is not the row's"
        );
        let held = s.store.peek(disk, vec![k]).await.unwrap();
        assert!(
            matches!(held[0], Held::Live { .. }),
            "copy {copy}: {:?}",
            held[0]
        );
        assert_eq!(
            read(&s, disk, &c, 0).await.as_deref(),
            Some(&c.shards[0][..]),
            "copy {copy}: the shard does not read after the window"
        );
    }
}

/// X-DELTA-NODE5-9, the window: a window deletes the old file with every needle it did not read, so a
/// needle it could not look at because the SERVER ran short of file descriptors (the reader and the writer
/// of the same store never count that as the disk's error) must not be judged by the policy as the disk's
/// failing looks: it was unlisted and went with its old volume. Now the window is given up, naming the
/// file and the shortage, every old volume stays as it was, nothing is taken out, the disk is back in
/// service and every live shard reads. (a) the window's own two reads of a needle meet a shortage - and
/// nothing after them does: only the window's own arm for a shortage gives it up, a look of the policy
/// would read the needle whole; (b) the window's two reads fail with EIO and the
/// policy's looks meet a shortage. The control at the same size - EIO on every look - is
/// `x_delta_node3_2_a_needle_the_disk_will_not_hand_over_is_unlisted_and_the_window_finishes`. RED by the
/// shortage read as the disk's failing look: the window finishes, `bad` is 1 and the shard is gone.
#[tokio::test]
async fn x_delta_node5_9_a_window_that_meets_a_shortage_of_the_server_is_given_up_and_deletes_nothing(
) {
    for policy_looks in [false, true] {
        let s = Stage0::with_volume(64 * 1024);
        let live = half_deleted(&s).await;
        let disk = busiest(&s).await;
        let before: BTreeSet<u32> = s
            .store
            .volumes(disk)
            .await
            .unwrap()
            .iter()
            .map(|v| v.id)
            .collect();
        let (_, _, path, offset, len) = a_live_shard_in_a_sealed_volume(&s, &live, disk).await;
        let end = offset + shard_needle_size(len);
        let planted: Vec<flaky::Planted> = if policy_looks {
            // the walk's header read passes, the window's two reads fail with EIO, every look after them
            // meets a shortage
            vec![
                flaky::plant_after(&path, offset, end, flaky::Hit::Eio, 1, Some(2)),
                flaky::plant_after(&path, offset, end, flaky::Hit::Emfile, 1, None),
            ]
        } else {
            // the walk's header read passes and the window's two reads of the needle - the first, and the one
            // from the device - meet a shortage; the fault is used up then, so a look of the policy would read the
            // needle whole: only the window's own arm for a shortage can give the window up here
            vec![flaky::plant_after(
                &path,
                offset,
                end,
                flaky::Hit::Emfile,
                1,
                Some(2),
            )]
        };
        let r = s.pass(NOW).await;
        assert!(r.tasks.is_empty(), "every group whole: {:?}", r.tasks);
        s.engine
            .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
            .unwrap();
        let ended = wait_end(&s, disk).await;
        assert!(
            ended.status.starts_with("failed"),
            "policy looks {policy_looks}: the window went on past a needle the server could not look at: {ended:?}"
        );
        assert!(
            ended.status.contains("short of file descriptors"),
            "policy looks {policy_looks}: {ended:?}"
        );
        let file = format!("v{:08x}.dat", volume_of(&path));
        assert!(
            ended.status.contains(&file),
            "policy looks {policy_looks}: the error names no file: {ended:?}"
        );
        assert!(
            planted.iter().all(|p| p.fired() >= 1),
            "the faults did not fire"
        );
        drop(planted);
        let after: BTreeSet<u32> = s
            .store
            .volumes(disk)
            .await
            .unwrap()
            .iter()
            .map(|v| v.id)
            .collect();
        assert_eq!(
            after, before,
            "policy looks {policy_looks}: an old volume went, or a half-written one stayed"
        );
        let (dir, _) = s.store.paths(disk).unwrap();
        assert_eq!(
            load(&dir).unwrap().unwrap().bad,
            0,
            "policy looks {policy_looks}: a shard was taken out for a shortage of the server's"
        );
        assert!(s.store.has_disk(disk), "back in service as it was");
        every_live_shard_reads(&s, &live, disk, "after the failed window").await;
    }
}

/// X-DELTA-NODE6-3: the window's own pair of reads. A needle whose FIRST read fails with an I/O error and whose read from
/// the device then comes back WRONG was taken out with its row and its old file deleted on that one wrong read, where the
/// scrub needs two wrong reads from the device before it voids and NODE5-3 made the policy's own arm ask once more. A
/// cable that fails one read and flips a bit in the next is a disk that is not itself: it is a doubt for the policy's look
/// now (one pause), read again from the device like one that read whole, and MOVED when the look reads it whole - nothing
/// is taken out, every live shard reads. RED by the old arm: `bad` is 1, there is no pause and the shard is gone.
#[tokio::test]
async fn x_delta_node6_3_a_needle_whose_first_read_fails_and_whose_read_from_the_device_is_wrong_is_a_doubt_and_moved_when_the_look_reads_it_whole(
) {
    let s = Stage0::with_volume(64 * 1024);
    let live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    let (_, _, path, offset, len) = a_live_shard_in_a_sealed_volume(&s, &live, disk).await;
    let size = usize::try_from(shard_needle_size(len)).unwrap();
    // the window's first read of the whole needle fails; its second read, from the device, comes back with a bit
    // flipped (the walk's header read is a smaller read and passes; so does the policy's look, another size)
    let failed = flaky::plant_sized(&path, offset, offset + 1, size, flaky::Hit::Eio, Some(1));
    let flipped = flaky::plant_sized(&path, offset, offset + 1, size, flaky::Hit::Flip, Some(1));
    let r = s.pass(NOW).await;
    assert!(r.tasks.is_empty(), "every group whole: {:?}", r.tasks);
    s.engine
        .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
        .unwrap();
    let end = wait_end(&s, disk).await;
    assert_eq!(end.status, "done", "{end:?}");
    assert_eq!(
        (failed.fired(), flipped.fired()),
        (1, 1),
        "the window's first read failed and its second came back wrong"
    );
    let (dir, _) = s.store.paths(disk).unwrap();
    assert_eq!(
        flaky::pauses(&dir),
        vec![volume::UNREAD_GAP],
        "a doubt: the policy made its one look after one pause"
    );
    assert_eq!(
        load(&dir).unwrap().unwrap().bad,
        0,
        "a shard that read wrong at ONE read after an error was taken out"
    );
    drop((failed, flipped));
    every_live_shard_reads(&s, &live, disk, "after the window").await;
}

/// X-DELTA-NODE6-3, the other arm: the needle that failed once and read wrong once reads wrong at the policy's look too and
/// at both reads of the second round - wrong reads that all returned bytes, which is the disk's word - and is taken out with
/// the old volume's rows as a shard that fails its checks twice always was: counted, its row gone, its group rebuilds it.
#[tokio::test]
async fn x_delta_node6_3_a_needle_that_reads_wrong_at_every_look_after_the_error_is_taken_out_with_the_bad_ones(
) {
    let s = Stage0::with_volume(64 * 1024);
    let live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    let (i, pos, path, offset, len) = a_live_shard_in_a_sealed_volume(&s, &live, disk).await;
    let size = usize::try_from(shard_needle_size(len)).unwrap();
    let failed = flaky::plant_sized(&path, offset, offset + 1, size, flaky::Hit::Eio, Some(1));
    // every read of the whole needle that comes back is wrong: the window's second read, and the second round's two
    let wrong = flaky::plant_sized(&path, offset, offset + 1, size, flaky::Hit::Flip, None);
    // and the policy's look at the payload
    let from = offset + shard_payload_at(len);
    let at_the_look = flaky::plant(
        &path,
        from,
        from + u64::from(len),
        flaky::Hit::Flip,
        Some(1),
    );
    let r = s.pass(NOW).await;
    assert!(r.tasks.is_empty(), "every group whole: {:?}", r.tasks);
    s.engine
        .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
        .unwrap();
    let end = wait_end(&s, disk).await;
    assert_eq!(end.status, "done", "{end:?}");
    assert_eq!(failed.fired(), 1);
    assert_eq!(
        wrong.fired(),
        3,
        "the window's second read and the second round's two"
    );
    assert_eq!(at_the_look.fired(), 1);
    drop((failed, wrong, at_the_look));
    let (dir, _) = s.store.paths(disk).unwrap();
    assert_eq!(load(&dir).unwrap().unwrap().bad, 1, "taken out");
    let held = s.store.peek(disk, vec![skey(&live[i], pos)]).await.unwrap();
    assert_eq!(held[0], Held::Absent, "its row went with the old volume's");
    assert_eq!(read(&s, disk, &live[i], pos).await, None);
    let r = s.pass(NOW).await;
    let rebuilt: u64 = r
        .healed
        .iter()
        .filter(|(pg, _)| *pg == live[i].pg)
        .map(|(_, h)| h.rebuilt)
        .sum();
    assert_eq!(rebuilt, 1, "{:?}", r.healed);
    every_live_shard_reads(&s, &live, disk, "after the window").await;
}

/// X-DELTA-NODE6-4: a controller that corrupts what it hands over made a window of up to 200,000 shards fail its checks;
/// the window read them ALL (twice each) before it looked at the count, was given up with an Info event nobody reads, and
/// came back every night. The loop stops at the 129th shard that fails (its reads are counted in the cap test above), the
/// shards that failed count toward the disk's weekly count of bad needles (the drain rule sees a disk that corrupts), and
/// the SECOND night in a row the window is given up it is paged: a `disk_attention` event (class Paged), refreshed
/// every night after. Through the engine: two jobs of one disk, the plants of every volume file of the disk flip every read
/// of it (the walk's header reads end the walk, every row is read whole and fails its checks), and the job's file carries
/// the count of nights across them. RED by the old loop: no count of the weekly tally, no `abandoned`, no page.
#[tokio::test]
async fn x_delta_node6_4_a_window_given_up_on_two_nights_in_a_row_is_counted_for_the_weekly_tally_and_paged(
) {
    let s = Stage0::with_volume(64 * 1024);
    for c in &chunks(360) {
        write(&s, c, &[]).await;
    }
    let disk = busiest(&s).await;
    let (dir, _) = s.store.paths(disk).unwrap();
    let numbers = volume_numbers(&dir).unwrap();
    assert!(numbers.len() >= 3, "setup: volumes to compact: {numbers:?}");
    // every read of the disk's volumes comes back with a bit flipped
    let planted: Vec<flaky::Planted> = numbers
        .iter()
        .map(|n| flaky::plant(&volume_path(&dir, *n), 0, u64::MAX, flaky::Hit::Flip, None))
        .collect();
    let night = |at: i64| {
        let s = &s;
        async move {
            let r = s.pass(at).await;
            assert!(r.tasks.is_empty(), "every group whole: {:?}", r.tasks);
            crate::util::logging::tap();
            s.engine
                .start_compaction(s.store.clone(), &s.map, 1, disk, at)
                .unwrap();
            let end = wait_end(s, disk).await;
            (end, crate::util::logging::tapped())
        }
    };
    let paged = |events: &[crate::util::logging::Event]| {
        events.iter().filter(|e| e.kind == "disk_attention").count()
    };
    assert_eq!(
        s.engine.scrub.take_bad(disk),
        0,
        "setup: nothing counted yet"
    );
    // night one: given up, counted once, not paged (a failed night is the schedule's to retry)
    let (end, events) = night(NOW).await;
    assert!(
        end.status.starts_with("failed") && end.status.contains("more than the 128"),
        "{end:?}"
    );
    let file = load(&dir).unwrap().unwrap();
    assert_eq!((file.abandoned, file.bad), (1, 0), "{file:?}");
    assert_eq!(paged(&events), 0, "one night is no page: {events:?}");
    assert_eq!(
        s.engine.scrub.take_bad(disk),
        u64::from(volume::TAKE_OUT_MAX) + 1,
        "the shards of the window that was given up count toward the weekly tally"
    );
    // night two: the same window again - paged
    let (end, events) = night(NOW + 86_400).await;
    assert!(end.status.starts_with("failed"), "{end:?}");
    let file = load(&dir).unwrap().unwrap();
    assert_eq!(file.abandoned, 2, "{file:?}");
    assert_eq!(
        paged(&events),
        1,
        "the second night in a row is paged: {events:?}"
    );
    let said = events
        .iter()
        .find(|e| e.kind == "disk_attention")
        .expect("the event");
    assert_eq!(said.level, log::Level::Error);
    assert!(
        said.message.contains("2 nights in a row"),
        "{}",
        said.message
    );
    drop(planted);
    // the disk is back in service as it was, and a finished window ends the run of nights
    assert!(s.store.has_disk(disk));
    let (end, events) = night(NOW + 2 * 86_400).await;
    assert_eq!(end.status, "done", "{end:?}");
    assert_eq!(
        load(&dir).unwrap().unwrap().abandoned,
        0,
        "a finished job ends the nights"
    );
    assert_eq!(paged(&events), 0);
}

/// A job is asked for, and one runs already, when a dispute comes up. RED when old volumes go in either case. `yes` is how
/// many times the job hears that it may delete before it hears that it may not: the first time is before the copying,
/// the second time after it.
#[tokio::test]
async fn during_a_dispute_no_compaction_removes_a_volume() {
    for yes in [0, 1] {
        let s = Stage0::with_volume(64 * 1024);
        let live = half_deleted(&s).await;
        let disk = busiest(&s).await;
        let before = s.store.volumes(disk).await.unwrap();
        let spec = s.store.spec(disk).unwrap();
        let (dir, ix) = s.store.paths(disk).unwrap();
        let cfg = s.store.config();
        drop(s.store.detach(disk));
        let files = volume_numbers(&dir).unwrap();
        let asked = Arc::new(AtomicU64::new(0));
        let seen = asked.clone();
        let w = Work {
            disk,
            shard_dir: dir.clone(),
            index_path: ix,
            cfg,
            job: job(false),
            faults: Arc::new(Faults::default()),
            label: "d".into(),
            ask: AskDelete::of(move || {
                if seen.fetch_add(1, Ordering::Relaxed) < yes {
                    MayDelete::Yes
                } else {
                    MayDelete::No(crate::s3d::store::shard::a_dispute())
                }
            }),
        };
        let stop = before.iter().map(|v| v.id).max().unwrap();
        let why = compact(&w, &mut file(stop, None)).unwrap_err();
        assert!(why.contains("no old volume is removed now"), "{why}");
        assert_eq!(asked.load(Ordering::Relaxed), yes + 1);
        assert_eq!(volume_numbers(&dir).unwrap(), files);
        s.store.attach(&spec).unwrap();
        assert_eq!(s.store.volumes(disk).await.unwrap(), before);
        for c in &live {
            let homes = s.placement(c.pg).disks;
            for pos in (0..6u8).filter(|pos| homes[usize::from(*pos)] == disk) {
                let got = read(&s, disk, c, pos).await;
                assert_eq!(got.as_deref(), Some(&c.shards[usize::from(pos)][..]));
            }
        }
    }
}

/// RED when a job starts during a dispute: it takes the disk out of service and can then do nothing.
#[tokio::test]
async fn no_compaction_starts_during_a_dispute() {
    let switch = crate::s3d::store::shard::Switch::default();
    let s = Stage0::asking(64 * 1024, 1, switch.ask());
    let _live = half_deleted(&s).await;
    let disk = busiest(&s).await;
    s.pass(NOW).await;
    switch.begin();
    let start = || {
        s.engine
            .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
    };
    let why = start().unwrap_err();
    assert!(why.contains("nothing is deleted now"), "{why}");
    switch.settle();
    start().unwrap();
    assert_eq!(wait_end(&s, disk).await.status, "done");
}

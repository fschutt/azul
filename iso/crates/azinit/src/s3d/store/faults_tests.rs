//! The fault layer on its own, against real files, and against the volume and the store that call
//! it. Each test injects one kind of fault the way a dying disk shows it and checks what lands on
//! disk and what the caller is told.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use azlin_proto::units::ByteSize;
use bytes::Bytes;

use super::*;
use crate::s3d::store::volume::{self, Volume};
use crate::s3d::store::{Admission, Store, StoreError};

fn file_in(dir: &Path, name: &str) -> (PathBuf, File) {
    let path = dir.join(name);
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .unwrap();
    (path, f)
}

fn read_all(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

fn only(fault: DiskFault) -> Faults {
    let faults = Faults::default();
    faults.set("d0", fault);
    faults
}

#[test]
fn with_no_fault_set_every_hook_passes_through() {
    let dir = tempfile::tempdir().unwrap();
    let (path, f) = file_in(dir.path(), "v00000001.dat");
    let faults = Faults::default();
    faults.write_at("d0", &path, &f, 0, b"hello").unwrap();
    faults.write_at("d0", &path, &f, 5, b" world").unwrap();
    faults.sync("d0", &path, &f).unwrap();
    assert_eq!(read_all(&path), b"hello world");
    assert!(faults.read_fault("d0", &path, 0, 11).is_none());
    assert!(faults.io_delay("d0").is_none());
    assert!(faults.write_error("d0").is_none() && faults.read_error("d0").is_none());
    for p in CRASH_POINTS {
        faults.crash_point(p).unwrap();
    }
    assert!(faults.power_cut(&PowerCut::default()).is_empty());
}

#[test]
fn an_eio_range_fails_only_the_ios_that_touch_it() {
    let dir = tempfile::tempdir().unwrap();
    let (path, f) = file_in(dir.path(), "v00000001.dat");
    let (other, f2) = file_in(dir.path(), "v00000002.dat");
    let bad = EioRule {
        ranges: vec![(4096, 8192)],
        ..Default::default()
    };
    let faults = only(DiskFault {
        read_eio: Some(bad.clone()),
        write_eio: Some(EioRule {
            volume: Some("v00000001.dat".into()),
            ..bad
        }),
        ..Default::default()
    });
    assert!(
        faults.read_fault("d0", &path, 0, 4096).is_none(),
        "the sector before"
    );
    let e = faults
        .read_fault("d0", &path, 4000, 200)
        .expect("a read that overlaps the bad range");
    assert_eq!(
        e.raw_os_error(),
        Some(5),
        "EIO, as a real bad sector answers"
    );
    assert!(
        faults.read_fault("d0", &path, 8192, 4096).is_none(),
        "the sector after"
    );
    assert!(
        faults.read_fault("d1", &path, 4096, 1).is_none(),
        "another disk"
    );
    faults.write_at("d0", &path, &f, 0, &[1u8; 4096]).unwrap();
    let w = faults
        .write_at("d0", &path, &f, 4096, &[1u8; 10])
        .unwrap_err();
    assert_eq!(w.raw_os_error(), Some(5));
    assert_eq!(
        read_all(&path).len(),
        4096,
        "nothing of the failed write landed"
    );
    faults
        .write_at("d0", &other, &f2, 4096, &[1u8; 10])
        .expect("the write rule names one volume only");
}

#[test]
fn a_rate_of_eio_is_the_same_for_the_same_seed() {
    let pattern = |seed: u64| -> Vec<bool> {
        let faults = only(DiskFault {
            read_eio: Some(EioRule {
                per_million: 200_000,
                ..Default::default()
            }),
            seed,
            ..Default::default()
        });
        (0..200u64)
            .map(|i| {
                faults
                    .read_fault("d0", Path::new("v00000001.dat"), i * 4096, 4096)
                    .is_some()
            })
            .collect()
    };
    let a = pattern(7);
    assert_eq!(a, pattern(7), "the same seed fails the same reads");
    assert_ne!(a, pattern(8), "another seed fails others");
    let n = a.iter().filter(|x| **x).count();
    assert!(
        (20..=70).contains(&n),
        "about a fifth of 200 reads fail: {n}"
    );
}

#[test]
fn latency_has_its_base_jitter_and_spikes_and_stays_under_the_cap() {
    let faults = only(DiskFault {
        latency: Some(Latency {
            base_ms: Millis::new(10),
            jitter_ms: Millis::new(5),
            spike_per_million: 100_000,
            spike_ms: Millis::new(500),
        }),
        seed: 3,
        ..Default::default()
    });
    let ds: Vec<u64> = (0..500)
        .map(|_| faults.io_delay("d0").unwrap().as_millis() as u64)
        .collect();
    assert!(ds.iter().all(|d| *d >= 10), "never below the base");
    let plain = ds.iter().filter(|d| **d <= 15).count();
    assert!(plain > 300, "most I/Os within base + jitter: {plain}");
    let spikes = ds.iter().filter(|d| **d >= 510).count();
    assert!(
        (20..=90).contains(&spikes),
        "about a tenth are spikes: {spikes}"
    );
    faults.set(
        "d0",
        DiskFault {
            latency: Some(Latency {
                base_ms: Millis::new(u64::MAX),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    assert_eq!(
        faults.io_delay("d0"),
        Some(MAX_DELAY_MS.to_duration()),
        "a delay never blocks a disk thread for longer than the cap"
    );
}

#[test]
fn a_slow_then_dead_disk_gets_slower_and_then_fails_every_io() {
    let dir = tempfile::tempdir().unwrap();
    let (path, f) = file_in(dir.path(), "v00000001.dat");
    let faults = only(DiskFault {
        slow_then_dead: Some(SlowThenDead {
            start_ms: Millis::new(1),
            step_ms: Millis::new(10),
            every: 2,
            dead_after: 6,
        }),
        ..Default::default()
    });
    let ms: Vec<u64> = (0..6)
        .map(|_| {
            faults
                .io_delay("d0")
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0)
        })
        .collect();
    assert_eq!(ms, vec![1, 11, 11, 21, 21, 31], "slower every second I/O");
    assert!(
        faults.io_delay("d0").is_none(),
        "the seventh I/O finds it dead"
    );
    assert!(faults.read_fault("d0", &path, 0, 1).is_some(), "reads fail");
    assert!(
        faults.write_at("d0", &path, &f, 0, b"x").is_err(),
        "writes fail"
    );
    assert!(
        faults.write_error("d0").is_some(),
        "the store's own checks see it"
    );
    assert!(faults.read_error("d0").is_some());
}

#[test]
fn a_lying_fsync_loses_everything_after_the_last_real_sync_at_the_power_cut() {
    let dir = tempfile::tempdir().unwrap();
    let (path, f) = file_in(dir.path(), "v00000001.dat");
    let faults = Faults::default();
    faults.write_at("d0", &path, &f, 0, &[1u8; 4096]).unwrap();
    faults.sync("d0", &path, &f).unwrap();
    faults.set(
        "d0",
        DiskFault {
            lying_fsync: true,
            ..Default::default()
        },
    );
    faults
        .write_at("d0", &path, &f, 4096, &[2u8; 4096])
        .unwrap();
    faults
        .sync("d0", &path, &f)
        .expect("the lying disk says the sync worked");
    faults
        .write_at("d0", &path, &f, 8192, &[3u8; 4096])
        .unwrap();
    assert_eq!(
        std::fs::metadata(&path).unwrap().len(),
        12288,
        "all in the page cache"
    );
    let cuts = faults.power_cut(&PowerCut::default());
    assert_eq!(cuts.len(), 1, "{cuts:?}");
    let c = &cuts[0];
    assert_eq!(
        (c.synced.get(), c.was.get(), c.now.get()),
        (4096, 12288, 4096)
    );
    assert!(c.error.is_none());
    assert_eq!(
        read_all(&path),
        vec![1u8; 4096],
        "only what a real sync covered"
    );
}

#[test]
fn a_power_cut_takes_only_the_writes_no_sync_covered() {
    let dir = tempfile::tempdir().unwrap();
    let (synced, f1) = file_in(dir.path(), "v00000001.dat");
    let (open, f2) = file_in(dir.path(), "v00000002.dat");
    let faults = Faults::default();
    faults.set_track_unsynced(true);
    faults
        .write_at("d0", &synced, &f1, 0, &[1u8; 4096])
        .unwrap();
    faults.sync("d0", &synced, &f1).unwrap();
    faults.write_at("d0", &open, &f2, 0, &[1u8; 4096]).unwrap();
    faults.sync("d0", &open, &f2).unwrap();
    faults
        .write_at("d0", &open, &f2, 4096, &[2u8; 4096])
        .unwrap();
    let cuts = faults.power_cut(&PowerCut::default());
    assert_eq!(cuts.len(), 1, "the synced file is not touched: {cuts:?}");
    assert_eq!(read_all(&synced), vec![1u8; 4096]);
    assert_eq!(
        read_all(&open),
        vec![1u8; 4096],
        "the write after the sync is gone"
    );
}

#[test]
fn a_torn_power_cut_keeps_a_sector_aligned_part_of_the_tail_with_garbage_at_its_end() {
    let cut = |seed: u64| {
        let dir = tempfile::tempdir().unwrap();
        let (path, f) = file_in(dir.path(), "v00000001.dat");
        let faults = Faults::default();
        faults.write_at("d0", &path, &f, 0, &[1u8; 4096]).unwrap();
        faults.sync("d0", &path, &f).unwrap();
        faults.set(
            "d0",
            DiskFault {
                lying_fsync: true,
                ..Default::default()
            },
        );
        faults
            .write_at("d0", &path, &f, 4096, &vec![2u8; 65536])
            .unwrap();
        let cuts = faults.power_cut(&PowerCut {
            torn_tail: true,
            seed,
        });
        (cuts[0].now.get(), read_all(&path))
    };
    let (now, bytes) = cut(5);
    assert!(
        (4096..=4096 + 65536).contains(&now) && now % 512 == 0,
        "a sector boundary inside the unsynced tail: {now}"
    );
    assert_eq!(bytes.len() as u64, now);
    assert_eq!(
        &bytes[..4096],
        &[1u8; 4096][..],
        "the synced part is intact"
    );
    assert_eq!(cut(5), (now, bytes), "the same seed tears the same way");
    // TESTREVIEW27 faults_tests.rs:316: the torn sector is checked on a cut that kept part of
    // the tail (the check sat behind `if now > 4096`, so a cut at 4096 checked nothing): the
    // kept tail before the last sector is the written bytes, the last sector is not
    let seed = (0..256u64)
        .find(|s| cut(*s).0 >= 4096 + 1024)
        .expect("a seed whose cut keeps more than a sector of the tail");
    let (now, bytes) = cut(seed);
    let now = now as usize;
    assert!(now > 4096 + 512 && now.is_multiple_of(512), "{now}");
    assert_eq!(bytes.len(), now);
    assert!(
        bytes[4096..now - 512].iter().all(|b| *b == 2),
        "seed {seed}: the kept tail is the written bytes"
    );
    assert_ne!(
        &bytes[now - 512..],
        &[2u8; 512][..],
        "seed {seed}: the last sector is torn"
    );
}

#[test]
fn a_torn_write_leaves_a_prefix_on_disk_and_fails() {
    let dir = tempfile::tempdir().unwrap();
    let (path, f) = file_in(dir.path(), "v00000001.dat");
    let faults = only(DiskFault {
        torn_write: Some(TornWrite {
            after_writes: 1,
            keep_bytes: Some(ByteSize::new(100)),
            crash: false,
        }),
        ..Default::default()
    });
    faults.write_at("d0", &path, &f, 0, &[1u8; 4096]).unwrap();
    let e = faults
        .write_at("d0", &path, &f, 4096, &[2u8; 4096])
        .unwrap_err();
    assert_eq!(e.raw_os_error(), Some(5), "{e}");
    assert_eq!(
        read_all(&path).len(),
        4096 + 100,
        "the second write is torn"
    );
    faults
        .write_at("d0", &path, &f, 8192, &[3u8; 10])
        .expect("one torn write, then whole ones again");
}

#[test]
fn a_torn_write_with_a_crash_stops_the_disk_in_a_test() {
    let dir = tempfile::tempdir().unwrap();
    let (path, f) = file_in(dir.path(), "v00000001.dat");
    let faults = only(DiskFault {
        torn_write: Some(TornWrite {
            after_writes: 0,
            keep_bytes: Some(ByteSize::new(100)),
            crash: true,
        }),
        ..Default::default()
    });
    let e = faults
        .write_at("d0", &path, &f, 0, &[1u8; 4096])
        .unwrap_err();
    assert!(e.to_string().contains("simulated crash"), "{e}");
    assert_eq!(read_all(&path).len(), 100);
    assert!(
        faults.write_at("d0", &path, &f, 100, b"x").is_err(),
        "nothing more reaches a crashed disk"
    );
}

#[test]
fn a_misdirected_write_lands_elsewhere_and_reports_success() {
    let dir = tempfile::tempdir().unwrap();
    let (path, f) = file_in(dir.path(), "v00000001.dat");
    let faults = only(DiskFault {
        misdirected: Some(Misdirect {
            every: 2,
            shift_bytes: ByteSize::new(4096),
            backward: true,
        }),
        ..Default::default()
    });
    faults.write_at("d0", &path, &f, 0, &[1u8; 4096]).unwrap();
    faults
        .write_at("d0", &path, &f, 4096, &[2u8; 4096])
        .expect("the disk acknowledges the write");
    assert_eq!(
        read_all(&path),
        vec![2u8; 4096],
        "the second write clobbered the first and never reached its own place"
    );
}

#[test]
fn a_flipped_write_puts_other_bytes_on_disk_than_it_was_given() {
    let dir = tempfile::tempdir().unwrap();
    let (path, f) = file_in(dir.path(), "v00000001.dat");
    let faults = only(DiskFault {
        bitflip_writes: 1,
        ..Default::default()
    });
    faults.write_at("d0", &path, &f, 0, &[0u8; 4096]).unwrap();
    let ones: u32 = read_all(&path).iter().map(|b| b.count_ones()).sum();
    assert_eq!(ones, 1, "exactly one bit differs");
    faults
        .write_at("d0", &path, &f, 4096, &[0u8; 4096])
        .unwrap();
    let ones: u32 = read_all(&path).iter().map(|b| b.count_ones()).sum();
    assert_eq!(ones, 1, "the count is used up: the second write is whole");
    assert_eq!(faults.snapshot()["d0"].bitflip_writes, 0);
}

#[test]
fn the_disk_fills_after_its_byte_budget() {
    let dir = tempfile::tempdir().unwrap();
    let (path, f) = file_in(dir.path(), "v00000001.dat");
    let faults = only(DiskFault {
        enospc_after_bytes: Some(ByteSize::new(10_000)),
        ..Default::default()
    });
    faults.write_at("d0", &path, &f, 0, &[1u8; 4096]).unwrap();
    faults
        .write_at("d0", &path, &f, 4096, &[1u8; 4096])
        .unwrap();
    let e = faults
        .write_at("d0", &path, &f, 8192, &[1u8; 4096])
        .unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::StorageFull, "{e}");
    faults
        .write_at("d0", &path, &f, 8192, &[1u8; 1000])
        .expect("a smaller write still fits the budget");
}

#[test]
fn a_vanishing_disk_cuts_the_write_in_flight_and_fails_every_io_after() {
    let dir = tempfile::tempdir().unwrap();
    let (path, f) = file_in(dir.path(), "v00000001.dat");
    let faults = only(DiskFault {
        vanish_after_writes: Some(1),
        ..Default::default()
    });
    faults.write_at("d0", &path, &f, 0, &[1u8; 4096]).unwrap();
    let e = faults
        .write_at("d0", &path, &f, 4096, &[2u8; 4096])
        .unwrap_err();
    assert_eq!(e.raw_os_error(), Some(19), "ENODEV: {e}");
    assert_eq!(
        read_all(&path).len(),
        4096 + 2048,
        "half of the write in flight landed"
    );
    assert!(faults.read_fault("d0", &path, 0, 10).is_some());
    assert!(faults.sync("d0", &path, &f).is_err());
    let e = faults.write_error("d0").unwrap();
    assert_eq!(
        e.kind(),
        io::ErrorKind::NotFound,
        "the store sees a removed disk"
    );
    assert!(faults.snapshot()["d0"].removed, "and /admin/status says so");
}

#[test]
fn a_crash_point_fires_after_its_count_and_only_once() {
    let faults = Faults::default();
    let unknown = faults.arm_crash(CrashArm {
        point: "no_such_point".into(),
        after: 0,
    });
    assert!(unknown.is_err(), "unknown points are refused");
    faults
        .arm_crash(CrashArm {
            point: "after_fsync".into(),
            after: 2,
        })
        .unwrap();
    assert!(faults.crash_point("after_append").is_ok(), "another point");
    assert!(faults.crash_point("after_fsync").is_ok());
    assert!(faults.crash_point("after_fsync").is_ok());
    let e = faults.crash_point("after_fsync").unwrap_err();
    assert!(e.to_string().contains("after_fsync"), "{e}");
    assert!(
        faults.crash_point("after_fsync").is_ok(),
        "disarmed once fired"
    );
}

#[test]
fn clear_heals_every_disk_and_disarms_everything() {
    let dir = tempfile::tempdir().unwrap();
    let (path, f) = file_in(dir.path(), "v00000001.dat");
    let faults = only(DiskFault {
        removed: true,
        lying_fsync: true,
        ..Default::default()
    });
    faults.set_track_unsynced(true);
    faults
        .arm_crash(CrashArm {
            point: "before_append".into(),
            after: 0,
        })
        .unwrap();
    faults.clear();
    faults.write_at("d0", &path, &f, 0, b"ok").unwrap();
    faults.crash_point("before_append").unwrap();
    assert!(faults.snapshot().is_empty());
    assert!(
        faults.power_cut(&PowerCut::default()).is_empty(),
        "nothing tracked"
    );
}

#[test]
fn a_volume_written_through_a_torn_write_reopens_at_its_last_whole_needle() {
    let dir = tempfile::tempdir().unwrap();
    let faults = Faults::default();
    let mut v = Volume::open_or_create(dir.path(), false, 1).unwrap();
    let o1 = v.append_via([1; 16], b"first", 0, &faults, "d0").unwrap();
    v.sync_via(&faults, "d0").unwrap();
    faults.set(
        "d0",
        DiskFault {
            torn_write: Some(TornWrite {
                after_writes: 0,
                keep_bytes: Some(ByteSize::new(70)),
                crash: false,
            }),
            ..Default::default()
        },
    );
    assert!(v
        .append_via([2; 16], &[7u8; 9000], 0, &faults, "d0")
        .is_err());
    drop(v);
    faults.clear();
    let v = Volume::open_or_create(dir.path(), false, 1).unwrap();
    assert_eq!(v.len, volume::needle_size(5), "the torn needle is cut off");
    let path = volume::volume_path(dir.path(), false, 1);
    let first = volume::read_needle(&path, o1, 5, blake3::hash(b"first").as_bytes()).unwrap();
    assert_eq!(first, b"first");
}

#[test]
fn after_a_failed_partial_write_the_next_needle_takes_its_place() {
    let dir = tempfile::tempdir().unwrap();
    let faults = only(DiskFault {
        torn_write: Some(TornWrite {
            after_writes: 1,
            keep_bytes: Some(ByteSize::new(100)),
            crash: false,
        }),
        ..Default::default()
    });
    let mut v = Volume::open_or_create(dir.path(), false, 1).unwrap();
    v.append_via([1; 16], b"first", 0, &faults, "d0").unwrap();
    assert!(v.append_via([2; 16], b"torn", 0, &faults, "d0").is_err());
    let o3 = v.append_via([3; 16], b"third", 0, &faults, "d0").unwrap();
    assert_eq!(
        o3,
        volume::needle_size(5),
        "the torn bytes are overwritten, not skipped"
    );
    v.sync_via(&faults, "d0").unwrap();
    drop(v);
    let v = Volume::open_or_create(dir.path(), false, 1).unwrap();
    assert_eq!(
        v.len,
        2 * volume::needle_size(5),
        "both whole needles survive a reopen"
    );
}

/// A misdirected write puts a whole, valid needle where another one was and leaves a hole where
/// it should have gone. Recovery may cut a torn tail, but it must never drop the intact needles
/// that follow a damaged one in the middle of a volume: their receipts were signed.
#[test]
fn a_misdirected_write_in_the_middle_of_a_volume_costs_only_the_needles_it_hit() {
    let dir = tempfile::tempdir().unwrap();
    let size = volume::needle_size(5000);
    let faults = only(DiskFault {
        misdirected: Some(Misdirect {
            every: 5,
            shift_bytes: ByteSize::new(3 * size as u64),
            backward: true,
        }),
        ..Default::default()
    });
    let mut v = Volume::open_or_create(dir.path(), false, 1).unwrap();
    let mut offsets = Vec::new();
    for i in 0..6u8 {
        offsets.push(v.append_via([i; 16], &[i; 5000], 0, &faults, "d0").unwrap());
    }
    v.sync_via(&faults, "d0").unwrap();
    drop(v);
    faults.clear();
    let v = Volume::open_or_create(dir.path(), false, 1).unwrap();
    assert_eq!(v.len, 6 * size, "the volume keeps its length");
    let path = volume::volume_path(dir.path(), false, 1);
    let read = |i: usize| {
        let b = [i as u8; 5000];
        volume::read_needle(&path, offsets[i], 5000, blake3::hash(&b).as_bytes())
    };
    for i in [0usize, 2, 3, 5] {
        assert!(read(i).is_ok(), "needle {i} was not hit");
    }
    assert!(
        read(1).is_err(),
        "needle 1 was overwritten: a checksum error, never other bytes"
    );
    assert!(read(4).is_err(), "needle 4 never reached its place");
}

#[tokio::test]
async fn the_store_answers_a_bad_sector_with_an_io_error_never_with_other_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(
        &[dir.path().join("azlin-data0")],
        1 << 20,
        Admission::for_node(1, true),
    )
    .unwrap();
    let data = Bytes::from(vec![9u8; 6000]);
    let loc = store.put_piece([4; 16], data.clone(), false).await.unwrap();
    store.faults.set(
        "azlin-data0",
        DiskFault {
            read_eio: Some(EioRule {
                ranges: vec![(loc.offset + 100, loc.offset + 101)],
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    match store.get_piece(&loc).await {
        Err(StoreError::Io(e)) => assert_eq!(e.raw_os_error(), Some(5), "{e}"),
        other => panic!("expected EIO, got {other:?}"),
    }
    store.faults.clear();
    assert_eq!(
        store.get_piece(&loc).await.unwrap(),
        data,
        "the sector reads again"
    );
}

#[tokio::test]
async fn a_disk_that_dies_slowly_is_marked_failed_and_writes_go_to_the_next_disk() {
    let dir = tempfile::tempdir().unwrap();
    let disks = [
        dir.path().join("azlin-data0"),
        dir.path().join("azlin-data1"),
    ];
    let store = Store::open(&disks, 1 << 20, Admission::for_node(1, true)).unwrap();
    store.faults.set(
        "azlin-data0",
        DiskFault {
            slow_then_dead: Some(SlowThenDead {
                start_ms: Millis::new(1),
                step_ms: Millis::new(1),
                every: 1,
                dead_after: 2,
            }),
            ..Default::default()
        },
    );
    let data = Bytes::from(vec![1u8; 1000]);
    let mut on = Vec::new();
    for i in 0..6u8 {
        on.push(
            store
                .put_piece([i; 16], data.clone(), false)
                .await
                .unwrap()
                .disk,
        );
    }
    let failed = store.failed_disks();
    assert_eq!(failed, vec!["azlin-data0".to_string()], "{on:?}");
    assert!(
        on.iter().rev().take(3).all(|d| d == "azlin-data1"),
        "{on:?}"
    );
}

#[tokio::test]
async fn a_torn_write_fails_the_piece_and_the_store_writes_it_on_another_disk() {
    let dir = tempfile::tempdir().unwrap();
    let disks = [
        dir.path().join("azlin-data0"),
        dir.path().join("azlin-data1"),
    ];
    let store = Store::open(&disks, 1 << 20, Admission::for_node(1, true)).unwrap();
    let torn = DiskFault {
        torn_write: Some(TornWrite {
            after_writes: 0,
            keep_bytes: Some(ByteSize::new(10)),
            crash: false,
        }),
        ..Default::default()
    };
    // TESTREVIEW27 (faults_tests.rs:682): with both disks torn only the error path ran. Only the
    // first disk tears: the piece lands on the second and reads back whole.
    store.faults.set("azlin-data0", torn.clone());
    let data: Bytes = (0..3000u32)
        .map(|i| (i % 251) as u8)
        .collect::<Vec<u8>>()
        .into();
    let loc = store
        .put_piece([1; 16], data.clone(), false)
        .await
        .expect("the torn write fails over to the other disk");
    assert_eq!(
        store.failed_disks(),
        vec!["azlin-data0".to_string()],
        "the torn write fired on data0 and marked it failed"
    );
    assert_eq!(loc.disk, "azlin-data1", "written on the other disk");
    let back = store.get_piece(&loc).await.expect("it reads back");
    assert_eq!(back, data, "byte for byte");
    // both disks torn: nothing is left to take it
    let dir2 = tempfile::tempdir().unwrap();
    let disks2 = [
        dir2.path().join("azlin-data0"),
        dir2.path().join("azlin-data1"),
    ];
    let both = Store::open(&disks2, 1 << 20, Admission::for_node(1, true)).unwrap();
    for label in ["azlin-data0", "azlin-data1"] {
        both.faults.set(label, torn.clone());
    }
    let r = both.put_piece([1; 16], data.clone(), false).await;
    assert!(r.is_err(), "both disks tore their first write: {r:?}");
    assert_eq!(
        both.failed_disks().len(),
        2,
        "a torn write marks its disk failed"
    );
}

/// A power cut armed for the next write cuts right after that write, before any sync covers
/// it. The chaos scenarios cut while writes are unsynced that way, instead of hoping a cut
/// lands in the milliseconds a batch waits for its sync (at 2 MB/s of load it never did). The
/// file keeps what the last sync covered, and every I/O fails from then on.
#[test]
fn an_armed_power_cut_cuts_right_after_the_next_write_before_its_sync() {
    let dir = tempfile::tempdir().unwrap();
    let (path, f) = file_in(dir.path(), "v00000001.dat");
    let faults = Faults::default();
    faults.set_track_unsynced(true);
    faults.write_at("d0", &path, &f, 0, &[1u8; 4096]).unwrap();
    faults.sync("d0", &path, &f).unwrap();
    faults.arm_power_cut(PowerCut::default());
    let cut = faults.write_at("d0", &path, &f, 4096, &[2u8; 4096]);
    assert!(cut.is_err(), "the power went with that write");
    assert_eq!(
        std::fs::metadata(&path).unwrap().len(),
        4096,
        "what the sync covered"
    );
    assert!(faults.write_at("d0", &path, &f, 8192, &[3u8; 1]).is_err());
}

/// The reads and writes a disk's faults failed are counted (and shown in `/admin/status`): a
/// chaos run with a rate of errors waits until the rate has hit, instead of judging a run in
/// which the dice never fell.
#[test]
fn the_ios_a_disk_s_faults_failed_are_counted() {
    let dir = tempfile::tempdir().unwrap();
    let (path, f) = file_in(dir.path(), "v00000001.dat");
    let faults = only(DiskFault {
        read_eio: Some(EioRule {
            ranges: vec![(0, 4096)],
            ..Default::default()
        }),
        write_eio: Some(EioRule {
            ranges: vec![(8192, 12288)],
            ..Default::default()
        }),
        ..Default::default()
    });
    assert_eq!(faults.failed_ios("d0"), (0, 0));
    assert!(faults.read_fault("d0", &path, 0, 100).is_some());
    assert!(faults.read_fault("d0", &path, 4096, 100).is_none());
    assert!(faults.write_at("d0", &path, &f, 8192, &[1u8; 10]).is_err());
    assert!(faults.write_at("d0", &path, &f, 0, &[1u8; 10]).is_ok());
    assert_eq!(faults.failed_ios("d0"), (1, 1));
    assert_eq!(
        faults.status().disks.get("d0").map(|d| d.failed_writes),
        Some(1)
    );
}

/// ARCH27 RF11: a scenario proves its fault fired by the fault's `hits` in `/admin/status`
/// `fault_state`: every I/O the fault changed counts (a refused read or write, a wait, a flipped
/// bit, a torn write), one it let through does not. Before, a removed disk or `fail_reads`
/// counted nothing, so a fault on a disk nobody touched passed as one that held.
#[test]
fn rf11_every_io_a_fault_changes_counts_as_a_hit() {
    let dir = tempfile::tempdir().unwrap();
    let (path, f) = file_in(dir.path(), "v1.dat");
    let hits = |faults: &Faults| {
        faults
            .status()
            .disks
            .get("d0")
            .map(|d| (d.hits, d.failed_reads, d.failed_writes))
    };
    // set, and nothing has touched the disk yet: no hit
    let faults = only(DiskFault {
        fail_reads: true,
        ..Default::default()
    });
    assert_eq!(hits(&faults), Some((0, 0, 0)));
    assert!(faults.read_error("d0").is_some());
    assert!(faults.write_error("d0").is_none(), "only reads fail");
    assert_eq!(hits(&faults), Some((1, 1, 0)));
    let removed = only(DiskFault {
        removed: true,
        ..Default::default()
    });
    assert!(removed.write_error("d0").is_some());
    assert!(removed.sync("d0", &path, &f).is_err());
    assert_eq!(hits(&removed).map(|h| h.0), Some(2));
    let slow = only(DiskFault {
        slow_io_ms: Some(Millis::new(1)),
        ..Default::default()
    });
    assert!(slow.io_delay("d0").is_some());
    assert_eq!(hits(&slow).map(|h| h.0), Some(1));
    let flip = only(DiskFault {
        bitflip_reads: 1,
        ..Default::default()
    });
    assert!(flip.take_bitflip("d0") && !flip.take_bitflip("d0"));
    assert_eq!(hits(&flip).map(|h| h.0), Some(1), "one flip, then none");
    // a disk without a fault has no entry to prove anything by
    assert_eq!(flip.status().disks.get("d1"), None);
}

/// ARCH28 RF15 step 4: `hits` counted a wait whatever made it, so a latency fault with spikes
/// "fired" on its base delay alone and a scenario about spikes passed with no spike in the run.
/// The counters are by kind now: waits, waits that carried a spike, I/Os answered with an error,
/// flipped bits. RED by reasoning: on the old code there is no field to read; `hits` alone cannot
/// tell the first case (five waits, no spike) from the second (five waits, five spikes).
#[test]
fn rf15_the_counters_tell_a_spike_from_the_base_delay_and_an_error_from_a_flip() {
    let dir = tempfile::tempdir().unwrap();
    let (path, f) = file_in(dir.path(), "v1.dat");
    // (hits, delays, spikes, errors, flips) of disk d0
    let kinds = |faults: &Faults| {
        faults
            .status()
            .disks
            .get("d0")
            .map(|d| (d.hits, d.delays, d.spikes, d.errors, d.flips))
            .unwrap()
    };
    let latency = |base: u64, per_million: u32, spike: u64| DiskFault {
        latency: Some(Latency {
            base_ms: Millis::new(base),
            spike_per_million: per_million,
            spike_ms: Millis::new(spike),
            ..Default::default()
        }),
        ..Default::default()
    };
    // the base delay waits, and a spike that never falls is not one
    let base = only(latency(1, 0, 50));
    for _ in 0..5 {
        assert!(base.io_delay("d0").is_some());
    }
    assert_eq!(
        kinds(&base),
        (5, 5, 0, 0, 0),
        "five waits, and none of them carried a spike"
    );
    // every I/O spikes
    let spiky = only(latency(0, 1_000_000, 3));
    for _ in 0..4 {
        assert!(spiky.io_delay("d0").is_some());
    }
    assert_eq!(kinds(&spiky), (4, 4, 4, 0, 0));
    // a spike of no length changes nothing: the base wait is the whole of it
    let none = only(latency(1, 1_000_000, 0));
    for _ in 0..2 {
        assert!(none.io_delay("d0").is_some());
    }
    assert_eq!(kinds(&none), (2, 2, 0, 0, 0), "a spike of 0 ms is no spike");

    // errors: a refused read, a refused write and a refused sync
    let gone = only(DiskFault {
        removed: true,
        ..Default::default()
    });
    assert!(gone.read_error("d0").is_some());
    assert!(gone.write_error("d0").is_some());
    assert!(gone.sync("d0", &path, &f).is_err());
    assert_eq!(kinds(&gone), (3, 0, 0, 3, 0));
    // a torn write tells the caller an error after the part that landed
    let torn = only(DiskFault {
        torn_write: Some(TornWrite {
            after_writes: 0,
            keep_bytes: Some(ByteSize::new(2)),
            crash: false,
        }),
        ..Default::default()
    });
    assert!(torn.write_at("d0", &path, &f, 0, &[1u8; 16]).is_err());
    assert_eq!(kinds(&torn), (1, 0, 0, 1, 0));

    // flips: one read, one write; neither is an error
    let flip = only(DiskFault {
        bitflip_reads: 1,
        bitflip_writes: 1,
        ..Default::default()
    });
    assert!(flip.take_bitflip("d0"));
    flip.write_at("d0", &path, &f, 64, &[0u8; 16]).unwrap();
    assert_eq!(kinds(&flip), (2, 0, 0, 0, 2));
}

/// X-DELTA-NODE-DATA-25: a void needle's header is rewritten inside the file, not appended. It goes
/// through the fault layer as any write (a dead disk fails it) and is recorded as not synced until
/// a real sync, so a test sees an answer sent first; a power cut does not take the file back to
/// the rewrite's offset (the shards after it were synced long ago), and one that follows an append
/// takes the file back to the append, as before. RED by reasoning: `rewrite_at` does not exist on
/// the old code, where the void was a plain `pwrite` the tracker never saw.
#[test]
fn x_delta_node_data_25_an_in_place_rewrite_is_recorded_until_a_real_sync_and_a_cut_keeps_the_file()
{
    let dir = tempfile::tempdir().unwrap();
    let (path, f) = file_in(dir.path(), "v1.dat");
    let faults = Faults::default();
    faults.set_track_unsynced(true);
    faults.write_at("d0", &path, &f, 0, &[1u8; 8192]).unwrap();
    faults.sync("d0", &path, &f).unwrap();
    assert_eq!(faults.status().unsynced_files, 0);

    // a rewrite inside the synced part: recorded, and a real sync clears it
    faults
        .rewrite_at("d0", &path, &f, 4096, &[9u8; 16])
        .unwrap();
    assert_eq!(
        faults.status().unsynced_files,
        1,
        "the rewrite is not synced"
    );
    faults.sync("d0", &path, &f).unwrap();
    assert_eq!(faults.status().unsynced_files, 0, "a real sync covers it");

    // a cut with only a rewrite unsynced takes nothing: the 8192 synced bytes stay
    faults
        .rewrite_at("d0", &path, &f, 4096, &[8u8; 16])
        .unwrap();
    let cuts = faults.power_cut(&PowerCut::default());
    assert_eq!(cuts.len(), 1, "{cuts:?}");
    assert_eq!(
        (cuts[0].was, cuts[0].now, cuts[0].synced),
        (
            ByteSize::new(8192),
            ByteSize::new(8192),
            ByteSize::new(8192)
        ),
        "{cuts:?}"
    );
    assert_eq!(
        read_all(&path).len(),
        8192,
        "the cut kept the shards after the rewrite"
    );

    // an append no sync covered, then a rewrite: the cut goes back to the append
    let faults = Faults::default();
    faults.set_track_unsynced(true);
    faults
        .write_at("d0", &path, &f, 8192, &[2u8; 4096])
        .unwrap();
    faults.rewrite_at("d0", &path, &f, 0, &[7u8; 16]).unwrap();
    let cuts = faults.power_cut(&PowerCut::default());
    assert_eq!(cuts.len(), 1, "{cuts:?}");
    assert_eq!(cuts[0].now, ByteSize::new(8192), "{cuts:?}");
    assert_eq!(read_all(&path).len(), 8192);

    // the fault layer is in the way of a rewrite as of any write
    let dead = only(DiskFault {
        removed: true,
        ..Default::default()
    });
    assert!(dead.rewrite_at("d0", &path, &f, 0, &[1u8; 16]).is_err());
    assert_eq!(
        dead.status().disks.get("d0").map(|d| d.failed_writes),
        Some(1)
    );
}

/// X-DELTA-NODE-DATA-25: the writer asks the fault layer at the moment it answers; with tracking
/// on, the layer keeps the most files that were still unsynced then. A test reads it after the
/// reply without racing the writer's thread, which sends the reply and is done with the tracker.
#[test]
fn x_delta_node_data_25_the_layer_keeps_what_was_unsynced_when_an_answer_went_out() {
    let dir = tempfile::tempdir().unwrap();
    let (path, f) = file_in(dir.path(), "v1.dat");
    let faults = Faults::default();
    // nothing tracked: nothing to say
    faults.answering();
    assert_eq!(faults.unsynced_at_answer(), 0);
    faults.set_track_unsynced(true);
    faults.write_at("d0", &path, &f, 0, &[1u8; 4096]).unwrap();
    faults.sync("d0", &path, &f).unwrap();
    faults.answering();
    assert_eq!(
        faults.unsynced_at_answer(),
        0,
        "synced first: an answer that rests on it"
    );
    // a write no sync covered, then an answer: one file was unsynced, and the record stays
    faults
        .write_at("d0", &path, &f, 4096, &[2u8; 4096])
        .unwrap();
    faults.answering();
    assert_eq!(faults.unsynced_at_answer(), 1);
    faults.sync("d0", &path, &f).unwrap();
    faults.answering();
    assert_eq!(
        faults.unsynced_at_answer(),
        1,
        "the most there was, not the last"
    );
    faults.clear();
    assert_eq!(faults.unsynced_at_answer(), 0, "clear starts over");
}

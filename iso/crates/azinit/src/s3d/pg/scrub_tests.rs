//! The scrubs on one server: a flipped bit and a broken header are found, taken out and
//! rebuilt; the scrub's place survives a restart.

use std::io::{Read, Seek, SeekFrom, Write};

use super::*;
use crate::s3d::pg::tests::{chunk, put_on, read, skey, write, Stage0};
use crate::s3d::store::shard::flaky;
use azlin_proto::needle::shard_payload_at;
use azlin_proto::shard::Held;

const NOW: i64 = 4_000_000_000;

/// Flips one byte of the file at `path`.
fn flip(path: &Path, at: u64) {
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    let mut b = [0u8; 1];
    f.seek(SeekFrom::Start(at)).unwrap();
    f.read_exact(&mut b).unwrap();
    b[0] ^= 0x40;
    f.seek(SeekFrom::Start(at)).unwrap();
    f.write_all(&b).unwrap();
    f.sync_all().unwrap();
}

/// Shards of other chunks on `disk`, enough to seal its first volume.
async fn fill(s: &Stage0, disk: u32, n: u32) {
    for i in 0..n {
        let c = chunk(10_000 + i);
        put_on(s, &c, 0, disk, &c.shards[0]).await;
    }
}

/// Steps the scrub of `disk` until its round ends; the findings of every step.
async fn round(s: &Stage0, disk: u32, now: i64) -> (bool, Vec<Finding>) {
    let mut found = Vec::new();
    let mut deep = false;
    for _ in 0..64 {
        let st = step(
            &s.store,
            &s.engine.scrub,
            s.engine.budgets.clone(),
            disk,
            now,
        )
        .await
        .unwrap();
        deep |= st.deep;
        found.extend(st.findings);
        if st.volume.is_none() {
            return (deep, found);
        }
    }
    panic!("the round did not end");
}

#[tokio::test]
async fn a_deep_scrub_finds_a_flipped_bit_and_the_shard_is_rebuilt() {
    let s = Stage0::with_volume(64 * 1024);
    let c = chunk(1);
    write(&s, &c, &[]).await;
    let disk = s.placement(c.pg).disks[2];
    fill(&s, disk, 40).await;
    let (path, offset, len) = s.store.locate(disk, &skey(&c, 2)).await.unwrap();
    flip(&path, offset + shard_payload_at(len) + 100);
    let (deep, found) = round(&s, disk, NOW).await;
    assert!(deep, "a disk never deep-scrubbed starts with a deep run");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].key, skey(&c, 2));
    let held = s.store.peek(disk, vec![skey(&c, 2)]).await.unwrap();
    assert_eq!(
        held[0],
        Held::Absent,
        "taken out, not deleted: it is rebuilt"
    );
    let r = s.pass(NOW).await;
    let (_, h) = r.healed.iter().find(|(pg, _)| *pg == c.pg).unwrap();
    assert_eq!(h.rebuilt, 1);
    assert_eq!(
        read(&s, disk, &c, 2).await.as_deref(),
        Some(&c.shards[2][..])
    );
    let line = s
        .engine
        .health()
        .disks
        .into_iter()
        .find(|d| d.disk == disk)
        .unwrap();
    assert_eq!(line.deep_scrub_at, Some(NOW));
    assert_eq!(line.findings, 1);
}

/// Steps the scrub of `disk` until its round ends: the findings, the needles whose first read
/// failed and whose second was whole, the ones the device did not hand over twice, and the shards
/// forgotten, over every step.
async fn round_totals(s: &Stage0, disk: u32, now: i64) -> (Vec<Finding>, u64, u64, u64) {
    let (mut found, mut transient, mut unread, mut forgotten) = (Vec::new(), 0, 0, 0);
    for _ in 0..64 {
        let st = step(
            &s.store,
            &s.engine.scrub,
            s.engine.budgets.clone(),
            disk,
            now,
        )
        .await
        .unwrap();
        found.extend(st.findings);
        transient += st.transient;
        unread += st.unread;
        forgotten += st.forgotten;
        if st.volume.is_none() {
            return (found, transient, unread, forgotten);
        }
    }
    panic!("the round did not end");
}

/// X-DELTA-NODE2-1: the deep scrub hashed each needle ONCE through the page cache, and every failed
/// hash or EIO was a finding the step voided at once, for good (a rebuild skips void needles). A
/// disk behind a cable, HBA or RAM that fails reads or flips bits for a few minutes lost the shards
/// it read in them, 128 a window on every disk behind it. The first read of one needle's payload
/// fails with EIO, or comes back with one bit flipped, while the bytes on the disk are whole: it is
/// read again from the device (the scrub's own second look, and the writer's before it voids), no
/// finding is made, the shard stays live, readable and not void. RED by the fix reverted: one
/// finding, the shard taken out and absent.
#[tokio::test]
async fn x_delta_node2_1_a_deep_scrub_whose_first_read_of_a_needle_fails_takes_nothing_out() {
    for hit in [flaky::Hit::Eio, flaky::Hit::Flip] {
        let s = Stage0::with_volume(64 * 1024);
        let c = chunk(1);
        write(&s, &c, &[]).await;
        let disk = s.placement(c.pg).disks[2];
        fill(&s, disk, 40).await;
        let (path, offset, len) = s.store.locate(disk, &skey(&c, 2)).await.unwrap();
        let from = offset + shard_payload_at(len);
        let planted = flaky::plant(&path, from, from + u64::from(len), hit, Some(1));
        let (found, transient, unread, forgotten) = round_totals(&s, disk, NOW).await;
        assert_eq!(planted.fired(), 1, "{hit:?}: the fault did not fire");
        assert!(
            found.is_empty(),
            "{hit:?}: one failed read is a finding: {found:?}"
        );
        assert_eq!(
            (transient, unread, forgotten),
            (1, 0, 0),
            "{hit:?}: the doubt is counted, nothing is taken out"
        );
        let held = s.store.peek(disk, vec![skey(&c, 2)]).await.unwrap();
        assert!(
            matches!(held[0], Held::Live { .. }),
            "{hit:?}: {:?}",
            held[0]
        );
        assert!(
            !header_at(&path, offset).unwrap().unwrap().is_void(),
            "{hit:?}: the needle was marked void"
        );
        assert_eq!(
            read(&s, disk, &c, 2).await.as_deref(),
            Some(&c.shards[2][..]),
            "{hit:?}"
        );
    }
}

/// X-DELTA-NODE2-1, the disk will not hand the needle over at all (an EIO that stays): that is no
/// word about the shard. No finding, the shard is kept and live and the step counts it as unread,
/// which feeds the disk's health (its drain advice) instead of voiding anything. The control at the
/// same size: bytes that come back wrong on every read ARE bad on the disk - one finding, the
/// shard taken out, as before.
#[tokio::test]
async fn x_delta_node2_1_a_needle_the_disk_will_not_hand_over_is_kept_and_one_that_reads_bad_twice_is_taken_out(
) {
    for (hit, bad) in [(flaky::Hit::Eio, false), (flaky::Hit::Flip, true)] {
        let s = Stage0::with_volume(64 * 1024);
        let c = chunk(1);
        write(&s, &c, &[]).await;
        let disk = s.placement(c.pg).disks[2];
        fill(&s, disk, 40).await;
        let (path, offset, len) = s.store.locate(disk, &skey(&c, 2)).await.unwrap();
        let from = offset + shard_payload_at(len);
        let planted = flaky::plant(&path, from, from + u64::from(len), hit, None);
        let (found, transient, unread, forgotten) = round_totals(&s, disk, NOW).await;
        assert!(planted.fired() >= 1, "{hit:?}: the fault did not fire");
        drop(planted);
        let held = s.store.peek(disk, vec![skey(&c, 2)]).await.unwrap();
        if bad {
            assert_eq!(found.len(), 1, "{hit:?}: {found:?}");
            assert_eq!((transient, unread, forgotten), (0, 0, 1), "{hit:?}");
            assert_eq!(held[0], Held::Absent, "{hit:?}: taken out to be rebuilt");
            assert!(header_at(&path, offset).unwrap().unwrap().is_void());
        } else {
            assert!(found.is_empty(), "{hit:?}: {found:?}");
            assert_eq!((transient, unread, forgotten), (0, 1, 0), "{hit:?}");
            assert!(
                matches!(held[0], Held::Live { .. }),
                "{hit:?}: {:?}",
                held[0]
            );
            assert!(!header_at(&path, offset).unwrap().unwrap().is_void());
        }
    }
}

/// X-DELTA-NODE2-1, the light scrub: a header the scan reads wrong, and the cheap look at it in the
/// second phase reads wrong again, made a finding the step voided (or, with the header unreadable
/// there too, an index row dropped). The needle is read again from the device before it is a
/// finding: here the first three reads of the header flip a bit (the scan's, its own second look and
/// the cheap look) and the fourth, the scrub's second look, is whole. RED by the fix reverted: one
/// finding and the shard taken out.
#[tokio::test]
async fn x_delta_node2_1_a_light_scrub_whose_header_reads_fail_three_times_takes_nothing_out() {
    let s = Stage0::with_volume(64 * 1024);
    let c = chunk(2);
    write(&s, &c, &[]).await;
    let disk = s.placement(c.pg).disks[1];
    fill(&s, disk, 40).await;
    let (deep, found) = round(&s, disk, NOW).await;
    assert!(
        deep && found.is_empty(),
        "the first, deep round finds nothing"
    );
    let (path, offset, _) = s.store.locate(disk, &skey(&c, 1)).await.unwrap();
    let planted = flaky::plant(
        &path,
        offset,
        offset + SHARD_HEADER_LEN as u64,
        flaky::Hit::Flip,
        Some(3),
    );
    let (found, transient, unread, forgotten) = round_totals(&s, disk, NOW + 60).await;
    assert!(
        planted.fired() >= 2,
        "the fault did not fire: {}",
        planted.fired()
    );
    assert!(
        found.is_empty(),
        "a header read wrong is a finding: {found:?}"
    );
    assert_eq!((unread, forgotten), (0, 0));
    assert!(transient >= 1, "the doubt was not counted: {transient}");
    let held = s.store.peek(disk, vec![skey(&c, 1)]).await.unwrap();
    assert!(matches!(held[0], Held::Live { .. }), "{:?}", held[0]);
    assert!(!header_at(&path, offset).unwrap().unwrap().is_void());
}

/// A shard written a moment ago sits in the volume that still takes writes; the deep scrub reads
/// that volume too (up to where its index ends), or rot there would wait for the volume to fill
/// and seal. A parity shard is never read otherwise.
#[tokio::test]
async fn a_deep_scrub_finds_rot_in_the_volume_still_taking_writes() {
    let s = Stage0::new();
    let c = chunk(3);
    write(&s, &c, &[]).await;
    let disk = s.placement(c.pg).disks[5];
    let volumes = s.store.volumes(disk).await.unwrap();
    assert!(volumes.iter().all(|v| !v.sealed), "nothing sealed yet");
    let (path, offset, len) = s.store.locate(disk, &skey(&c, 5)).await.unwrap();
    flip(&path, offset + shard_payload_at(len) + 7);
    let (deep, found) = round(&s, disk, NOW).await;
    assert!(deep);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].key, skey(&c, 5));
}

#[tokio::test]
async fn a_light_scrub_finds_an_index_row_whose_needle_header_is_broken() {
    let s = Stage0::with_volume(64 * 1024);
    let c = chunk(2);
    write(&s, &c, &[]).await;
    let disk = s.placement(c.pg).disks[1];
    fill(&s, disk, 40).await;
    let (deep, found) = round(&s, disk, NOW).await;
    assert!(
        deep && found.is_empty(),
        "the first, deep round finds nothing"
    );
    let (path, offset, _) = s.store.locate(disk, &skey(&c, 1)).await.unwrap();
    flip(&path, offset + 10);
    let (deep, found) = round(&s, disk, NOW + 60).await;
    assert!(!deep, "the deep scrub is not due for 4 weeks");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].key, skey(&c, 1));
    let held = s.store.peek(disk, vec![skey(&c, 1)]).await.unwrap();
    assert_eq!(held[0], Held::Absent);
}

#[tokio::test]
async fn the_scrub_s_place_survives_a_restart_and_a_deep_run_is_due_every_four_weeks() {
    let s = Stage0::with_volume(64 * 1024);
    let c = chunk(3);
    write(&s, &c, &[]).await;
    let disk = s.placement(c.pg).disks[0];
    fill(&s, disk, 40).await;
    round(&s, disk, NOW).await;
    let (dir, _) = s.store.paths(disk).unwrap();
    let fresh = ScrubState::default();
    let st = fresh.get(disk, &dir);
    assert_eq!(st.deep_done_at, Some(NOW));
    assert!(!st.deep_due(NOW + 86_400));
    assert!(st.deep_due(NOW + DEEP_SCRUB_SECS.to_i64()));
    fresh.request(disk, true);
    let next = step(&s.store, &fresh, s.engine.budgets.clone(), disk, NOW + 10)
        .await
        .unwrap();
    assert!(next.deep, "the operator asked for a deep run");
}

/// The volume a shard path names (`v<8 hex>.dat`).
fn volume_of(path: &Path) -> u32 {
    let name = path.file_name().unwrap().to_string_lossy().to_string();
    u32::from_str_radix(&name[1..9], 16).unwrap()
}

/// One step of `disk`'s scrub with `state` (the engine's, or a fresh one after a restart).
async fn step_with(s: &Stage0, state: &ScrubState, disk: u32, now: i64) -> Step {
    step(&s.store, state, s.engine.budgets.clone(), disk, now)
        .await
        .unwrap()
}

/// R02 at the scrub: a step on a sealed volume whose file is gone forgets its rows (its shards
/// read as missing and are rebuilt) and moves on to the next volume, instead of failing at it
/// every step. A disk that lost its `DISK` id file (gone from its mount point) forgets nothing:
/// its volumes may be whole on a disk that is merely not mounted.
#[tokio::test]
async fn a_scrub_step_on_a_lost_volume_forgets_its_rows_and_moves_on_but_an_unmounted_disk_forgets_nothing(
) {
    let s = Stage0::with_volume(64 * 1024);
    let disk = s.placement(chunk(4).pg).disks[0];
    fill(&s, disk, 80).await;
    let sealed: Vec<u32> = s
        .store
        .volumes(disk)
        .await
        .unwrap()
        .iter()
        .filter(|v| v.sealed)
        .map(|v| v.id)
        .collect();
    assert!(sealed.len() >= 3, "volumes to lose: {sealed:?}");
    let (dir, _) = s.store.paths(disk).unwrap();
    // a shard the first sealed volume holds
    let mut in_first = None;
    for i in 0..80u32 {
        let c = chunk(10_000 + i);
        let (path, _, _) = s.store.locate(disk, &skey(&c, 0)).await.unwrap();
        if volume_of(&path) == sealed[0] {
            in_first = Some(skey(&c, 0));
            break;
        }
    }
    let lost = in_first.expect("a shard in the first sealed volume");
    std::fs::remove_file(volume_path(&dir, sealed[0])).unwrap();
    let st = step_with(&s, &s.engine.scrub, disk, NOW).await;
    assert_eq!(st.volume, Some(sealed[0]));
    assert!(st.forgotten > 0, "the lost volume's rows stayed: {st:?}");
    let held = s.store.peek(disk, vec![lost]).await.unwrap();
    assert_eq!(
        held[0],
        Held::Absent,
        "a shard of the lost volume still listed"
    );
    let next = step_with(&s, &s.engine.scrub, disk, NOW + 1).await;
    assert!(
        next.volume.is_some_and(|v| v > sealed[0]),
        "the round stood still: {next:?}"
    );
    // the disk's id file is gone: a volume that looks lost is not forgotten
    std::fs::remove_file(dir.join(crate::s3d::store::shard::DISK_ID_FILE)).unwrap();
    let last = *sealed.last().unwrap();
    std::fs::remove_file(volume_path(&dir, last)).unwrap();
    assert!(
        s.store.forget_volume(disk, last).await.is_err(),
        "an unmounted disk's volume was forgotten"
    );
    let named: Vec<u32> = s
        .store
        .volumes(disk)
        .await
        .unwrap()
        .iter()
        .map(|v| v.id)
        .collect();
    assert!(named.contains(&last), "its rows went: {named:?}");
}

/// The scrub's place after a partial round survives a restart: a fresh state (read from the
/// disk's scrub.json) goes on at the next volume with the deep run it was in, instead of starting
/// it over at volume 0, which on a large disk restarted weekly would never end.
#[tokio::test]
async fn a_restart_mid_round_resumes_at_the_next_volume() {
    let s = Stage0::with_volume(64 * 1024);
    let disk = s.placement(chunk(5).pg).disks[0];
    fill(&s, disk, 40).await;
    let first = step_with(&s, &s.engine.scrub, disk, NOW).await;
    let second = step_with(&s, &s.engine.scrub, disk, NOW + 1).await;
    assert!(first.deep && second.deep, "the first run is deep");
    let (a, b) = (first.volume.unwrap(), second.volume.unwrap());
    assert!(b > a);
    let (dir, _) = s.store.paths(disk).unwrap();
    let kept = ScrubState::default().get(disk, &dir);
    assert_eq!(kept.deep_started_at, Some(NOW));
    assert_eq!(kept.deep_volume, b);
    assert!(kept.deep_bytes_done > 0, "the run's progress is kept");
    // the restart
    let fresh = ScrubState::default();
    let third = step_with(&s, &fresh, disk, NOW + 2).await;
    assert!(third.deep, "the deep run was dropped");
    assert!(
        third.volume.is_some_and(|v| v > b),
        "the run started over: {third:?} after volume {b}"
    );
    assert_eq!(
        fresh.get(disk, &dir).deep_started_at,
        Some(NOW),
        "a new run began"
    );
}

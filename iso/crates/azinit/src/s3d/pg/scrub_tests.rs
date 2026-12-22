//! The scrubs on one server: a flipped bit and a broken header are found, taken out and
//! rebuilt; the scrub's place survives a restart.

use std::io::{Read, Seek, SeekFrom, Write};
use std::time::Duration;

use super::*;
use crate::s3d::pg::tests::{chunk, put_on, read, skey, store12_readers, write, Stage0};
use crate::s3d::store::shard::{flaky, volume};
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

/// What a round of steps found and did, summed over its steps.
#[derive(Default)]
struct Totals {
    /// The findings.
    found: Vec<Finding>,
    /// The needles whose first read failed and whose second was whole.
    transient: u64,
    /// The shards the disk would not hand over that stayed listed.
    unread: u64,
    /// The shards forgotten (voided and dropped).
    forgotten: u64,
    /// The shards unlisted (dropped, the needle left alone).
    unlisted: u64,
    /// What the engine's loop adds to the disk's weekly count of bad needles.
    bad: u64,
    /// The volumes the steps checked, in order.
    volumes: Vec<u32>,
    /// The shards a look could not be made at: the server was short of file descriptors or memory.
    short: u64,
}

/// Steps the scrub of `disk` until its round ends and sums what its steps did.
async fn round_totals(s: &Stage0, disk: u32, now: i64) -> Totals {
    try_round_totals(s, disk, now).await.unwrap()
}

/// [`round_totals`], answering the error of a step instead of panicking on it: a step that fails
/// stands on its volume (the next one meets it again), which is what a test of that asks about.
async fn try_round_totals(s: &Stage0, disk: u32, now: i64) -> io::Result<Totals> {
    let mut t = Totals::default();
    for _ in 0..64 {
        let st = step(
            &s.store,
            &s.engine.scrub,
            s.engine.budgets.clone(),
            disk,
            now,
        )
        .await?;
        t.bad += st.bad_needles();
        t.transient += st.transient;
        t.unread += st.unread;
        t.forgotten += st.forgotten;
        t.unlisted += st.unlisted;
        t.short += st.short;
        t.volumes.extend(st.volume);
        let ended = st.volume.is_none();
        t.found.extend(st.findings);
        if ended {
            return Ok(t);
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
        let Totals {
            found,
            transient,
            unread,
            forgotten,
            unlisted,
            ..
        } = round_totals(&s, disk, NOW).await;
        assert_eq!(planted.fired(), 1, "{hit:?}: the fault did not fire");
        assert!(
            found.is_empty(),
            "{hit:?}: one failed read is a finding: {found:?}"
        );
        assert_eq!(
            (transient, unread, forgotten, unlisted),
            (1, 0, 0, 0),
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

/// X-DELTA-NODE2-1, the disk will not hand the needle over at all (an EIO that stays): that says
/// nothing about the bytes, so the needle is NEVER voided on it - header and bytes stay as they are -
/// and (X-DELTA-NODE3-1, which corrects the first answer "kept for good": a latent sector error is
/// the commonest disk fault, and nothing rebuilds a kept shard) the shard is unlisted once the
/// policy's looks have all failed: no finding, its row dropped, counted as unlisted. The control at
/// the same size: bytes that come back wrong on every read ARE bad on the disk - one finding, the
/// shard taken out and voided, as before.
#[tokio::test]
async fn x_delta_node2_1_a_needle_the_disk_will_not_hand_over_is_never_voided_and_one_that_reads_bad_twice_is_taken_out(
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
        let t = round_totals(&s, disk, NOW).await;
        assert!(planted.fired() >= 1, "{hit:?}: the fault did not fire");
        drop(planted);
        let held = s.store.peek(disk, vec![skey(&c, 2)]).await.unwrap();
        if bad {
            assert_eq!(t.found.len(), 1, "{hit:?}: {:?}", t.found);
            assert_eq!(
                (t.transient, t.unread, t.forgotten, t.unlisted),
                (0, 0, 1, 0),
                "{hit:?}"
            );
            assert_eq!(held[0], Held::Absent, "{hit:?}: taken out to be rebuilt");
            assert!(header_at(&path, offset).unwrap().unwrap().is_void());
        } else {
            assert!(t.found.is_empty(), "{hit:?}: {:?}", t.found);
            assert_eq!(
                (t.transient, t.unread, t.forgotten, t.unlisted),
                (0, 0, 0, 1),
                "{hit:?}: unlisted, not voided and not kept"
            );
            assert_eq!(held[0], Held::Absent, "{hit:?}: its row went");
            assert!(
                !header_at(&path, offset).unwrap().unwrap().is_void(),
                "{hit:?}: the needle was marked void on a read that never came"
            );
        }
    }
}

/// X-DELTA-NODE3-1 (the corrected decision of D-NODE2 item 1): a shard the disk will not hand over in
/// any of three looks from the device - a latent sector error, which stays for the life of the disk -
/// was KEPT for good: no finding, its row stayed, the engine's survey listed it, `get` answered
/// Unreadable and woke nothing, and the chunk sat at 5 of 6 while the metadata said 6. Now the step
/// UNLISTS it: the row is dropped (the shard reads as absent and its group's digest drops it), the
/// needle is left exactly as it is (header not void: nothing irreversible is done on a read that never
/// came), the engine is woken, and the next pass rebuilds the position at its home from the other
/// five - a fresh needle at a new place, the chunk back at 6. The looks are the policy's: three from
/// the device with the production's 30 s between them, once for the volume (two pauses). The weekly
/// count of bad needles, the disk's drain signal, takes the shard.
/// RED by the unlisting reverted: the row stays (`Held::Live`), nothing wakes the engine and the pass
/// rebuilds nothing.
#[tokio::test]
async fn x_delta_node3_1_a_shard_the_disk_will_not_hand_over_in_three_looks_is_unlisted_and_the_group_rebuilds_it(
) {
    let s = Stage0::with_volume(64 * 1024);
    let c = chunk(1);
    write(&s, &c, &[]).await;
    let disk = s.placement(c.pg).disks[2];
    fill(&s, disk, 40).await;
    let (path, offset, len) = s.store.locate(disk, &skey(&c, 2)).await.unwrap();
    let (dir, _) = s.store.paths(disk).unwrap();
    let from = offset + shard_payload_at(len);
    let planted = flaky::plant(&path, from, from + u64::from(len), flaky::Hit::Eio, None);
    let t = round_totals(&s, disk, NOW).await;
    assert_eq!(
        planted.fired(),
        4,
        "the scan's read, the first look and the policy's two more"
    );
    assert_eq!(
        flaky::pauses(&dir),
        vec![volume::UNREAD_GAP, volume::UNREAD_GAP],
        "the policy waits between its looks, once for the volume"
    );
    assert_eq!(volume::UNREAD_GAP, Duration::from_secs(30));
    let held = s.store.peek(disk, vec![skey(&c, 2)]).await.unwrap();
    assert_eq!(
        held[0],
        Held::Absent,
        "a shard the disk would not hand over was kept for good"
    );
    assert!(
        header_at(&path, offset)
            .unwrap()
            .is_some_and(|h| !h.is_void()),
        "nothing is voided on a read that never came"
    );
    assert!(t.found.is_empty(), "{:?}", t.found);
    assert_eq!(
        (t.unlisted, t.unread, t.forgotten, t.transient),
        (1, 0, 0, 0)
    );
    assert_eq!(t.bad, 1, "the weekly count takes the unlisted shard");
    assert!(
        tokio::time::timeout(Duration::from_secs(1), s.store.damaged.notified())
            .await
            .is_ok(),
        "the engine was not woken for the unlisted shard"
    );
    drop(planted);
    let r = s.pass(NOW).await;
    let (_, h) = r.healed.iter().find(|(pg, _)| *pg == c.pg).unwrap();
    assert_eq!(h.rebuilt, 1, "the position is rebuilt at its home");
    assert_eq!(
        read(&s, disk, &c, 2).await.as_deref(),
        Some(&c.shards[2][..])
    );
    let (path2, offset2, _) = s.store.locate(disk, &skey(&c, 2)).await.unwrap();
    assert!(
        (path2.clone(), offset2) != (path.clone(), offset),
        "a fresh needle, not the old one"
    );
    let p = s.placement(c.pg);
    for pos in 0..6u8 {
        assert_eq!(
            read(&s, p.disks[usize::from(pos)], &c, pos)
                .await
                .as_deref(),
            Some(&c.shards[usize::from(pos)][..]),
            "position {pos}: the chunk is not back at 6 of 6"
        );
    }
    let again = s.pass(NOW).await;
    let rebuilt_again: u64 = again
        .healed
        .iter()
        .filter(|(pg, _)| *pg == c.pg)
        .map(|(_, h)| h.rebuilt)
        .sum();
    assert_eq!(rebuilt_again, 0, "nothing is left to rebuild in its group");
    let line = s
        .engine
        .health()
        .disks
        .into_iter()
        .find(|d| d.disk == disk)
        .unwrap();
    assert_eq!(line.findings, 1, "the disk's own count of what it found");
}

/// X-DELTA-NODE3-1, the same disk coming back: a shard was unlisted (the disk would not hand it over)
/// and rebuilt at a new place; now the cable is back and the old needle reads whole. The next deep
/// scrub meets that needle, finds the index row of the shard at the new place and leaves the old one
/// alone: no finding, no doubt, nothing unlisted or voided, the shard still has exactly one row and one
/// live needle, and the disk's counts do not move - it is not counted twice.
#[tokio::test]
async fn x_delta_node3_1_a_disk_that_answers_again_does_not_count_an_unlisted_needle_twice() {
    let s = Stage0::with_volume(64 * 1024);
    let c = chunk(1);
    write(&s, &c, &[]).await;
    let disk = s.placement(c.pg).disks[2];
    fill(&s, disk, 40).await;
    let (path, offset, len) = s.store.locate(disk, &skey(&c, 2)).await.unwrap();
    let from = offset + shard_payload_at(len);
    let planted = flaky::plant(&path, from, from + u64::from(len), flaky::Hit::Eio, None);
    assert_eq!(round_totals(&s, disk, NOW).await.unlisted, 1);
    drop(planted);
    let r = s.pass(NOW).await;
    let rebuilt: u64 = r.healed.iter().map(|(_, h)| h.rebuilt).sum();
    assert!(rebuilt >= 1, "the position was rebuilt");
    let live_before = s.store.live_shards(disk).await.unwrap();
    let counters = |vs: Vec<crate::s3d::store::shard::index::VolumeRow>| {
        vs.iter()
            .map(|v| (v.id, v.live, v.dead))
            .collect::<Vec<_>>()
    };
    let before = counters(s.store.volumes(disk).await.unwrap());
    // the cable is back: a deep run again
    s.engine.scrub.request(disk, true);
    let again = round_totals(&s, disk, NOW + 60).await;
    assert!(again.found.is_empty(), "{:?}", again.found);
    assert_eq!(
        (
            again.transient,
            again.unread,
            again.forgotten,
            again.unlisted
        ),
        (0, 0, 0, 0)
    );
    assert_eq!(s.store.live_shards(disk).await.unwrap(), live_before);
    assert_eq!(counters(s.store.volumes(disk).await.unwrap()), before);
    let held = s.store.peek(disk, vec![skey(&c, 2)]).await.unwrap();
    assert!(matches!(held[0], Held::Live { .. }), "{:?}", held[0]);
    assert!(
        header_at(&path, offset)
            .unwrap()
            .is_some_and(|h| !h.is_void()),
        "the old needle was never touched"
    );
}

/// X-DELTA-NODE3-1: the engine's scrub loop adds ONE count to a disk's weekly count of bad needles
/// (the drain rule's `scrub_bad`): the shards found bad, the shards unlisted, and the shards the disk
/// would not hand over that are kept for now. Each counts once, when it is found.
#[test]
fn x_delta_node3_1_the_weekly_count_takes_findings_unlisted_and_kept_shards_once_each() {
    let finding = |pos: u8| Finding {
        key: ShardKey {
            pg: 1,
            chunk: [pos; 16],
            pos,
        },
        blake3: [pos; 32],
        volume: 1,
        offset: 0,
        what: "a test",
    };
    let step = Step {
        findings: vec![finding(1), finding(2)],
        unlisted: 3,
        unread: 4,
        ..Step::default()
    };
    assert_eq!(step.bad_needles(), 9);
    assert_eq!(Step::default().bad_needles(), 0);
}

/// X-DELTA-INTEGRITY3-11: `scrub_loop`, the loop a node runs, on a stage with a clock of its own
/// ([`PgHost`]). A disk with five shards it will not hand over, scrubbed pass after pass, reaches the
/// node's record of the disk with FIVE counted - one for each shard its deep run unlisted - and the rule
/// that drains a disk (a week's growth of that count past `scrub_bad_week`, 4) says Drain over the week the
/// passes lie in; one shard fewer makes it suspect and no more. The count was tested as a helper
/// (`Step::bad_needles`) and by the label of the monitor's reason: a loop that went back to counting the
/// findings only (or `findings + unread`, the first form of the fix) left every test green, and five
/// unlisted shards in a week no longer drained a rotting disk. RED by the loop telling `findings.len()`:
/// the record stays at 0.
#[tokio::test]
async fn x_delta_integrity3_11_the_scrub_loop_counts_the_shards_it_cannot_read_and_five_in_a_week_drain_the_disk(
) {
    use azlin_proto::disklife::monitor::{self, Faults, Level, Limits};
    let s = Stage0::with_volume(64 * 1024);
    let disk = s.placement(chunk(1).pg).disks[2];
    fill(&s, disk, 80).await;
    // five shards of the disk that it will not hand over
    let mut stuck = Vec::new();
    for i in 0..5u32 {
        let c = chunk(10_000 + 7 * i);
        let (path, offset, len) = s.store.locate(disk, &skey(&c, 0)).await.unwrap();
        let from = offset + shard_payload_at(len);
        stuck.push(flaky::plant(
            &path,
            from,
            from + u64::from(len),
            flaky::Hit::Eio,
            None,
        ));
    }
    let (dir, _) = s.store.paths(disk).unwrap();
    let t0 = NOW;
    let host = s.host(t0, 3600);
    let looper = tokio::spawn(crate::s3d::pg::scrub_loop(host.clone()));
    for _ in 0..40 {
        host.pass().await;
        if s.engine.scrub.get(disk, &dir).deep_done_at.is_some() {
            break;
        }
    }
    looper.abort();
    assert!(
        s.engine.scrub.get(disk, &dir).deep_done_at.is_some(),
        "the deep run did not end"
    );
    assert!(stuck.iter().all(|p| p.fired() >= 4));
    drop(stuck);
    let label = s
        .store
        .stats()
        .into_iter()
        .find(|d| d.disk == disk)
        .unwrap()
        .label;
    let total = host.life.scrub_bad_of(&label);
    assert_eq!(
        total, 5,
        "the loop did not tell the record of the disk the shards it unlisted"
    );
    // the week the passes lie in: a sample at its start with nothing counted, one at its end with the count
    let assess = |bad: u64| {
        let t1 = t0 + 7 * 86_400;
        let first = crate::s3d::disklife::sample(t0, None, None, None, 0, None, None);
        let last = crate::s3d::disklife::sample(t1, None, Some(&first), None, bad, None, None);
        let mut history = Vec::new();
        monitor::keep(&mut history, first);
        monitor::keep(&mut history, last);
        monitor::assess(
            &history,
            &Faults::default(),
            &Limits::default(),
            azlin_proto::units::UnixSecs::new(t1),
        )
    };
    let drained = assess(total);
    assert_eq!(drained.level, Level::Drain, "{:?}", drained.reasons);
    assert_eq!(
        assess(total - 1).level,
        Level::Suspect,
        "one shard fewer is a lower weight and no drain"
    );
}

/// X-DELTA-NODE3-1, the other side: the looks are the evidence, and a flaky cable answers again. A
/// shard whose reads fail for the scan, the first look and the second look and read whole at the
/// third is KEPT: nothing is unlisted, voided or counted bad, and the pause between the looks was
/// kept for each one made. One that reads whole at the second look is kept after one pause.
#[tokio::test]
async fn x_delta_node3_1_a_shard_that_reads_whole_at_a_later_look_is_kept() {
    // (reads that fail, pauses before the look that is whole)
    for (fails, pauses) in [(2u32, 1usize), (3, 2)] {
        let s = Stage0::with_volume(64 * 1024);
        let c = chunk(1);
        write(&s, &c, &[]).await;
        let disk = s.placement(c.pg).disks[2];
        fill(&s, disk, 40).await;
        let (path, offset, len) = s.store.locate(disk, &skey(&c, 2)).await.unwrap();
        let (dir, _) = s.store.paths(disk).unwrap();
        let from = offset + shard_payload_at(len);
        let planted = flaky::plant(
            &path,
            from,
            from + u64::from(len),
            flaky::Hit::Eio,
            Some(fails),
        );
        let t = round_totals(&s, disk, NOW).await;
        assert_eq!(planted.fired(), fails, "{fails} reads fail");
        assert_eq!(flaky::pauses(&dir).len(), pauses, "{fails}: the pauses");
        assert!(t.found.is_empty(), "{fails}: {:?}", t.found);
        assert_eq!(
            (t.transient, t.unread, t.forgotten, t.unlisted, t.bad),
            (1, 0, 0, 0, 0),
            "{fails}: a flake is nothing: not unlisted, not counted bad"
        );
        let held = s.store.peek(disk, vec![skey(&c, 2)]).await.unwrap();
        assert!(
            matches!(held[0], Held::Live { .. }),
            "{fails}: {:?}",
            held[0]
        );
        assert!(!header_at(&path, offset).unwrap().unwrap().is_void());
        assert_eq!(
            read(&s, disk, &c, 2).await.as_deref(),
            Some(&c.shards[2][..]),
            "{fails}"
        );
    }
}

/// X-DELTA-INTEGRITY3-9 (b), the scrub's `Bad` verdict of the policy: the scan's read and the scrub's own
/// first look from the device fail with EIO, and the policy's look gets BYTES that are wrong. That is a
/// finding - the scrub's word for a needle the disk handed over wrong - and the writer looks at the needle
/// once more from the device before it voids anything (the scrub is the caller that always asks the writer;
/// the recovery scan leaves such a needle out of the index and the compaction window takes it out with the
/// old file it is in): (a) the cable flipped a bit at ONE look, the writer's look is whole - nothing is
/// voided, the shard stays live and reads; (b) the bytes are wrong at the writer's look too - voided and
/// taken out, to be rebuilt. RED by the verdict dropped (`Repeated::Bad => {}`): (b) finds nothing and
/// voids nothing; by the finding made a void without the writer's look: (a) is voided.
#[tokio::test]
async fn x_delta_integrity3_9_a_needle_that_fails_twice_and_then_reads_wrong_is_a_finding_the_writer_judges_before_it_voids(
) {
    for stays in [false, true] {
        let s = Stage0::with_volume(64 * 1024);
        let c = chunk(1);
        write(&s, &c, &[]).await;
        let disk = s.placement(c.pg).disks[2];
        fill(&s, disk, 40).await;
        let (path, offset, len) = s.store.locate(disk, &skey(&c, 2)).await.unwrap();
        let (dir, _) = s.store.paths(disk).unwrap();
        let from = offset + shard_payload_at(len);
        let to = from + u64::from(len);
        // the scan's read and the scrub's first look fail ...
        let failed = flaky::plant(&path, from, to, flaky::Hit::Eio, Some(2));
        // ... the policy's look reads a bit wrong, and so does the writer's after it when `stays`
        let wrong = flaky::plant(
            &path,
            from,
            to,
            flaky::Hit::Flip,
            if stays { None } else { Some(1) },
        );
        let t = round_totals(&s, disk, NOW).await;
        assert_eq!(
            failed.fired(),
            2,
            "stays {stays}: the scan's read and the first look"
        );
        assert!(
            wrong.fired() >= 1,
            "stays {stays}: the policy's look read it whole"
        );
        drop((failed, wrong));
        assert_eq!(
            flaky::pauses(&dir),
            vec![volume::UNREAD_GAP],
            "stays {stays}: the verdict came at the first look of the policy"
        );
        assert_eq!(t.found.len(), 1, "stays {stays}: no finding: {:?}", t.found);
        assert_eq!(
            (t.transient, t.unread, t.unlisted, t.bad),
            (0, 0, 0, 1),
            "stays {stays}: counted once, as a bad shard"
        );
        let held = s.store.peek(disk, vec![skey(&c, 2)]).await.unwrap();
        if stays {
            assert_eq!(
                t.forgotten, 1,
                "the writer's look found the bytes wrong too"
            );
            assert_eq!(held[0], Held::Absent, "taken out to be rebuilt");
            assert!(header_at(&path, offset).unwrap().unwrap().is_void());
        } else {
            assert_eq!(
                t.forgotten, 0,
                "the writer's look was whole: nothing to take out"
            );
            assert!(matches!(held[0], Held::Live { .. }), "{:?}", held[0]);
            assert!(
                !header_at(&path, offset).unwrap().unwrap().is_void(),
                "a needle that read whole from the device was voided on a read that came back wrong once"
            );
            assert_eq!(
                read(&s, disk, &c, 2).await.as_deref(),
                Some(&c.shards[2][..])
            );
        }
    }
}

/// X-DELTA-INTEGRITY3-9 (c), the cap: the disk's writer takes at most 128 shards out in ten minutes
/// ([`volume::TAKE_OUT_MAX`]), and an unlisting it refuses (`QuotaExceeded`) is not an error of the
/// scrub: the shard stays listed - the next round finds it again - and counts toward the disk's weekly
/// count as a shard the disk would not hand over and that is kept for now (`Step::unread`, never
/// `unlisted`); the scrub raises no event of its own for the shard (the writer told the cap once; the
/// step's summary says how many are kept). Here the cap is spent on 128 other shards of the disk, then the
/// scrub meets two shards the disk will not hand over. RED by the arm removed: each refusal is an
/// Error event "could not be unlisted" of the scrub (the generic arm) and the break after the first is
/// gone.
#[tokio::test]
async fn x_delta_integrity3_9_a_shard_the_writer_will_not_unlist_at_its_cap_stays_listed_and_counts_as_unread(
) {
    let cap = usize::try_from(volume::TAKE_OUT_MAX).unwrap();
    let s = Stage0::with_volume(64 * 1024);
    let disk = s.placement(chunk(1).pg).disks[0];
    fill(&s, disk, 140).await;
    // the writer's cap spent: 128 shards taken out of the index (their needles stay)
    for i in 0..u32::try_from(cap).unwrap() {
        let c = chunk(10_000 + i);
        let (path, offset, _) = s.store.locate(disk, &skey(&c, 0)).await.unwrap();
        let place = (volume_of(&path), offset);
        let row = *blake3::hash(&c.shards[0]).as_bytes();
        assert!(
            s.store
                .unlist_at(disk, &skey(&c, 0), row, place)
                .await
                .unwrap(),
            "shard {i}: the cap was not spent yet"
        );
    }
    // two of the rest are shards the disk will not hand over
    let mut stuck = Vec::new();
    for i in [128u32, 129] {
        let c = chunk(10_000 + i);
        let (path, offset, len) = s.store.locate(disk, &skey(&c, 0)).await.unwrap();
        let from = offset + shard_payload_at(len);
        stuck.push((
            skey(&c, 0),
            path.clone(),
            offset,
            flaky::plant(&path, from, from + u64::from(len), flaky::Hit::Eio, None),
        ));
    }
    crate::util::logging::tap();
    let t = round_totals(&s, disk, NOW).await;
    let events = crate::util::logging::tapped();
    assert!(
        stuck.iter().all(|(_, _, _, p)| p.fired() >= 4),
        "the shards were looked at in every look"
    );
    assert!(t.found.is_empty(), "{:?}", t.found);
    assert_eq!(
        (t.unlisted, t.unread, t.forgotten, t.transient),
        (0, 2, 0, 0),
        "an unlisting the writer refused is a shard kept for now"
    );
    assert_eq!(t.bad, 2, "the weekly count takes both");
    for (key, path, offset, _) in &stuck {
        let held = s.store.peek(disk, vec![*key]).await.unwrap();
        assert!(
            matches!(held[0], Held::Live { .. }),
            "{key:?}: {:?}",
            held[0]
        );
        assert!(!header_at(path, *offset).unwrap().unwrap().is_void());
    }
    assert!(
        !events
            .iter()
            .any(|e| e.message.contains("could not be unlisted")),
        "the scrub made an Error of a refusal the writer already told: {events:?}"
    );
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
    let Totals {
        found,
        transient,
        unread,
        forgotten,
        ..
    } = round_totals(&s, disk, NOW + 60).await;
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

/// X-NODE3-L-1: a read that meets an I/O error that stays used to answer `Unreadable` and nothing more: the
/// shard stayed listed - its group at 5 of 6 while the metadata says 6 - until the next deep scrub (every four
/// weeks), a compaction or an open found it. The read is a doubt now ([`ShardStore::take_unread`]) and the
/// scrub's very next step - a light one, the deep run is four weeks away - settles it by the policy: (a) the looks
/// from the device fail too (a latent sector error): unlisted, so its group rebuilds the position, the needle left
/// as it is; (b) they read whole (the read failed in passing: a cable, a controller): nothing is taken out. The
/// weekly count takes the unlisted shard once, through the step's own `bad_needles`. RED by the read not noting its
/// doubt: (a) stays listed and the step counts nothing.
#[tokio::test]
async fn x_node3_l_1_a_read_that_meets_an_error_that_stays_is_settled_by_the_next_scrub_step() {
    for looks_fail in [true, false] {
        let s = Stage0::with_volume(64 * 1024);
        let c = chunk(1);
        write(&s, &c, &[]).await;
        let disk = s.placement(c.pg).disks[2];
        fill(&s, disk, 40).await;
        // the first run, a deep one, is over: the next deep run is four weeks away
        let (deep, found) = round(&s, disk, NOW).await;
        assert!(deep && found.is_empty());
        let (path, offset, len) = s.store.locate(disk, &skey(&c, 2)).await.unwrap();
        let from = offset + shard_payload_at(len);
        let label = s
            .store
            .stats()
            .into_iter()
            .find(|d| d.disk == disk)
            .unwrap()
            .label;
        // the disk fails its reads: the read of the shard answers Unreadable, from the other shards the chunk is read
        s.store.faults().set(
            &label,
            azlin_proto::admin_doc::DiskFault {
                fail_reads: true,
                ..Default::default()
            },
        );
        let got = s.store.get(Some(disk), &skey(&c, 2), None).await;
        assert!(
            matches!(got, Err(crate::s3d::store::shard::GetError::Unreadable(_))),
            "looks_fail {looks_fail}: {got:?}"
        );
        s.store.faults().clear();
        // the looks of the policy: a latent sector error fails them all, a flake reads whole
        let planted = looks_fail
            .then(|| flaky::plant(&path, from, from + u64::from(len), flaky::Hit::Eio, None));
        let st = step(
            &s.store,
            &s.engine.scrub,
            s.engine.budgets.clone(),
            disk,
            NOW + 60,
        )
        .await
        .unwrap();
        assert!(!st.deep, "the next deep run is four weeks away");
        let held = s.store.peek(disk, vec![skey(&c, 2)]).await.unwrap();
        if looks_fail {
            assert_eq!(st.unlisted, 1, "{st:?}");
            assert_eq!(st.bad_needles(), 1, "the weekly count takes it once");
            assert_eq!(held[0], Held::Absent, "unlisted: its group rebuilds it");
            assert!(
                !header_at(&path, offset).unwrap().unwrap().is_void(),
                "the needle is left as it is"
            );
            drop(planted);
            // the group rebuilds the position at its home
            let r = s.pass(NOW + 120).await;
            let rebuilt: u64 = r
                .healed
                .iter()
                .filter(|(pg, _)| *pg == c.pg)
                .map(|(_, h)| h.rebuilt)
                .sum();
            assert_eq!(rebuilt, 1, "{:?}", r.healed);
        } else {
            assert_eq!((st.unlisted, st.unread, st.transient), (0, 0, 1), "{st:?}");
            assert!(matches!(held[0], Held::Live { .. }), "{:?}", held[0]);
            assert_eq!(st.bad_needles(), 0);
        }
        // told once: the next step has nothing of it
        let again = step(
            &s.store,
            &s.engine.scrub,
            s.engine.budgets.clone(),
            disk,
            NOW + 120,
        )
        .await
        .unwrap();
        assert_eq!(again.unlisted, 0, "counted again");
    }
}

/// X-DELTA-NODE5-2, the light scrub. An I/O error on a needle's HEADER page (the first 4 KiB of the
/// needle: for a one-page needle, all of it) was an `Err` of the whole walk, so the step failed at
/// its volume and the next pass, ten seconds later, met the same volume: the scrub stopped on that
/// disk for good and nothing was counted. The walk ends at the page now, the rows after it are
/// checked one by one (`light_volume`'s second phase), and the row of the needle whose header the
/// disk will not hand over is judged by the one policy - three looks from the device, 30 s apart -
/// and UNLISTED: the step passes the volume, the LATER volumes are scrubbed, the shard is taken out
/// (its needle left as it is) and rebuilt by its group, and the weekly count takes it. Every other
/// plant of the unlisting policy covers a payload; this one is the header of the needle. RED by the
/// fix reverted: the step answers the error of the read (`Input/output error`) at the first volume.
#[tokio::test]
async fn x_delta_node5_2_a_light_scrub_passes_a_volume_whose_needle_header_the_disk_will_not_read_and_unlists_the_shard(
) {
    let s = Stage0::with_volume(64 * 1024);
    let c = chunk(1);
    write(&s, &c, &[]).await;
    let disk = s.placement(c.pg).disks[2];
    fill(&s, disk, 40).await;
    // the first run, a deep one, is over: the next deep run is four weeks away
    let (deep, found) = round(&s, disk, NOW).await;
    assert!(deep && found.is_empty());
    let (path, offset, _) = s.store.locate(disk, &skey(&c, 2)).await.unwrap();
    let (dir, _) = s.store.paths(disk).unwrap();
    // the header read of a walk, and of every look at the needle, starts at its first byte
    let planted = flaky::plant(&path, offset, offset + 1, flaky::Hit::Eio, None);
    let t = try_round_totals(&s, disk, NOW + 60).await.expect(
        "the scrub step answered the error of a header page the disk will not read: it stands on that volume for good",
    );
    assert!(
        planted.fired() >= 4,
        "the walk's two reads and the policy's looks: {}",
        planted.fired()
    );
    assert_eq!(
        flaky::pauses(&dir),
        vec![volume::UNREAD_GAP, volume::UNREAD_GAP],
        "the policy waited between its looks, once for the volume"
    );
    drop(planted);
    let broken = volume_of(&path);
    assert!(
        t.volumes.first() == Some(&broken) && t.volumes.iter().any(|v| *v > broken),
        "the round did not go past the volume: {:?} (broken {broken})",
        t.volumes
    );
    assert!(t.found.is_empty(), "{:?}", t.found);
    assert_eq!(
        (t.unlisted, t.unread, t.forgotten, t.transient),
        (1, 0, 0, 0)
    );
    assert_eq!(t.bad, 1, "the weekly count takes the unlisted shard");
    let held = s.store.peek(disk, vec![skey(&c, 2)]).await.unwrap();
    assert_eq!(held[0], Held::Absent, "its row went: its group rebuilds it");
    assert!(
        header_at(&path, offset)
            .unwrap()
            .is_some_and(|h| !h.is_void()),
        "nothing is voided on a header that never came"
    );
    // the group rebuilds the position at its home, a fresh needle at a new place
    let r = s.pass(NOW + 120).await;
    let rebuilt: u64 = r
        .healed
        .iter()
        .filter(|(pg, _)| *pg == c.pg)
        .map(|(_, h)| h.rebuilt)
        .sum();
    assert_eq!(rebuilt, 1, "{:?}", r.healed);
    assert_eq!(
        read(&s, disk, &c, 2).await.as_deref(),
        Some(&c.shards[2][..])
    );
}

/// X-DELTA-NODE8-4: the light round read the SEALED volumes, and the rebuild leaves a volume unsealed at a header page
/// the disk will not hand over (X-DELTA-NODE6-2): every row of that volume before the break was checked by the deep scrub
/// alone, four weeks apart, on the very disk whose other rows most need the cheap round. The light round takes the volumes
/// that are sealed and the ones that are not the newest now; the newest is the volume taking writes, whose end is the
/// writer's to say. Here the second volume of a disk has a page that stays unread through the rebuild of the disk's index:
/// the volume is left unsealed, and the light round checks it and not the newest. RED by the fix reverted: the round's
/// volumes are the sealed ones and the broken one is not among them.
#[tokio::test]
async fn x_delta_node8_4_a_light_scrub_checks_a_volume_the_rebuild_left_unsealed_at_a_break_and_not_the_one_taking_writes(
) {
    let s = Stage0::with_volume(64 * 1024);
    let c = chunk(1);
    write(&s, &c, &[]).await;
    let disk = s.placement(c.pg).disks[2];
    fill(&s, disk, 120).await;
    // the first run, a deep one, is over: the next deep run is four weeks away
    let (deep, found) = round(&s, disk, NOW).await;
    assert!(deep && found.is_empty());
    let volumes = s.store.volumes(disk).await.unwrap();
    assert!(
        volumes.len() >= 4,
        "too few volumes for one in the middle: {volumes:?}"
    );
    // the third needle of the second volume: its page is the one the disk will not hand over
    let middle = volumes[1].id;
    let mut here = Vec::new();
    for i in 0..120 {
        let (path, offset, _) = s
            .store
            .locate(disk, &skey(&chunk(10_000 + i), 0))
            .await
            .unwrap();
        if volume_of(&path) == middle {
            here.push((path, offset));
        }
    }
    assert!(here.len() >= 3, "{here:?}");
    let (path, at) = here[2].clone();
    // the disk's index is lost, and the rebuild at the next open walks into the page
    let (_, index) = s.store.paths(disk).unwrap();
    let Stage0 {
        _dir,
        store,
        map,
        engine,
    } = s;
    assert_eq!(Arc::strong_count(&store), 1, "the store is held elsewhere");
    drop(store);
    for suffix in ["", "-wal", "-shm"] {
        let mut file = index.clone().into_os_string();
        file.push(suffix);
        let _ = std::fs::remove_file(file);
    }
    let planted = flaky::plant(&path, at, at + 1, flaky::Hit::Eio, None);
    let store = store12_readers(_dir.path(), 64 * 1024, 1);
    assert!(planted.fired() > 0, "the rebuild never read the page");
    drop(planted);
    let s = Stage0 {
        _dir,
        store,
        map,
        engine,
    };
    let after = s.store.volumes(disk).await.unwrap();
    let newest = after.last().unwrap().id;
    let broken = volume_of(&path);
    assert!(
        broken < newest && after.iter().any(|v| v.id == broken && !v.sealed),
        "the rebuild did not leave the volume with the break unsealed: {after:?} (broken {broken})"
    );
    let t = round_totals(&s, disk, NOW + 60).await;
    assert!(
        t.volumes.contains(&broken),
        "the light round did not check the volume left unsealed at the break: {:?} (broken {broken})",
        t.volumes
    );
    assert!(
        !t.volumes.contains(&newest),
        "the light round read the volume taking writes: {:?} (newest {newest})",
        t.volumes
    );
    assert!(t.found.is_empty(), "{:?}", t.found);
}

/// X-DELTA-NODE5-2, the deep scrub: the same page, and the same step that was an `Err`. And the deep
/// scrub keeps its word that every byte of every volume is read: the walk stops at the page, so the
/// live rows of the volume from there on are read whole by a pass of their own (the light scrub has
/// one; the deep scrub had none). Here the volume's first needle is the one with the header the disk
/// will not hand over and a needle behind it has a rotted byte: the shard of the page is unlisted, the
/// rotted one is a finding (the writer looks at it again and voids it) and the healthy ones behind the
/// break are no finding. RED by the fix reverted: the step answers the error; with the pass removed:
/// the rotted shard is never found.
#[tokio::test]
async fn x_delta_node5_2_a_deep_scrub_passes_a_header_the_disk_will_not_read_and_reads_the_rest_of_its_volume(
) {
    let s = Stage0::with_volume(64 * 1024);
    let c = chunk(1);
    write(&s, &c, &[]).await;
    let disk = s.placement(c.pg).disks[2];
    fill(&s, disk, 40).await;
    let (path, offset, _) = s.store.locate(disk, &skey(&c, 2)).await.unwrap();
    // a shard behind it in the same volume, with a rotted byte in its payload
    let mut behind = None;
    for i in 3..40u32 {
        let k = chunk(10_000 + i);
        let (p, o, len) = s.store.locate(disk, &skey(&k, 0)).await.unwrap();
        if p == path && o > offset {
            behind = Some((k, o, len));
            break;
        }
    }
    let (rotted, rot_offset, rot_len) = behind.expect("a shard behind the first one");
    flip(&path, rot_offset + shard_payload_at(rot_len) + 100);
    let planted = flaky::plant(&path, offset, offset + 1, flaky::Hit::Eio, None);
    let t = try_round_totals(&s, disk, NOW)
        .await
        .expect("the deep scrub's step answered the error of a header page the disk will not read");
    assert!(planted.fired() >= 3, "{}", planted.fired());
    drop(planted);
    assert_eq!(
        t.found.len(),
        1,
        "the rotted shard behind the break is the one finding: {:?}",
        t.found
    );
    assert_eq!(t.found[0].key, skey(&rotted, 0));
    assert!(
        t.found[0].what.contains("walk of its volume stopped"),
        "it was found by the pass behind the break: {}",
        t.found[0].what
    );
    assert_eq!(
        (t.unlisted, t.forgotten, t.unread, t.transient),
        (1, 1, 0, 0)
    );
    assert_eq!(
        t.bad, 2,
        "the weekly count takes the finding and the shard unlisted"
    );
    let held = s
        .store
        .peek(disk, vec![skey(&c, 2), skey(&rotted, 0)])
        .await
        .unwrap();
    assert_eq!(held[0], Held::Absent, "the shard of the page is unlisted");
    assert_eq!(held[1], Held::Absent, "the rotted shard is taken out");
    assert!(
        header_at(&path, offset)
            .unwrap()
            .is_some_and(|h| !h.is_void()),
        "the needle of the page is left as it is"
    );
    // every other shard of that volume is still listed: nothing behind the break was condemned
    for i in 0..40u32 {
        let k = chunk(10_000 + i);
        if k.id == rotted.id {
            continue;
        }
        let (p, _, _) = s.store.locate(disk, &skey(&k, 0)).await.unwrap();
        if p == path {
            let h = s.store.peek(disk, vec![skey(&k, 0)]).await.unwrap();
            assert!(matches!(h[0], Held::Live { .. }), "shard {i}: {:?}", h[0]);
        }
    }
    assert_eq!(t.volumes.first(), Some(&volume_of(&path)));
    assert!(
        t.volumes.len() >= 2,
        "the round did not go on: {:?}",
        t.volumes
    );
}

/// X-DELTA-NODE5-2, the flake and the second time. (a) The first read of the header fails and the second
/// look from the device is whole - a cable, a controller - and the walk goes on: nothing is a doubt, a
/// finding or unlisted. (b) The same page fails again at a LATER pass, and now for good: a normal doubt
/// again, settled by the policy and unlisted. Both through the steps a node runs.
#[tokio::test]
async fn x_delta_node5_2_a_header_that_fails_once_is_a_flake_and_the_same_page_failing_later_is_a_doubt_again(
) {
    let s = Stage0::with_volume(64 * 1024);
    let c = chunk(1);
    write(&s, &c, &[]).await;
    let disk = s.placement(c.pg).disks[2];
    fill(&s, disk, 40).await;
    let (path, offset, _) = s.store.locate(disk, &skey(&c, 2)).await.unwrap();
    // (a) the first, deep round: one read of the header fails, the second look is whole
    let once = flaky::plant(&path, offset, offset + 1, flaky::Hit::Eio, Some(1));
    let t = try_round_totals(&s, disk, NOW).await.unwrap();
    assert_eq!(once.fired(), 1, "the fault did not fire");
    drop(once);
    assert!(t.found.is_empty(), "{:?}", t.found);
    assert_eq!(
        (t.unlisted, t.unread, t.forgotten, t.transient, t.bad),
        (0, 0, 0, 0, 0),
        "one failed read of a header is nothing: the second look read it"
    );
    let held = s.store.peek(disk, vec![skey(&c, 2)]).await.unwrap();
    assert!(matches!(held[0], Held::Live { .. }), "{:?}", held[0]);
    // (b) a later light round: the page fails every read
    let stuck = flaky::plant(&path, offset, offset + 1, flaky::Hit::Eio, None);
    let t = try_round_totals(&s, disk, NOW + 60).await.unwrap();
    assert!(stuck.fired() >= 4, "{}", stuck.fired());
    drop(stuck);
    assert_eq!((t.unlisted, t.bad), (1, 1), "{:?}", t.found);
    let held = s.store.peek(disk, vec![skey(&c, 2)]).await.unwrap();
    assert_eq!(held[0], Held::Absent);
}

/// X-DELTA-NODE5-2, the loop a node runs. A step that fails left only a trace: an Error `scrub` event,
/// "the scrub step failed", every ten seconds for as long as the volume stood in the way, and the
/// disk's deep run never ended. Through `scrub_loop` on a stage: the loop's passes end the deep run of
/// the disk with a header the disk will not hand over, no pass says a step failed, and the weekly record
/// of the disk takes the one shard unlisted. RED by the fix reverted: the run does not end in 40 passes
/// and every pass of them says "the scrub step failed".
#[tokio::test]
async fn x_delta_node5_2_the_scrub_loop_ends_its_run_past_a_header_the_disk_will_not_read_and_never_says_a_step_failed(
) {
    let s = Stage0::with_volume(64 * 1024);
    let c = chunk(1);
    write(&s, &c, &[]).await;
    let disk = s.placement(c.pg).disks[2];
    fill(&s, disk, 40).await;
    let (path, offset, _) = s.store.locate(disk, &skey(&c, 2)).await.unwrap();
    let (dir, _) = s.store.paths(disk).unwrap();
    let planted = flaky::plant(&path, offset, offset + 1, flaky::Hit::Eio, None);
    crate::util::logging::tap();
    let host = s.host(NOW, 10);
    let looper = tokio::spawn(crate::s3d::pg::scrub_loop(host.clone()));
    let mut passes = 0u32;
    for _ in 0..40 {
        host.pass().await;
        passes += 1;
        if s.engine.scrub.get(disk, &dir).deep_done_at.is_some() {
            break;
        }
    }
    looper.abort();
    let events = crate::util::logging::tapped();
    drop(planted);
    let failed: Vec<&str> = events
        .iter()
        .map(|e| e.message.as_str())
        .filter(|m| m.contains("the scrub step failed"))
        .collect();
    assert!(
        s.engine.scrub.get(disk, &dir).deep_done_at.is_some(),
        "the deep run did not end in {passes} passes; the loop said {} times that a step failed: {:?}",
        failed.len(),
        failed.first()
    );
    assert!(
        failed.is_empty(),
        "the loop said a step failed {} times: {:?}",
        failed.len(),
        failed.first()
    );
    let label = s
        .store
        .stats()
        .into_iter()
        .find(|d| d.disk == disk)
        .unwrap()
        .label;
    assert_eq!(
        host.life.scrub_bad_of(&label),
        1,
        "the weekly record of the disk takes the shard the loop unlisted"
    );
    let held = s.store.peek(disk, vec![skey(&c, 2)]).await.unwrap();
    assert_eq!(held[0], Held::Absent);
}

/// X-DELTA-NODE5-9, the scrub. The policy counted every `io::Error` as the disk's failing look - EMFILE
/// and ENFILE (a node short of file descriptors under a connection storm on the S3 front), ENOMEM and EINTR
/// too - while the reader and the writer of the same store already tell the server's shortage from the
/// disk's error. A node short of descriptors for longer than the policy's two pauses unlisted the shards
/// its scrub had doubts about - up to 128 in ten minutes - and counted them toward the disk's DRAIN
/// advice. A look the server could not make is no look and no doubt now: the shard is kept and asked again
/// by a later round, nothing is counted against the disk (`Step::short` is not in `bad_needles`). (a) the
/// scan's read and the first look fail with EIO and the policy's two looks meet a shortage: a doubt that
/// nothing settled, kept; (b) the shortage from the first look on: no doubt is made, no pause either. The
/// control at the same size: EIO on every look is the disk's and unlists, as before. RED by the shortage
/// read as the disk's failing look: (a) unlists the shard and counts it.
#[tokio::test]
async fn x_delta_node5_9_a_server_short_of_file_descriptors_is_no_failing_look_of_the_disk_and_unlists_nothing(
) {
    // (what the disk gives at the scan's read and the first look, what every look after that gets)
    for (eio_first, hit, shortage) in [
        (true, flaky::Hit::Emfile, true),
        (false, flaky::Hit::Emfile, true),
        (false, flaky::Hit::Eio, false),
    ] {
        let s = Stage0::with_volume(64 * 1024);
        let c = chunk(1);
        write(&s, &c, &[]).await;
        let disk = s.placement(c.pg).disks[2];
        fill(&s, disk, 40).await;
        let (path, offset, len) = s.store.locate(disk, &skey(&c, 2)).await.unwrap();
        let (dir, _) = s.store.paths(disk).unwrap();
        let from = offset + shard_payload_at(len);
        let to = from + u64::from(len);
        let first = eio_first.then(|| flaky::plant(&path, from, to, flaky::Hit::Eio, Some(2)));
        let rest = flaky::plant(&path, from, to, hit, None);
        let t = round_totals(&s, disk, NOW).await;
        let what = format!("eio first {eio_first}, {hit:?}");
        assert!(rest.fired() >= 1, "{what}: the fault did not fire");
        drop((first, rest));
        let held = s.store.peek(disk, vec![skey(&c, 2)]).await.unwrap();
        assert!(t.found.is_empty(), "{what}: {:?}", t.found);
        if shortage {
            assert_eq!(
                (
                    t.short,
                    t.unlisted,
                    t.unread,
                    t.forgotten,
                    t.transient,
                    t.bad
                ),
                (1, 0, 0, 0, 0, 0),
                "{what}: a server short of file descriptors was counted against the disk"
            );
            assert!(
                matches!(held[0], Held::Live { .. }),
                "{what}: {:?}",
                held[0]
            );
            assert!(
                header_at(&path, offset)
                    .unwrap()
                    .is_some_and(|h| !h.is_void()),
                "{what}: the needle was marked void"
            );
            // a doubt that the policy looked at twice waits twice; no doubt, no wait
            let pauses = flaky::pauses(&dir).len();
            assert_eq!(pauses, if eio_first { 2 } else { 0 }, "{what}: the pauses");
        } else {
            assert_eq!(
                (t.short, t.unlisted, t.bad),
                (0, 1, 1),
                "{what}: an EIO on every look is the disk's"
            );
            assert_eq!(held[0], Held::Absent, "{what}");
        }
    }
}

/// X-DELTA-NODE5-9, the loop a node runs: the weekly count that drains a disk - `scrub_loop` tells the
/// node's record of the disk what each step found - does not move for a node short of file descriptors,
/// and moves for the same shard when the disk's reads fail with EIO. RED by the shortage read as the disk's
/// failing look: the record takes the shard.
#[tokio::test]
async fn x_delta_node5_9_the_scrub_loop_counts_nothing_against_a_disk_for_a_server_short_of_file_descriptors(
) {
    for (hit, counted) in [(flaky::Hit::Emfile, 0u64), (flaky::Hit::Eio, 1)] {
        let s = Stage0::with_volume(64 * 1024);
        let c = chunk(1);
        write(&s, &c, &[]).await;
        let disk = s.placement(c.pg).disks[2];
        fill(&s, disk, 40).await;
        let (path, offset, len) = s.store.locate(disk, &skey(&c, 2)).await.unwrap();
        let (dir, _) = s.store.paths(disk).unwrap();
        let from = offset + shard_payload_at(len);
        let planted = flaky::plant(&path, from, from + u64::from(len), hit, None);
        let host = s.host(NOW, 10);
        let looper = tokio::spawn(crate::s3d::pg::scrub_loop(host.clone()));
        for _ in 0..40 {
            host.pass().await;
            if s.engine.scrub.get(disk, &dir).deep_done_at.is_some() {
                break;
            }
        }
        looper.abort();
        drop(planted);
        assert!(
            s.engine.scrub.get(disk, &dir).deep_done_at.is_some(),
            "{hit:?}: the deep run did not end"
        );
        let label = s
            .store
            .stats()
            .into_iter()
            .find(|d| d.disk == disk)
            .unwrap()
            .label;
        assert_eq!(
            host.life.scrub_bad_of(&label),
            counted,
            "{hit:?}: the weekly count of the disk"
        );
        let held = s.store.peek(disk, vec![skey(&c, 2)]).await.unwrap();
        assert_eq!(
            matches!(held[0], Held::Live { .. }),
            counted == 0,
            "{hit:?}: {:?}",
            held[0]
        );
    }
}

/// X-DELTA-NODE5-10: one rotting disk paced the scrub of every disk. A step with doubts - a needle the disk
/// will not hand over, which a rotting disk has in every volume - waits twice half a minute inside the
/// policy and takes a minute or two; the scrub's loop joined every disk's step, so the pass waited for the
/// slowest and the volumes of the HEALTHY disks went one in 70 to 130 seconds instead of one in ten - on
/// 16 TB disks that is weeks of waiting in the pauses alone, and the four weeks of the deep scrub were gone
/// for every disk. Through `scrub_loop` on a stage whose second disk has a needle it will not hand over and
/// whose pause is HELD (the thread of its step stands in the policy's pause, as it does for half a minute on a
/// node): the first pass comes back after the loop's bound, with the healthy disk's volume checked and the
/// slow disk's step still running; each later pass checks the healthy disk's NEXT volume while the slow
/// disk's step stands where it is - and is not started a second time; and when the pause goes on, the step
/// ends and its shard is counted and unlisted. RED by the loop joining every step: the first pass does not
/// come back while the pause is held.
#[tokio::test]
async fn x_delta_node5_10_a_disk_whose_step_waits_in_the_policy_does_not_pace_the_scrub_of_the_others(
) {
    let s = Stage0::with_volume(64 * 1024);
    let c = chunk(1);
    write(&s, &c, &[]).await;
    let (slow, healthy) = (s.placement(c.pg).disks[2], s.placement(c.pg).disks[3]);
    fill(&s, slow, 40).await;
    // enough volumes that its deep run is still going on after the passes below (64 KiB volumes: about 16 needles)
    fill(&s, healthy, 100).await;
    let (path, offset, len) = s.store.locate(slow, &skey(&c, 2)).await.unwrap();
    let from = offset + shard_payload_at(len);
    let planted = flaky::plant(&path, from, from + u64::from(len), flaky::Hit::Eio, None);
    let (slow_dir, _) = s.store.paths(slow).unwrap();
    let (healthy_dir, _) = s.store.paths(healthy).unwrap();
    let held = flaky::hold(&slow_dir);
    let host = s.host(NOW, 10);
    // a stage waits for the steps of a pass ten minutes (they end in a moment) and a node the pace, ten
    // seconds: the held step must not make the test wait for either
    host.set_scrub_bound(Duration::from_secs(6));
    let looper = tokio::spawn(crate::s3d::pg::scrub_loop(host.clone()));
    let volume_of_healthy = || s.engine.scrub.get(healthy, &healthy_dir).deep_volume;
    // the first pass starts the steps of every disk; the slow one stands in its pause, the pass waits
    // the bound for it and goes on
    tokio::time::timeout(Duration::from_secs(60), host.pass())
        .await
        .expect("the pass waited for the step of a disk that stands in the policy's pause");
    for _ in 0..200 {
        if held.stuck() > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(held.stuck(), 1, "the slow disk's step is not in its pause");
    let mut healthy_at = vec![volume_of_healthy()];
    assert!(
        healthy_at[0] > 0,
        "the healthy disk's first volume was not checked in the first pass"
    );
    // the next passes: the healthy disk goes on, a volume each, and the slow disk's step is left alone
    for _ in 0..3 {
        // a pass waits for the steps it started and for nothing else: it comes back long before the bound
        let began = std::time::Instant::now();
        tokio::time::timeout(Duration::from_secs(30), host.pass())
            .await
            .expect("a pass waited for the slow disk's step");
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "a pass took {:?}: it waited for the slow disk's step, which no pass started",
            began.elapsed()
        );
        healthy_at.push(volume_of_healthy());
    }
    assert!(
        healthy_at.windows(2).all(|w| w[1] > w[0]),
        "the healthy disk did not go one volume a pass while the slow one waited: {healthy_at:?}"
    );
    let slow_state = s.engine.scrub.get(slow, &slow_dir);
    assert_eq!(
        slow_state.deep_volume, 0,
        "the slow disk's step ended while its pause was held"
    );
    assert_eq!(
        flaky::pauses(&slow_dir).len(),
        1,
        "the slow disk was stepped again while its step ran: {:?}",
        flaky::pauses(&slow_dir)
    );
    // the pause goes on: the step ends, and the shard it could not read is unlisted and counted
    held.release();
    let label = s
        .store
        .stats()
        .into_iter()
        .find(|d| d.disk == slow)
        .unwrap()
        .label;
    for _ in 0..40 {
        host.pass().await;
        if host.life.scrub_bad_of(&label) > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    looper.abort();
    assert_eq!(
        host.life.scrub_bad_of(&label),
        1,
        "the slow disk's step was not counted when it ended"
    );
    assert!(s.engine.scrub.get(slow, &slow_dir).deep_volume > 0);
    let held_row = s.store.peek(slow, vec![skey(&c, 2)]).await.unwrap();
    assert_eq!(
        held_row[0],
        Held::Absent,
        "the shard the disk would not hand over was not unlisted"
    );
    drop(planted);
}

/// D11 (X-DELTA-NODE-INIT-26, B3-12; ARCH29 9.10.10; `planning/architecture.md` S40): the deep scrub, the code that
/// replaces the block store's slot audit, is due four weeks after the last one ended - and when the last one is
/// stamped AHEAD of the clock (a bad RTC before SNTP kept it in the state file) it is no run: due, at any distance.
/// Before, the wait saturated to zero and a stamp six days ahead stopped the scrub for those days plus four weeks.
#[test]
fn d11_a_deep_scrub_stamped_in_the_future_is_due_at_any_distance() {
    let done = |at: i64| DiskScrub {
        deep_done_at: Some(at),
        ..DiskScrub::default()
    };
    for ahead in [601, 3_600, 86_400, 6 * 86_400, 400 * 86_400] {
        assert!(
            done(NOW + ahead).deep_due(NOW),
            "{ahead} s ahead stopped the scrub"
        );
    }
    for ahead in [0, 5, 600] {
        assert!(
            !done(NOW + ahead).deep_due(NOW),
            "{ahead} s ahead ended just now"
        );
    }
    let every = DEEP_SCRUB_SECS.to_i64();
    assert!(
        !done(NOW - every + 1).deep_due(NOW),
        "a second short of four weeks"
    );
    assert!(done(NOW - every).deep_due(NOW), "four weeks");
}

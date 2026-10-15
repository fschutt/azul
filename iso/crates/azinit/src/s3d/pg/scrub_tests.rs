//! The scrubs on one server: a flipped bit and a broken header are found, taken out and
//! rebuilt; the scrub's place survives a restart.

use std::io::{Read, Seek, SeekFrom, Write};

use super::*;
use crate::s3d::pg::tests::{chunk, put_on, read, skey, write, Stage0};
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
    assert!(st.deep_due(NOW + DEEP_SCRUB_SECS));
    fresh.request(disk, true);
    let next = step(&s.store, &fresh, s.engine.budgets.clone(), disk, NOW + 10)
        .await
        .unwrap();
    assert!(next.deep, "the operator asked for a deep run");
}

//! What repair does while two maps are in dispute: it copies, and it removes nothing.

use std::os::unix::fs::FileExt;

use azlin_proto::placement::DiskId;

use super::tests::{chunk, read, skey, write, written_around, Chunk, Stage0};
use crate::s3d::store::shard::volume::header_at;
use crate::s3d::store::shard::Switch;

/// Later than any shard the tests write, so none counts as young.
const NOW: i64 = 4_000_000_000;

fn stage() -> (Switch, Stage0) {
    let switch = Switch::default();
    let stage = Stage0::asking(4 << 20, 1, switch.ask());
    (switch, stage)
}

/// Shard 0 of `c` goes bad on its disk, and a reader notices it. The disk, the file and the place there.
async fn rot(s: &Stage0, c: &Chunk) -> (DiskId, std::path::PathBuf, u64) {
    let home = s.placement(c.pg).disks[0];
    let (path, offset, len) = s.store.locate(home, &skey(c, 0)).await.unwrap();
    let file = std::fs::OpenOptions::new().write(true).open(&path);
    let from = offset + azlin_proto::needle::shard_payload_at(len);
    file.unwrap().write_all_at(b"rotten", from).unwrap();
    assert_eq!(read(s, home, c, 0).await, None);
    (home, path, offset)
}

/// RED when a bad shard keeps its row during a dispute: it then counts as there, and the chunk stays at 5 of 6 until the
/// dispute is settled.
#[tokio::test]
async fn a_rotten_shard_is_replaced_during_a_dispute() {
    let (switch, s) = stage();
    let c = chunk(1);
    write(&s, &c, &[]).await;
    switch.begin();
    let (home, path, offset) = rot(&s, &c).await;
    s.pass(NOW).await;
    let good = read(&s, home, &c, 0).await;
    assert_eq!(good.as_deref(), Some(&c.shards[0][..]));
    assert!(!header_at(&path, offset).unwrap().unwrap().is_void());
}

/// RED when something is written that nobody could check, or when the bad shard is marked as gone for good.
#[tokio::test]
async fn with_three_good_others_a_rotten_shard_is_not_replaced_and_stays_on_the_disk() {
    let (switch, s) = stage();
    let c = chunk(1);
    write(&s, &c, &[4, 5]).await;
    switch.begin();
    let (home, path, offset) = rot(&s, &c).await;
    let report = s.pass(NOW).await;
    let rebuilt: u64 = report.healed.iter().map(|(_, h)| h.rebuilt).sum();
    assert_eq!(rebuilt, 0);
    assert_eq!(read(&s, home, &c, 0).await, None);
    assert!(!header_at(&path, offset).unwrap().unwrap().is_void());
    for pos in 1..4u8 {
        let disk = s.placement(c.pg).disks[usize::from(pos)];
        let there = read(&s, disk, &c, pos).await;
        assert_eq!(there.as_deref(), Some(&c.shards[usize::from(pos)][..]));
    }
}

/// A shard lies on a substitute and goes home. RED when the copy on the substitute goes during the dispute, when it does
/// not go home at all, or when the server says "settled" although old copies are left: the next server would go down.
#[tokio::test]
async fn repair_copies_home_and_leaves_the_old_copy() {
    let (switch, s) = stage();
    let c = chunk(6);
    let (home, substitute) = written_around(&s, &c).await;
    switch.begin();
    for _ in 0..2 {
        s.pass(NOW).await;
        for disk in [home, substitute] {
            let copy = read(&s, disk, &c, 5).await;
            assert_eq!(copy.as_deref(), Some(&c.shards[5][..]), "disk {disk}");
        }
        assert!(!s.engine.health().settled);
    }
    switch.settle();
    s.pass(NOW).await;
    assert_eq!(read(&s, substitute, &c, 5).await, None);
    assert!(read(&s, home, &c, 5).await.is_some());
    s.pass(NOW).await;
    assert!(s.engine.health().settled);
}

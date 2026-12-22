//! REVIEW27 regression tests (REGRESS27): one per finding, each reproducing the failure on the code REVIEW27
//! read. A known open bug is `#[ignore = "RNN open: ..."]`; its fix lane removes the marker in the commit of the
//! fix. Index: iso/docs/REVIEW27-TESTS.md.
//!
//! R02's compaction half (fixed by 706747fe: the copy is refreshed after each window): a child of `pg::compact`, so it runs a compaction through the PG engine as
//! the node does. The shard index half is `shard.rs`'s r02 test (fixed by 4658fff4).

use std::collections::BTreeSet;
use std::time::Duration;

use crate::s3d::pg::tests::{chunks, skey, write, Stage0};
use crate::s3d::store::shard::index::{Index, IndexConfig};
use crate::s3d::store::shard::volume::volume_numbers;
use crate::s3d::store::shard::INDEX_COPY;

const NOW: i64 = 4_000_000_000;

/// R02, compaction half: the disk's index copy is taken hourly only, and a compaction never refreshes it. For up
/// to an hour after a compaction window the copy names the volumes the window deleted, so an index restored from
/// it (the SSD that holds the indexes died, or the index is found broken) points at volumes that are gone. After
/// a compaction the copy must name no volume the disk no longer holds (REVIEW27's fix: `copy_index` after each
/// window).
#[tokio::test]
async fn r02_after_a_compaction_the_index_copy_names_no_deleted_volume() {
    let s = Stage0::with_volume(64 * 1024);
    // 60 chunks, every other one deleted on all its homes: dead bytes on every disk
    let cs = chunks(60);
    for c in &cs {
        write(&s, c, &[]).await;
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
    // the disk with the most sealed volumes
    let mut disk = 1u32;
    let mut most = 0usize;
    for d in 1..=12u32 {
        let sealed = s
            .store
            .volumes(d)
            .await
            .unwrap()
            .iter()
            .filter(|v| v.sealed)
            .count();
        if sealed > most {
            most = sealed;
            disk = d;
        }
    }
    assert!(most > 0, "a disk with sealed volumes to compact");
    // the hourly copy, taken before the night's compaction
    assert!(s.store.copy_index(disk).await.unwrap() > 0);
    let (shard_dir, _) = s.store.paths(disk).unwrap();
    let before: BTreeSet<u32> = volume_numbers(&shard_dir).unwrap().into_iter().collect();
    let r = s.pass(NOW).await;
    assert!(r.tasks.is_empty(), "every group whole: {:?}", r.tasks);
    s.engine
        .start_compaction(s.store.clone(), &s.map, 1, disk, NOW)
        .unwrap();
    let mut end = None;
    for _ in 0..1200 {
        if let Some(p) = s.engine.compaction(disk) {
            if !p.status.starts_with("running") && !p.status.starts_with("aborting") {
                end = Some(p);
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let end = end.expect("the compaction ended");
    assert_eq!(end.status, "done");
    assert!(s.store.has_disk(disk), "the disk is back in service");
    let on_disk: BTreeSet<u32> = volume_numbers(&shard_dir).unwrap().into_iter().collect();
    // a compaction that deleted nothing proves nothing about the copy
    let deleted: Vec<u32> = before.difference(&on_disk).copied().collect();
    assert!(
        !deleted.is_empty(),
        "the compaction deleted no volume: {before:?} before, {on_disk:?} after"
    );
    let written: Vec<u32> = on_disk.difference(&before).copied().collect();
    assert!(
        !written.is_empty(),
        "the compaction wrote no volume: {before:?} before, {on_disk:?} after"
    );
    let copy = shard_dir.join(INDEX_COPY);
    assert!(copy.exists(), "the disk keeps an index copy");
    let named: BTreeSet<u32> = Index::open_reader(&copy, IndexConfig::default())
        .unwrap()
        .volumes()
        .unwrap()
        .into_iter()
        .map(|v| v.id)
        .collect();
    let gone: Vec<u32> = named
        .iter()
        .copied()
        .filter(|v| !on_disk.contains(v))
        .collect();
    assert!(
        gone.is_empty(),
        "R02: after the compaction, disk {disk}'s index copy still names volumes the compaction deleted \
         ({gone:?}; on the disk: {on_disk:?}): an index restored from it would point at them"
    );
    // and it names every volume that holds live shards, the compaction's new ones among them: an
    // index restored from it finds every shard
    let live: Vec<u32> = s
        .store
        .volumes(disk)
        .await
        .unwrap()
        .into_iter()
        .filter(|v| v.live > 0)
        .map(|v| v.id)
        .collect();
    assert!(
        written.iter().all(|v| live.contains(v)),
        "the new volumes hold live shards: {written:?}, live {live:?}"
    );
    let unnamed: Vec<u32> = live
        .iter()
        .copied()
        .filter(|v| !named.contains(v))
        .collect();
    assert!(
        unnamed.is_empty(),
        "disk {disk}'s index copy does not name the volumes {unnamed:?} that hold live shards \
         (it names {named:?}): an index restored from it would lose them"
    );
}

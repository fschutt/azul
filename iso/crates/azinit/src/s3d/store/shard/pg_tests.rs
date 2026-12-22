//! What the PG engine needs from a disk: many digests at once, what a disk holds under a key
//! (live, deleted or nothing), taking a disk out of service and back, and a compaction's commit.

use super::index::{Change, Index, IndexConfig, Moved, VolumeRow};
use super::tests::{cfg, chunk, open, payload, pg_of, put, skey};
use super::volume::Found;
use super::*;
use azlin_proto::needle::shard_table_len;

#[tokio::test]
async fn a_disk_answers_many_pg_digests_at_once_in_the_order_asked() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1], cfg());
    let (a, b) = (chunk(1), chunk(2));
    put(&store, 1, a, 0, 1000).await;
    put(&store, 1, b, 3, 1000).await;
    let empty = (0u32..)
        .find(|p| *p != pg_of(&a) && *p != pg_of(&b))
        .unwrap();
    let got = store
        .digests(1, vec![pg_of(&b), empty, pg_of(&a)])
        .await
        .unwrap();
    assert_eq!(got.len(), 3);
    assert_eq!(got[0], store.digest(1, pg_of(&b)).await.unwrap());
    assert_eq!(
        got[1],
        PgDigest::default(),
        "a group the disk has nothing of"
    );
    assert_eq!(got[2], store.digest(1, pg_of(&a)).await.unwrap());
    assert!(got[2].shards >= 1);
    let too_many = store.digests(1, vec![0; MAX_DIGESTS + 1]).await;
    assert!(too_many.is_err(), "a request past the cap is refused");
    assert!(store.digests(9, vec![1]).await.is_err(), "no such disk");
}

#[tokio::test]
async fn peek_tells_live_deleted_and_absent_shards_apart() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1], cfg());
    let (a, b) = (chunk(1), chunk(2));
    let ra = put(&store, 1, a, 0, 1000).await;
    let rb = put(&store, 1, b, 1, 1000).await;
    assert!(store.delete(1, &skey(b, 1)).await.unwrap());
    let held = store
        .peek(1, vec![skey(a, 0), skey(b, 1), skey(chunk(3), 2)])
        .await
        .unwrap();
    match held[0] {
        Held::Live {
            len,
            blake3,
            epoch,
            written_at,
        } => {
            assert_eq!((len, blake3, epoch), (1000, ra.blake3, ra.epoch));
            assert!(written_at > 0);
            assert_eq!(blake3, *blake3::hash(&payload(&a, 0, 1000)).as_bytes());
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(held[1], Held::Dead { blake3: rb.blake3 });
    assert_eq!(held[2], Held::Absent);
    assert!(store.peek(1, vec![skey(a, 0); MAX_PEEK + 1]).await.is_err());
}

#[tokio::test]
async fn a_detached_disk_serves_nothing_until_it_is_attached_again_whole() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1, 2], cfg());
    let a = chunk(1);
    put(&store, 1, a, 0, 1000).await;
    let spec = store.spec(1).unwrap();
    assert_eq!(spec.id, 1);
    let held = store.detach(1).unwrap();
    assert!(!store.has_disk(1));
    assert!(store.has_disk(2), "the other disk keeps serving");
    assert_eq!(
        store.get(Some(1), &skey(a, 0), None).await.unwrap_err(),
        GetError::Missing
    );
    assert!(store.detach(1).is_none(), "taken out once");
    assert!(store.closing(1), "the caller still holds it");
    assert!(
        store.attach(&spec).is_err(),
        "never opened twice while the old writer may still run"
    );
    drop(held);
    assert!(!store.closing(1));
    store.attach(&spec).unwrap();
    let (_, bytes) = store.get(Some(1), &skey(a, 0), None).await.unwrap();
    assert_eq!(&bytes[..], &payload(&a, 0, 1000)[..]);
    assert!(store.attach(&spec).is_err(), "open already");
}

fn found(chunk: [u8; 16], pos: u8, offset: u64, len: u32) -> Found {
    let header = ShardHeader {
        flags: 0,
        pos,
        k: 4,
        m: 2,
        len,
        bucket: 1,
        chunk,
        chunk_len: 4 * len,
        epoch: 3,
        pg: pg_of(&chunk),
        written_at: 1,
        blake3: *blake3::hash(&[pos; 8]).as_bytes(),
        chunk_blake3: [0; 32],
    };
    Found {
        offset,
        header,
        table: vec![0; shard_table_len(len) as usize],
        intact: true,
    }
}

/// Volume 1 holds a and b, volume 2 holds c.
fn three(dir: &std::path::Path) -> (Index, [Found; 3]) {
    let (mut ix, _) = Index::open(&dir.join("index.db"), IndexConfig::default()).unwrap();
    let fa = found(chunk(1), 0, 0, 5000);
    let fb = found(chunk(2), 1, 12_288, 5000);
    let fc = found(chunk(3), 2, 0, 5000);
    ix.apply(&[
        Change::Volume(1),
        Change::Needle {
            volume: 1,
            found: fa.clone(),
        },
        Change::Needle {
            volume: 1,
            found: fb.clone(),
        },
        Change::Seal(1),
        Change::Volume(2),
        Change::Needle {
            volume: 2,
            found: fc.clone(),
        },
    ])
    .unwrap();
    (ix, [fa, fb, fc])
}

fn key_of(f: &Found) -> ShardKey {
    ShardKey {
        pg: f.header.pg,
        chunk: f.header.chunk,
        pos: f.header.pos,
    }
}

#[test]
fn a_compaction_moves_live_rows_to_its_new_volume_and_forgets_the_old_one() {
    let dir = tempfile::tempdir().unwrap();
    let (mut ix, [fa, fb, fc]) = three(dir.path());
    let before_a = ix.digest(fa.header.pg).unwrap();
    let before_b = ix.digest(fb.header.pg).unwrap();
    let moved = [Moved {
        key: key_of(&fa),
        blake3: fa.header.blake3,
        volume: 3,
        offset: 0,
    }];
    let fresh = [VolumeRow {
        id: 3,
        bytes: 12_288,
        live: 12_288,
        dead: 0,
        sealed: true,
    }];
    ix.relocate(&moved, &[(key_of(&fb), fb.header.blake3)], &fresh, 1, 1)
        .unwrap();
    let ea = ix.live(&key_of(&fa)).unwrap().unwrap();
    assert_eq!((ea.volume, ea.offset), (3, 0));
    if fa.header.pg != fb.header.pg {
        assert_eq!(
            ix.digest(fa.header.pg).unwrap(),
            before_a,
            "a moved shard is still there"
        );
    }
    assert!(
        ix.live(&key_of(&fb)).unwrap().is_none(),
        "a shard that failed its hash while copied counts as missing"
    );
    assert_eq!(
        ix.digest(fb.header.pg).unwrap().shards,
        before_b.shards - 1,
        "so the survey sees it missing"
    );
    assert_eq!(ix.forget_volumes(1, 1).unwrap(), 0, "no live row was left");
    let vols: Vec<u32> = ix.volumes().unwrap().iter().map(|v| v.id).collect();
    assert_eq!(vols, vec![2, 3]);
    assert!(
        ix.get(&key_of(&fb)).unwrap().is_none(),
        "the dead row went with its volume"
    );
    assert!(
        ix.live(&key_of(&fc)).unwrap().is_some(),
        "other volumes are untouched"
    );
}

#[test]
fn a_compaction_never_commits_while_a_live_shard_still_points_into_its_old_volume() {
    let dir = tempfile::tempdir().unwrap();
    let (mut ix, [fa, _, _]) = three(dir.path());
    let only_a = [Moved {
        key: key_of(&fa),
        blake3: fa.header.blake3,
        volume: 3,
        offset: 0,
    }];
    let err = ix.relocate(&only_a, &[], &[], 1, 1);
    assert!(err.is_err(), "b would be lost");
    let ea = ix.live(&key_of(&fa)).unwrap().unwrap();
    assert_eq!(ea.volume, 1, "nothing was committed");
    let wrong_hash = [Moved {
        key: key_of(&fa),
        blake3: [9; 32],
        volume: 3,
        offset: 0,
    }];
    // TESTREVIEW27 (pg_tests.rs:228): over volume 2 the commit was refused (c's live row is
    // there), so the row stayed whether or not the hash guard held. Over an empty range the commit
    // goes through: only the `blake3 = ?` guard keeps the row whose bytes were not copied.
    ix.relocate(&wrong_hash, &[], &[], 9, 9)
        .expect("nothing lives in volume 9: the commit goes through");
    assert_eq!(
        ix.live(&key_of(&fa)).unwrap().unwrap().volume,
        1,
        "only the row with the copied bytes moves"
    );
    // the same move with the copied bytes' hash does move it
    ix.relocate(&only_a, &[], &[], 9, 9).unwrap();
    let moved = ix.live(&key_of(&fa)).unwrap().unwrap();
    assert_eq!((moved.volume, moved.offset), (3, 0), "the right hash moves");
}

#[test]
fn forgetting_a_volume_that_still_has_a_live_row_takes_it_out_of_the_digest() {
    let dir = tempfile::tempdir().unwrap();
    let (mut ix, [_, _, fc]) = three(dir.path());
    let before = ix.digest(fc.header.pg).unwrap().shards;
    assert_eq!(ix.forget_volumes(2, 2).unwrap(), 1);
    assert_eq!(ix.digest(fc.header.pg).unwrap().shards, before - 1);
    assert!(ix.get(&key_of(&fc)).unwrap().is_none());
}

#[tokio::test]
async fn a_forgotten_shard_reads_as_absent_and_a_rebuilt_index_agrees() {
    let dir = tempfile::tempdir().unwrap();
    let a = chunk(1);
    let r = {
        let store = open(dir.path(), &[1], cfg());
        let r = put(&store, 1, a, 0, 1000).await;
        let before = store.digest(1, pg_of(&a)).await.unwrap();
        assert!(
            !store.forget(1, &skey(a, 0), Some([9; 32])).await.unwrap(),
            "other bytes"
        );
        assert!(store.forget(1, &skey(a, 0), Some(r.blake3)).await.unwrap());
        let held = store.peek(1, vec![skey(a, 0)]).await.unwrap();
        assert_eq!(
            held[0],
            Held::Absent,
            "not deleted: absent, so it is rebuilt"
        );
        assert_eq!(
            store.digest(1, pg_of(&a)).await.unwrap().shards,
            before.shards - 1
        );
        assert!(!store.forget(1, &skey(a, 0), None).await.unwrap(), "once");
        r
    };
    // the index is rebuilt from the needles: the voided needle stays out
    let shard_dir = dir.path().join("azlin-data1").join("shards");
    std::fs::remove_file(shard_dir.join("index.db")).unwrap();
    for leftover in ["index.db-wal", "index.db-shm", INDEX_COPY] {
        let _ = std::fs::remove_file(shard_dir.join(leftover));
    }
    let store = open(dir.path(), &[1], cfg());
    let held = store.peek(1, vec![skey(a, 0)]).await.unwrap();
    assert_eq!(held[0], Held::Absent);
    let again = put(&store, 1, a, 0, 1000).await;
    assert_eq!(again.blake3, r.blake3, "the shard can be written again");
}

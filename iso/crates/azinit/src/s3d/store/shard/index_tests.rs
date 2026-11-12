use super::*;
use azlin_proto::needle::{block_hashes, shard_needle_size, ShardHeader, FLAG_TOMBSTONE};

fn cfg() -> IndexConfig {
    IndexConfig { cache_kib: 2048 }
}

fn header(chunk: u8, pos: u8, pg: u32, payload: &[u8]) -> ShardHeader {
    ShardHeader {
        flags: 0,
        pos,
        k: 4,
        m: 2,
        len: payload.len() as u32,
        bucket: 5,
        chunk: [chunk; 16],
        chunk_len: (4 * payload.len()) as u32,
        epoch: 11,
        pg,
        written_at: 1_760_000_000 + chunk as i64,
        blake3: *blake3::hash(payload).as_bytes(),
        chunk_blake3: [9; 32],
    }
}

fn needle(volume: u32, offset: u64, header: ShardHeader, intact: bool) -> Change {
    let table = block_hashes(&vec![0u8; header.len as usize]);
    Change::Needle {
        volume,
        found: Found {
            offset,
            header,
            table,
            intact,
        },
    }
}

fn key(chunk: u8, pos: u8, pg: u32) -> ShardKey {
    ShardKey {
        pg,
        chunk: [chunk; 16],
        pos,
    }
}

fn tomb(of: &ShardHeader) -> ShardHeader {
    ShardHeader {
        flags: FLAG_TOMBSTONE,
        len: 0,
        ..of.clone()
    }
}

#[test]
fn a_new_index_asks_for_a_rebuild_and_an_existing_one_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index.db");
    let (mut ix, rebuild) = Index::open(&path, cfg()).unwrap();
    assert!(rebuild, "no index file yet: rebuild from the volumes");
    let h = header(1, 0, 3, b"abc");
    ix.apply(&[Change::Volume(1), needle(1, 0, h, true)])
        .unwrap();
    drop(ix);
    let (ix, rebuild) = Index::open(&path, cfg()).unwrap();
    assert!(!rebuild);
    assert!(
        ix.live(&key(1, 0, 3)).unwrap().is_some(),
        "kept across opens"
    );
}

#[test]
fn a_put_is_found_by_its_key_and_listed_in_its_pg_in_chunk_order() {
    let dir = tempfile::tempdir().unwrap();
    let (mut ix, _) = Index::open(&dir.path().join("index.db"), cfg()).unwrap();
    let mut changes = vec![Change::Volume(1)];
    let mut at = 0;
    for chunk in [9u8, 2, 5, 7] {
        let h = header(chunk, 1, 40, &vec![chunk; 5000]);
        changes.push(needle(1, at, h, true));
        at += 8192;
    }
    changes.push(needle(1, at, header(3, 1, 41, b"other pg"), true));
    let applied = ix.apply(&changes).unwrap();
    assert_eq!(applied.iter().filter(|a| **a == Applied::Stored).count(), 5);
    let e = ix.live(&key(5, 1, 40)).unwrap().unwrap();
    assert_eq!((e.volume, e.offset, e.len), (1, 16384, 5000));
    assert_eq!(e.blake3, *blake3::hash(&[5u8; 5000]).as_bytes());
    assert_eq!((e.bucket, e.epoch, e.dead), (5, 11, false));
    assert_eq!(e.blocks.len(), 4, "one block hash");
    let (page, more) = ix.list_pg(40, None, 3).unwrap();
    let chunks: Vec<u8> = page.iter().map(|e| e.key.chunk[0]).collect();
    assert_eq!(chunks, vec![2, 5, 7]);
    assert!(more);
    let last = page.last().map(|e| (e.key.chunk, e.key.pos));
    let (rest, more) = ix.list_pg(40, last, 3).unwrap();
    assert_eq!(rest.len(), 1);
    assert_eq!(rest[0].key.chunk, [9; 16]);
    assert!(!more);
    let mut want = PgDigest::default();
    for c in [9u8, 2, 5, 7] {
        want.add(&[c; 16]);
    }
    assert_eq!(ix.digest(40).unwrap(), want);
    assert_eq!(ix.digest(99).unwrap(), PgDigest::default(), "an empty PG");
    let v = ix.volumes().unwrap();
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].bytes, at + 4096);
    assert_eq!(v[0].live, 4 * 8192 + 4096);
    assert_eq!((v[0].dead, v[0].sealed), (0, false));
}

#[test]
fn a_tombstone_kills_only_the_shard_with_its_hash() {
    let dir = tempfile::tempdir().unwrap();
    let (mut ix, _) = Index::open(&dir.path().join("index.db"), cfg()).unwrap();
    let a = header(1, 2, 7, b"first bytes");
    let size = shard_needle_size(a.len);
    ix.apply(&[Change::Volume(1), needle(1, 0, a.clone(), true)])
        .unwrap();
    let other = ShardHeader {
        blake3: [0xee; 32],
        ..tomb(&a)
    };
    let applied = ix.apply(&[needle(1, size, other, true)]).unwrap();
    assert_eq!(
        applied,
        vec![Applied::Nothing],
        "another hash: a delete of other bytes"
    );
    assert!(ix.live(&key(1, 2, 7)).unwrap().is_some());
    let applied = ix.apply(&[needle(1, size + 4096, tomb(&a), true)]).unwrap();
    assert_eq!(applied, vec![Applied::Killed]);
    assert!(ix.live(&key(1, 2, 7)).unwrap().is_none());
    assert!(ix.get(&key(1, 2, 7)).unwrap().unwrap().dead, "kept as dead");
    assert_eq!(ix.digest(7).unwrap(), PgDigest::default());
    assert!(ix.list_pg(7, None, 10).unwrap().0.is_empty());
    let v = &ix.volumes().unwrap()[0];
    assert_eq!(v.live, 0);
    assert_eq!(v.dead, size + 2 * 4096, "the shard and both tombstones");
    let again = ix.apply(&[needle(1, size + 8192, tomb(&a), true)]).unwrap();
    assert_eq!(again, vec![Applied::Nothing], "already dead");
}

#[test]
fn a_repeat_keeps_the_first_needle_and_other_bytes_are_a_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let (mut ix, _) = Index::open(&dir.path().join("index.db"), cfg()).unwrap();
    let a = header(1, 0, 7, b"same");
    let b = header(1, 0, 7, b"different");
    let applied = ix
        .apply(&[
            Change::Volume(1),
            needle(1, 0, a.clone(), true),
            needle(1, 4096, a.clone(), true),
            needle(1, 8192, b, true),
        ])
        .unwrap();
    assert_eq!(
        applied,
        vec![Applied::Stored, Applied::Duplicate, Applied::Conflict]
    );
    assert_eq!(
        ix.live(&key(1, 0, 7)).unwrap().unwrap().offset,
        0,
        "the first stays"
    );
    assert_eq!(ix.digest(7).unwrap().shards, 1);
    let v = &ix.volumes().unwrap()[0];
    assert_eq!((v.live, v.dead), (4096, 8192));
}

/// X-DELTA-NODE5-4: [`Change::Newer`] - made only by a scan that read the needle whole - moves the row of a
/// shard to a needle that duplicated it: the row takes the needle's place and header fields, the needle
/// the row was at counts dead and the new one live (it was counted dead when it met the row as a
/// duplicate), the group's digest does not move. It does nothing when the row is not live, holds other
/// bytes, or is at this very needle - so a second application is a no-op - and the other changes keep
/// their rules (a repeat keeps the first needle: the test above).
#[test]
fn x_delta_node5_4_a_newer_needle_takes_over_the_row_of_the_same_shard_and_swaps_dead_and_live_bytes(
) {
    let dir = tempfile::tempdir().unwrap();
    let (mut ix, _) = Index::open(&dir.path().join("index.db"), cfg()).unwrap();
    let a = header(1, 0, 7, b"same");
    let later = ShardHeader {
        epoch: 12,
        bucket: 6,
        written_at: 1_770_000_000,
        ..a.clone()
    };
    let size = shard_needle_size(4);
    let Change::Needle { found, .. } = needle(1, 4096, later.clone(), true) else {
        unreachable!()
    };
    let applied = ix
        .apply(&[
            Change::Volume(1),
            Change::Volume(2),
            needle(1, 0, a.clone(), true),
            needle(2, 0, later.clone(), true),
        ])
        .unwrap();
    assert_eq!(applied, vec![Applied::Stored, Applied::Duplicate]);
    let digest = ix.digest(7).unwrap();
    let vols = |ix: &Index| -> Vec<(u32, u64, u64)> {
        ix.volumes()
            .unwrap()
            .iter()
            .map(|v| (v.id, v.live, v.dead))
            .collect()
    };
    assert_eq!(vols(&ix), vec![(1, size, 0), (2, 0, size)]);
    // the later needle took the row
    let found2 = Found {
        offset: 0,
        ..found.clone()
    };
    ix.apply(&[Change::Newer {
        volume: 2,
        found: found2.clone(),
    }])
    .unwrap();
    let e = ix.live(&key(1, 0, 7)).unwrap().unwrap();
    assert_eq!((e.volume, e.offset), (2, 0), "the row moved");
    assert_eq!(
        (e.epoch, e.bucket, e.written_at),
        (12, 6, 1_770_000_000),
        "with the fields of the needle it is at now"
    );
    assert_eq!(
        vols(&ix),
        vec![(1, 0, size), (2, size, 0)],
        "dead and live swapped"
    );
    assert_eq!(
        ix.digest(7).unwrap(),
        digest,
        "the same shard: the digest does not move"
    );
    // a second application is a no-op: the row is at this needle
    ix.apply(&[Change::Newer {
        volume: 2,
        found: found2,
    }])
    .unwrap();
    assert_eq!(vols(&ix), vec![(1, 0, size), (2, size, 0)]);
    // other bytes: nothing moves
    let other = header(1, 0, 7, b"other bytes");
    let Change::Needle { found: wrong, .. } = needle(1, 8192, other, true) else {
        unreachable!()
    };
    ix.apply(&[Change::Newer {
        volume: 1,
        found: wrong,
    }])
    .unwrap();
    let e = ix.live(&key(1, 0, 7)).unwrap().unwrap();
    assert_eq!((e.volume, e.offset), (2, 0));
    // a dead row is not brought back, and a shard with no row gets none
    ix.apply(&[needle(2, 4096, tomb(&a), true)]).unwrap();
    assert!(ix.live(&key(1, 0, 7)).unwrap().is_none());
    ix.apply(&[Change::Newer {
        volume: 1,
        found: Found { offset: 0, ..found },
    }])
    .unwrap();
    assert!(
        ix.live(&key(1, 0, 7)).unwrap().is_none(),
        "a killed shard stays killed"
    );
    assert_eq!(ix.digest(7).unwrap(), PgDigest::default());
}

#[test]
fn a_shard_put_again_after_its_tombstone_lives_again() {
    let dir = tempfile::tempdir().unwrap();
    let (mut ix, _) = Index::open(&dir.path().join("index.db"), cfg()).unwrap();
    let a = header(1, 0, 7, b"v1");
    let b = header(1, 0, 7, b"v2");
    let applied = ix
        .apply(&[
            Change::Volume(1),
            needle(1, 0, a.clone(), true),
            needle(1, 4096, tomb(&a), true),
            needle(1, 8192, b.clone(), true),
        ])
        .unwrap();
    assert_eq!(
        applied,
        vec![Applied::Stored, Applied::Killed, Applied::Stored]
    );
    let e = ix.live(&key(1, 0, 7)).unwrap().unwrap();
    assert_eq!((e.offset, e.blake3), (8192, b.blake3));
    assert_eq!(ix.digest(7).unwrap().shards, 1);
}

#[test]
fn a_broken_needle_is_not_indexed_and_counts_as_dead_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let (mut ix, _) = Index::open(&dir.path().join("index.db"), cfg()).unwrap();
    let a = header(1, 0, 7, b"torn");
    let applied = ix
        .apply(&[Change::Volume(1), needle(1, 0, a, false)])
        .unwrap();
    assert_eq!(applied, vec![Applied::Broken]);
    assert!(ix.get(&key(1, 0, 7)).unwrap().is_none());
    let v = &ix.volumes().unwrap()[0];
    assert_eq!((v.bytes, v.live, v.dead), (4096, 0, 4096));
}

#[test]
fn volumes_are_listed_with_their_ends_and_a_sealed_one_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (mut ix, _) = Index::open(&dir.path().join("index.db"), cfg()).unwrap();
    ix.apply(&[
        Change::Volume(1),
        needle(1, 0, header(1, 0, 7, b"a"), true),
        Change::Seal(1),
        Change::Volume(2),
    ])
    .unwrap();
    let v = ix.volumes().unwrap();
    let rows: Vec<(u32, u64, bool)> = v.iter().map(|v| (v.id, v.bytes, v.sealed)).collect();
    assert_eq!(rows, vec![(1, 4096, true), (2, 0, false)]);
}

/// X-DELTA-INTEGRITY3-12: an index file whose stat fails is not "no index yet". `exists()` read the failure
/// as absent, and the open made a NEW index over the good one (the recovery scan then cleared and rebuilt it
/// from the volumes: a day on a big disk, the voids lost). Now the open is an error that says so, the disk
/// stays out and the next open - the stat works again - finds the index and its rows as they were. RED by
/// `exists()`: the planted failure is never made and the open succeeds.
#[test]
fn x_delta_integrity3_12_an_index_that_cannot_be_looked_at_is_not_a_new_index() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index.db");
    let (mut ix, _) = Index::open(&path, cfg()).unwrap();
    let h = header(1, 0, 3, b"abc");
    ix.apply(&[Change::Volume(1), needle(1, 0, h, true)])
        .unwrap();
    drop(ix);
    let planted = crate::util::present::fault::plant(&path);
    let err = Index::open(&path, cfg())
        .err()
        .expect("an index that cannot be looked at was opened as a new one");
    assert!(err.to_string().contains("not known"), "{err}");
    assert_eq!(planted.fired(), 1);
    drop(planted);
    let (ix, rebuild) = Index::open(&path, cfg()).unwrap();
    assert!(!rebuild, "the index was thrown away");
    assert!(
        ix.live(&key(1, 0, 3)).unwrap().is_some(),
        "its rows are as they were"
    );
}

#[test]
fn a_corrupt_index_file_is_moved_aside_and_rebuilt() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index.db");
    std::fs::write(&path, vec![0x5a; 8192]).unwrap();
    let (ix, rebuild) = Index::open(&path, cfg()).unwrap();
    assert!(rebuild);
    assert!(ix.volumes().unwrap().is_empty());
    let aside = std::fs::read_dir(dir.path()).unwrap().flatten().any(|e| {
        e.file_name()
            .to_string_lossy()
            .starts_with("index.db.broken-")
    });
    assert!(aside, "the broken file is kept for a look, not deleted");
}

#[test]
fn clearing_empties_every_table_and_the_dump_shows_the_rows_in_key_order() {
    let dir = tempfile::tempdir().unwrap();
    let (mut ix, _) = Index::open(&dir.path().join("index.db"), cfg()).unwrap();
    ix.apply(&[
        Change::Volume(1),
        needle(1, 0, header(2, 0, 7, b"b"), true),
        needle(1, 4096, header(1, 0, 7, b"a"), true),
    ])
    .unwrap();
    let dump = String::from_utf8(ix.dump().unwrap()).unwrap();
    let first = dump.find(&azlin_proto::hex(&[1u8; 16])).unwrap();
    let second = dump.find(&azlin_proto::hex(&[2u8; 16])).unwrap();
    assert!(first < second, "chunk 1 before chunk 2:\n{dump}");
    assert!(dump.contains("volume 1 8192"), "{dump}");
    ix.clear().unwrap();
    assert!(ix.volumes().unwrap().is_empty());
    assert!(ix.get(&key(1, 0, 7)).unwrap().is_none());
    assert_eq!(ix.digest(7).unwrap(), PgDigest::default());
}

/// The index's page cache is the configured size, so twelve disks' indexes cannot take the
/// server's memory.
#[test]
fn the_index_cache_is_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let (ix, _) = Index::open(&dir.path().join("index.db"), cfg()).unwrap();
    assert_eq!(ix.cache_kib().unwrap(), 2048);
    let (ix, _) = Index::open(
        &dir.path().join("other.db"),
        IndexConfig { cache_kib: 4096 },
    )
    .unwrap();
    assert_eq!(ix.cache_kib().unwrap(), 4096);
}

/// An index never maps its file into memory, also on a server without an SSD, where it lies on
/// the data disk itself: when that disk vanishes, a page-in of a mapped page has no error to
/// return and the kernel sends SIGBUS, which takes the whole node down. A read through SQLite's
/// own calls fails with an error the store turns into a failed disk; the kernel's page cache
/// keeps the index's pages in RAM all the same.
#[test]
fn an_index_never_maps_its_file() {
    let dir = tempfile::tempdir().unwrap();
    let (ix, _) = Index::open(&dir.path().join("index.db"), cfg()).unwrap();
    let mapped: i64 = ix
        .conn
        .query_row("pragma mmap_size", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mapped, 0);
}

/// SQLite keeps a WAL database's index of the log in shared memory, by default a `-shm` file
/// beside the database that every connection maps. On a server without an SSD that file lies on
/// the data disk, and once the disk is gone a write to the mapping is SIGBUS for the node (the
/// disk-unplug drill). The index keeps it in this process's memory instead: no `-shm` file, and
/// the lookup connection still reads what the writer committed.
#[test]
fn an_index_keeps_its_wal_index_in_the_process_memory() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index.db");
    let (mut ix, _) = Index::open(&path, cfg()).unwrap();
    let lookup = Index::open_reader(&path, cfg()).unwrap();
    ix.apply(&[
        Change::Volume(1),
        needle(1, 0, header(1, 0, 3, b"abc"), true),
    ])
    .unwrap();
    assert!(
        lookup.live(&key(1, 0, 3)).unwrap().is_some(),
        "the reader sees the commit"
    );
    assert!(
        !dir.path().join("index.db-shm").exists(),
        "no shared-memory file beside the index"
    );
}

//! RF2 (ARCH27 K5): meta.db's reads that a safety or money decision rests on say "failed" when
//! they fail. The fault is a real one: the table the read needs is gone or its row does not
//! decode, and each test first shows the read working.

use super::*;
use azlin_proto::ingest::chunk_id;

const B: &str = "drive-a";

fn apply(db: &mut MetaDb, index: u64, req: RaftRequest) -> RaftResponse {
    let tx = db.conn.transaction().unwrap();
    let r = MetaDb::apply(&tx, index, &req).unwrap();
    tx.commit().unwrap();
    r
}

/// A drive with one committed, placed object of `size` bytes; its chunk's id.
fn one_object(db: &mut MetaDb, size: u64) -> [u8; 16] {
    let roomy = QuotaCheck::Enforce(StoredBytes(u64::MAX));
    let open = RaftRequest::SessionOpen {
        bucket: B.into(),
        session: [1; 16],
        nonce: [1; 32],
        reserved: size,
        chunk_limit: 4,
        ttl_secs: 3600,
        at: 10,
        quota: roomy,
        replaces: None,
    };
    assert_eq!(apply(db, 1, open), RaftResponse::Ok);
    let id = chunk_id(&[1; 32], 0, 0);
    let commit = RaftRequest::Commit {
        bucket: B.into(),
        key: "k".into(),
        meta: ObjectMeta {
            size: azlin_proto::units::ByteSize::new(size),
            etag: "etag".into(),
            created_at: 11,
            chunks: vec![ChunkRef::placed(id, size as u32, [1; 32], 7)],
            ..Default::default()
        },
        if_match: None,
        if_none_match_any: false,
        quota: roomy,
        proof: Proof {
            session: [1; 16],
            receipts: Vec::new(),
            missing: Vec::new(),
            shards: Vec::new(),
            checked: true,
            object: 0,
        },
    };
    let r = apply(db, 2, commit);
    assert!(matches!(r, RaftResponse::Written { .. }), "{r:?}");
    id
}

/// K5-3: a chunk row that does not read is `Failed`, never `Absent`. The PG engine counts an
/// absent short chunk as an orphan (no repair, no page), so the two must not mix.
#[test]
fn k5_3_a_chunk_row_that_does_not_read_is_failed_not_absent() {
    let mut db = MetaDb::open_memory().unwrap();
    let id = one_object(&mut db, 100);
    assert!(
        matches!(db.chunk(&id), Read::Found(_)),
        "setup: the row reads"
    );
    assert_eq!(db.chunk(&[9; 16]), Read::Absent, "setup: no row is absent");
    // a BLAKE3 of 3 bytes does not decode
    db.conn
        .execute(
            "update chunks set blake3 = x'010203' where id = ?1",
            rusqlite::params![&id[..]],
        )
        .unwrap();
    assert!(
        db.chunk(&id).is_failed(),
        "K5-3: an undecodable row reads as absent"
    );
    db.conn.execute_batch("drop table chunks").unwrap();
    assert!(
        db.chunk(&id).is_failed(),
        "K5-3: an unreadable table reads as absent"
    );
    assert!(
        db.chunk(&[9; 16]).is_failed(),
        "K5-3: a chunk the table cannot be asked about reads as absent"
    );
}

/// K5-3: the commit's shard receipts the check compares with: failed, not absent, when their
/// table does not read.
#[test]
fn k5_3_shard_receipts_that_do_not_read_are_failed_not_absent() {
    let mut db = MetaDb::open_memory().unwrap();
    let id = one_object(&mut db, 100);
    assert_eq!(db.chunk_shards(&id), Read::Absent, "setup: none recorded");
    db.conn.execute_batch("drop table chunk_shards").unwrap();
    assert!(
        db.chunk_shards(&id).is_failed(),
        "K5-3: unread receipts read as absent"
    );
}

/// K5-5: the group's id is failed, not absent, when meta.db does not read it or it does not
/// decode: absent sends the off-site copy into the legacy root.
#[test]
fn k5_5_a_group_id_that_does_not_read_is_failed_not_absent() {
    let db = MetaDb::open_memory().unwrap();
    assert_eq!(
        db.group_id(),
        Read::Absent,
        "setup: a group from before the ids"
    );
    db.meta_set("group", &[0xff, 0xfe]).unwrap();
    assert!(
        db.group_id().is_failed(),
        "K5-5: an id that does not decode reads as absent"
    );
    db.meta_set("group", b"1f2e3d4c5b6a7980").unwrap();
    assert_eq!(
        db.group_id(),
        Read::Found("1f2e3d4c5b6a7980".into()),
        "setup"
    );
    db.break_table_for_test("sm_meta");
    assert!(
        db.group_id().is_failed(),
        "K5-5: an unreadable sm_meta reads as absent"
    );
}

/// K5 (ARCH27 PATTERN db.rs:1474-1477, 1522-1531): a malformed chunk id in the `missing` table
/// is skipped, never the end of the table. Before the fix a page holding one came back short, its
/// cursor read as "no more", and the pieces after it were never repaired while the pass counted
/// as done.
#[test]
fn k5_a_malformed_id_does_not_end_the_repair_cursor() {
    let db = MetaDb::open_memory().unwrap();
    let (a, b) = ([1u8; 16], [3u8; 16]);
    // between a and b in blob order, 3 bytes long
    let malformed = vec![2u8, 0, 0];
    for id in [a.to_vec(), malformed, b.to_vec()] {
        db.conn
            .execute(
                "insert into missing(slot, chunk_id) values(?1, ?2)",
                rusqlite::params![0, id],
            )
            .unwrap();
    }
    let mut seen = Vec::new();
    let mut cursor = None;
    for _ in 0..10 {
        let (ids, next) = db.missing_for_slot(0, cursor, 2).unwrap();
        seen.extend(ids);
        match next {
            Some(n) => cursor = Some(n),
            None => break,
        }
    }
    assert_eq!(
        seen,
        vec![a, b],
        "K5: the cursor ended at the malformed id and the piece after it was never reached"
    );
}

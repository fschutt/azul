use azlin_proto::raft::{ChunkRef, ObjectMeta, QuotaCheck, RaftRequest, RaftResponse, StoredBytes};
use azlin_proto::units::ByteSize;

use super::super::MetaDb;
use super::*;

const BUCKET: &str = "01010101010101010101010101010101";
const KEY: &str = "s/02020202020202020202020202020202/p/ab/abababababababababababababababab";
const LONG: i64 = 1_000;

/// A database in memory with one object of 100 bytes, written by entry 1 at time 10.
fn with_one_object() -> MetaDb {
    let db = MetaDb::open_memory().unwrap();
    let object = ObjectMeta {
        version: 1,
        size: ByteSize::new(100),
        etag: "pack-1".into(),
        content_type: None,
        user_meta: Vec::new(),
        created_at: 10,
        chunks: vec![ChunkRef::placed([9; 16], 100, [1; 32], 1)],
        cache_control: None,
        content_disposition: None,
        content_encoding: None,
        deleted_at: None,
    };
    insert_object(&db.conn, 1, BUCKET, KEY, &object).unwrap();
    adjust_usage(&db.conn, BUCKET, 100, 1).unwrap();
    db
}

fn there(db: &MetaDb) -> Newest {
    newest(&db.conn, BUCKET, KEY).unwrap().unwrap()
}

/// The bytes that count for the account, and the ones of its deleted versions.
fn counted(db: &MetaDb) -> (i64, i64) {
    let ask = |sql: &str| {
        db.conn
            .query_row(sql, params![BUCKET], |r| r.get(0))
            .optional()
            .unwrap()
            .unwrap_or(0)
    };
    (
        ask("select bytes from bucket_usage where bucket=?1"),
        ask(
            "select coalesce(sum(size), 0) from objects where bucket=?1 and deleted_at is not null",
        ),
    )
}

#[test]
fn a_hidden_object_comes_back_with_the_same_bytes() {
    let db = with_one_object();
    let before = there(&db);
    assert_eq!((before.version, before.deleted_at), (1, None));

    hide(&db.conn, BUCKET, KEY, 20).unwrap();
    assert_eq!(there(&db).deleted_at, Some(20));
    assert_eq!(current(&db.conn, BUCKET, KEY).unwrap(), None);
    assert_eq!(counted(&db), (0, 100));

    show(&db.conn, 5, BUCKET, KEY, 30).unwrap();
    let after = there(&db);
    assert_eq!((after.version, after.deleted_at), (5, None));
    assert_eq!((after.etag, after.size), (before.etag, before.size));
    let object = current(&db.conn, BUCKET, KEY).unwrap().unwrap();
    assert_eq!(object.chunks.len(), 1);
    assert_eq!(counted(&db).0, 100);
}

/// The old version is not needed any more, but its row holds the same chunks. When it is purged, the object has to keep them.
#[test]
fn the_purge_of_the_old_version_leaves_the_object_its_bytes() {
    let mut db = with_one_object();
    hide(&db.conn, BUCKET, KEY, 20).unwrap();
    show(&db.conn, 5, BUCKET, KEY, 30).unwrap();
    let tx = db.conn.transaction().unwrap();
    let select = "select bucket, key, version, chunks, size from objects where deleted_at < ?1";
    let (rows, _) = super::super::purge_rows(&tx, select, params![LONG], 40).unwrap();
    tx.commit().unwrap();
    assert_eq!(rows, 1);
    let object = current(&db.conn, BUCKET, KEY).unwrap().unwrap();
    assert_eq!(object.chunks.len(), 1);
}

/// Two orders of one entry of the log: a device deletes, and another one brings back. One version has one number, and a second row with it
/// would stop every server of the group at this entry.
#[test]
fn hiding_and_showing_twice_in_one_entry_stops_nobody() {
    let db = with_one_object();
    for _ in 0..3 {
        hide(&db.conn, BUCKET, KEY, 20).unwrap();
        show(&db.conn, 5, BUCKET, KEY, 20).unwrap();
    }
    assert_eq!((there(&db).version, there(&db).deleted_at), (5, None));
    assert_eq!(counted(&db).0, 100);
}

#[test]
fn an_object_that_was_given_up_cannot_come_back() {
    let db = with_one_object();
    hide(&db.conn, BUCKET, KEY, 20).unwrap();
    give_up(&db.conn, BUCKET, KEY).unwrap();
    assert_eq!(newest(&db.conn, BUCKET, KEY).unwrap(), None);
    assert!(show(&db.conn, 5, BUCKET, KEY, 30).is_err());
}

#[test]
fn an_object_that_is_there_cannot_be_given_up() {
    let db = with_one_object();
    give_up(&db.conn, BUCKET, KEY).unwrap();
    assert_eq!(there(&db).deleted_at, None);
}

/// The same pack once more, as a device sends it: only when nobody has it yet.
fn sent_again(db: &mut MetaDb, index: u64) -> RaftResponse {
    let pack = RaftRequest::Put {
        bucket: BUCKET.into(),
        key: KEY.into(),
        meta: ObjectMeta {
            size: ByteSize::new(100),
            etag: "pack-1".into(),
            created_at: 40,
            ..ObjectMeta::default()
        },
        if_match: None,
        if_none_match_any: true,
        quota: QuotaCheck::Enforce(StoredBytes(u64::MAX)),
    };
    let request = RaftRequest::PutIfAbsent {
        inner: Box::new(pack),
    };
    db.apply_for_test(index, &request)
}

/// Anna deleted the pack for good, and nobody can bring it back. Her other computer still has it and sends it once more. The row of the
/// old version may stand there for a while longer.
#[test]
fn a_pack_that_was_given_up_can_be_sent_again() {
    let mut db = with_one_object();
    hide(&db.conn, BUCKET, KEY, 20).unwrap();
    give_up(&db.conn, BUCKET, KEY).unwrap();
    let said = sent_again(&mut db, 7);
    assert!(
        matches!(said, RaftResponse::Written { version: 7, .. }),
        "{said:?}"
    );
    assert_eq!((there(&db).version, there(&db).deleted_at), (7, None));
    assert_eq!(counted(&db), (100, 100));
}

/// While Anna can still bring it back, a second version would stand beside the one that the registry counts, and its purge would
/// later take the new one.
#[test]
fn a_hidden_pack_is_not_written_a_second_time() {
    let mut db = with_one_object();
    hide(&db.conn, BUCKET, KEY, 20).unwrap();
    assert_eq!(sent_again(&mut db, 7), RaftResponse::PreconditionFailed);
    assert_eq!((there(&db).version, there(&db).deleted_at), (1, Some(20)));
}

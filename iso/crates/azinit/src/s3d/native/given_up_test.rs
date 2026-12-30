//! What the daily tick takes out of the bucket of an account, against the real tables of the metadata.

use std::cell::{Cell, RefCell};

use azlin_proto::raft::{ObjectMeta, QuotaCheck, RaftRequest, RaftResponse, StoredBytes};
use azlin_proto::units::{ByteSize, Secs};
use azlin_regbase::AccountId;

use super::*;
use crate::s3d::placed::Trash;
use crate::s3d::repair::{retention_run, RetentionInputs};

/// An object of ten bytes. `deleted`: nothing for one that is there.
fn put(db: &mut MetaDb, index: u64, bucket: &str, key: &str, deleted: Option<i64>) {
    let entry = RaftRequest::Put {
        bucket: bucket.into(),
        key: key.into(),
        meta: ObjectMeta {
            size: ByteSize::new(10),
            etag: "e".into(),
            created_at: 1,
            ..ObjectMeta::default()
        },
        if_match: None,
        if_none_match_any: false,
        quota: QuotaCheck::Enforce(StoredBytes(u64::MAX)),
    };
    apply(db, index, &entry);
    let row = params![bucket, key, deleted];
    let sql = "update objects set deleted_at = ?3 where bucket = ?1 and key = ?2";
    assert_eq!(db.conn.execute(sql, row).unwrap(), 1);
}

fn apply(db: &mut MetaDb, index: u64, entry: &RaftRequest) -> RaftResponse {
    let tx = db.conn.transaction().unwrap();
    let said = MetaDb::apply(&tx, index, entry).unwrap();
    tx.commit().unwrap();
    said
}

fn left(db: &MetaDb) -> Vec<String> {
    let mut rows = db
        .conn
        .prepare("select key from objects order by key")
        .unwrap();
    let rows = rows.query_map([], |row| row.get(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

/// Anna's space keeps deleted files for two years, or a hold lies on it. The control row of her account says 14 days, as every row does.
///
/// RED in two directions: when a file goes that was deleted long ago and can still come back, and when the bytes of a file that was given
/// up stay for ever.
#[tokio::test]
async fn only_what_was_given_up_leaves_the_bucket_of_an_account() {
    let account = Bucket::of(&AccountId::from_bytes([1; 16]));
    let other = Bucket::of(&AccountId::from_bytes([2; 16]));
    let year = 366 * 86_400;
    // a node of a developer shortens the days of every bucket
    for (paged, dev_window) in [
        (true, None),
        (false, None),
        (true, Some(Secs::ZERO)),
        (false, Some(Secs::ZERO)),
    ] {
        let mut db = MetaDb::open_memory().unwrap();
        let rows = [
            (account.as_str(), "a there", None),
            (account.as_str(), "b hidden for a year", Some(5)),
            (account.as_str(), "c given up", Some(0)),
            (other.as_str(), "d hidden", Some(5)),
            // the days of its own row count for a bucket of S3
            ("pictures", "e", Some(0)),
        ];
        for (index, (bucket, key, deleted)) in (1..).zip(rows) {
            put(&mut db, index, bucket, key, deleted);
        }
        let given_up = buckets(&db).unwrap();
        assert_eq!(given_up, [account.clone()]);
        let inputs = RetentionInputs {
            t: year,
            control_age: Secs::ZERO,
            trash: Trash::always(),
            flag: 86_400,
            buckets: vec![
                (account.as_str().to_string(), Some(Secs::new(14 * 86_400))),
                (other.as_str().to_string(), None),
            ],
            given_up,
            cancelled: vec![],
            dev_window,
            init_status: None,
            paged,
            limit: 2,
        };
        let (db, index) = (RefCell::new(db), Cell::new(100));
        let run = retention_run(&inputs, |entry| {
            index.set(index.get() + 1);
            let said = apply(&mut db.borrow_mut(), index.get(), &entry);
            std::future::ready(Ok(said))
        });
        let bytes = 10;
        let wanted = RaftResponse::Purged { objects: 1, bytes };
        assert_eq!(run.await.unwrap(), wanted, "paged: {paged}");
        let kept = ["a there", "b hidden for a year", "d hidden", "e"];
        assert_eq!(left(&db.borrow()), kept, "paged: {paged}");
        assert!(buckets(&db.borrow()).unwrap().is_empty());
    }
}

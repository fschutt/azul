//! meta.db and the paged purge, retention and restore entries (K7-2): each page does at most
//! its limit of rows, the pages together do what the whole entry did, and the last says so.

use super::*;

const B: &str = "b";

/// A quota no test write comes near.
const ROOMY: QuotaCheck = QuotaCheck::Enforce(StoredBytes(u64::MAX));

fn apply(db: &mut MetaDb, index: u64, req: &RaftRequest) -> RaftResponse {
    let tx = db.conn.transaction().unwrap();
    let r = MetaDb::apply(&tx, index, req).unwrap();
    tx.commit().unwrap();
    r
}

fn put(key: &str, at: i64) -> RaftRequest {
    RaftRequest::Put {
        bucket: B.into(),
        key: key.into(),
        meta: ObjectMeta {
            size: 10,
            etag: format!("e-{key}-{at}"),
            created_at: at,
            ..Default::default()
        },
        if_match: None,
        if_none_match_any: false,
        quota: ROOMY,
    }
}

fn delete(key: &str, at: i64) -> RaftRequest {
    RaftRequest::Delete {
        bucket: B.into(),
        key: key.into(),
        at,
        if_match: None,
    }
}

fn rows(db: &MetaDb) -> i64 {
    db.conn
        .query_row("select count(*) from objects where bucket=?1", [B], |r| {
            r.get(0)
        })
        .unwrap()
}

/// K7-2: a BucketPurge took every version of the bucket in one entry: every replica held its
/// apply mutex for minutes and every row in memory at once, and one that ran out of memory
/// applied it again after its restart, a crash loop on every node. A purge goes in pages of its
/// limit now; the last page (nothing left) takes the uploads and the counters, and says so.
#[test]
fn k7_2_a_bucket_purge_goes_in_pages_of_its_limit() {
    let mut db = MetaDb::open_memory().unwrap();
    let mut i = 0;
    for k in ["a", "b", "c", "d", "e"] {
        i += 1;
        apply(&mut db, i, &put(k, 10));
    }
    i += 1;
    apply(
        &mut db,
        i,
        &RaftRequest::MultipartCreate {
            bucket: B.into(),
            key: "u".into(),
            upload_id: "u1".into(),
            content_type: None,
            user_meta: Vec::new(),
            at: 10,
        },
    );
    let page = RaftRequest::PurgeBucketPage {
        bucket: B.into(),
        at: 20,
        limit: 2,
    };
    let mut answers = Vec::new();
    loop {
        i += 1;
        let r = apply(&mut db, i, &page);
        let RaftResponse::PurgedPage { objects, more, .. } = r else {
            panic!("{r:?}");
        };
        assert!(objects <= 2, "K7-2: a page past its limit: {objects}");
        answers.push((objects, more));
        if !more {
            break;
        }
        assert!(answers.len() < 10, "the pages end");
    }
    // 5 versions: 2, 2, then 1 and the upload (the limit), then nothing left
    assert_eq!(answers, vec![(2, true), (2, true), (1, true), (0, false)]);
    assert_eq!(rows(&db), 0, "every version went");
    assert!(db.upload(B, "u1").unwrap().is_none(), "the upload went");
    assert_eq!(db.usage(B).unwrap(), (0, 0), "the counters went");
}

/// K7-2: a Retention tick took every purgeable version of every bucket, every version to flag
/// cold, every expired upload and session in one entry. A page takes at most its limit of them
/// all told; the pages together purge what the whole entry purged.
#[test]
fn k7_2_a_retention_tick_goes_in_pages_and_purges_what_the_whole_tick_did() {
    let build = || {
        let mut db = MetaDb::open_memory().unwrap();
        let mut i = 0;
        for k in ["a", "b", "c", "d"] {
            i += 1;
            apply(&mut db, i, &put(k, 10));
            i += 1;
            apply(&mut db, i, &delete(k, 20));
        }
        i += 1;
        apply(&mut db, i, &put("live", 30));
        (db, i)
    };
    let (mut whole, i) = build();
    let r = apply(
        &mut whole,
        i + 1,
        &RaftRequest::Retention {
            at: 1000,
            uploads_before: 0,
            cold_before: 0,
            purge: vec![(B.into(), 100)],
        },
    );
    assert_eq!(
        r,
        RaftResponse::Purged {
            objects: 4,
            bytes: 40
        }
    );
    let (mut paged, mut i) = build();
    let mut objects = 0;
    let mut pages = 0;
    loop {
        i += 1;
        pages += 1;
        let r = apply(
            &mut paged,
            i,
            &RaftRequest::RetentionPage {
                at: 1000,
                uploads_before: 0,
                cold_before: 0,
                purge: vec![(B.into(), 100)],
                limit: 3,
            },
        );
        let RaftResponse::PurgedPage {
            objects: o, more, ..
        } = r
        else {
            panic!("{r:?}");
        };
        assert!(o <= 3, "K7-2: a page past its limit");
        objects += o;
        if !more {
            break;
        }
        assert!(pages < 10, "the pages end");
    }
    assert_eq!(objects, 4, "the pages purge what the whole tick did");
    assert_eq!(pages, 2, "3, then 1 and nothing left");
    assert_eq!(rows(&paged), rows(&whole));
    assert_eq!(
        paged.object(B, "live", false).unwrap().map(|m| m.etag),
        Some("e-live-30".to_string()),
        "a live version stays"
    );
}

/// K7-2: a Restore with an empty prefix took every key of the drive in one entry. It goes in
/// pages of keys now, each on after the last page's last key; the pages together restore what
/// the whole entry restored.
#[test]
fn k7_2_a_restore_goes_in_pages_of_keys_and_restores_what_the_whole_did() {
    let build = || {
        let mut db = MetaDb::open_memory().unwrap();
        let mut i = 0;
        for k in ["a", "b", "c", "d", "e"] {
            i += 1;
            apply(&mut db, i, &put(k, 10));
            i += 1;
            apply(&mut db, i, &delete(k, 20));
        }
        (db, i)
    };
    let (mut whole, i) = build();
    let r = apply(
        &mut whole,
        i + 1,
        &RaftRequest::Restore {
            bucket: B.into(),
            prefix: String::new(),
            as_of: 15,
            at: 30,
        },
    );
    assert_eq!(r, RaftResponse::Restored { objects: 5 });
    let (mut paged, mut i) = build();
    let mut after: Option<String> = None;
    let mut restored = 0;
    let mut nexts = Vec::new();
    loop {
        i += 1;
        let r = apply(
            &mut paged,
            i,
            &RaftRequest::RestorePage {
                bucket: B.into(),
                prefix: String::new(),
                as_of: 15,
                at: 30,
                after: after.clone(),
                limit: 2,
            },
        );
        let RaftResponse::RestoredPage { objects, next } = r else {
            panic!("{r:?}");
        };
        assert!(objects <= 2, "K7-2: a page past its limit");
        restored += objects;
        nexts.push(next.clone());
        match next {
            Some(k) => after = Some(k),
            None => break,
        }
        assert!(nexts.len() < 10, "the pages end");
    }
    assert_eq!(restored, 5);
    assert_eq!(
        nexts,
        vec![Some("b".to_string()), Some("d".to_string()), None],
        "each page goes on after the last page's last key"
    );
    for k in ["a", "b", "c", "d", "e"] {
        assert_eq!(
            paged.object(B, k, false).unwrap().map(|m| m.etag),
            whole.object(B, k, false).unwrap().map(|m| m.etag),
            "{k}"
        );
        assert!(paged.object(B, k, false).unwrap().is_some(), "{k} restored");
    }
}

/// K7-2 (TESTREVIEW27 report 5, 0420caef untested): a restore page takes exactly the keys of its
/// prefix, to the prefix's true end. `a/\u{10FFFF}x` starts with `a/` but sorts above
/// `a/\u{10FFFF}`, the old bound; `a0` and `b/x` do not start with it. All four were created after
/// `as_of`: paging through `a/` one key at a time undoes both `a/` keys and touches nothing else,
/// as the whole Restore does.
#[test]
fn k7_2_a_restore_page_takes_exactly_its_prefix() {
    let keys = ["a/1", "a/\u{10FFFF}x", "a0", "b/x"];
    let build = || {
        let mut db = MetaDb::open_memory().unwrap();
        for (i, k) in keys.iter().enumerate() {
            apply(&mut db, i as u64 + 1, &put(k, 100));
        }
        db
    };
    let mut whole = build();
    let r = apply(
        &mut whole,
        10,
        &RaftRequest::Restore {
            bucket: B.into(),
            prefix: "a/".into(),
            as_of: 50,
            at: 200,
        },
    );
    assert_eq!(r, RaftResponse::Restored { objects: 2 });
    let mut paged = build();
    let mut after: Option<String> = None;
    let mut undone = 0;
    for i in 0..10u64 {
        let r = apply(
            &mut paged,
            10 + i,
            &RaftRequest::RestorePage {
                bucket: B.into(),
                prefix: "a/".into(),
                as_of: 50,
                at: 200,
                after: after.clone(),
                limit: 1,
            },
        );
        let RaftResponse::RestoredPage { objects, next } = r else {
            panic!("{r:?}");
        };
        undone += objects;
        match next {
            Some(k) => {
                assert!(k.starts_with("a/"), "a page ran past its prefix to {k:?}");
                after = Some(k);
            }
            None => break,
        }
    }
    assert_eq!(undone, 2, "both a/ keys");
    for k in ["a/1", "a/\u{10FFFF}x"] {
        assert!(paged.object(B, k, false).unwrap().is_none(), "{k:?} undone");
    }
    for k in ["a0", "b/x"] {
        assert!(
            paged.object(B, k, false).unwrap().is_some(),
            "{k:?} untouched"
        );
    }
    for k in keys {
        assert_eq!(
            paged.object(B, k, false).unwrap().map(|m| m.etag),
            whole.object(B, k, false).unwrap().map(|m| m.etag),
            "{k:?} as the whole Restore left it"
        );
    }
}

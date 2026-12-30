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
            size: azlin_proto::units::ByteSize::new(10),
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
    assert_eq!(
        db.usage(B).absent_is((0, 0)).unwrap(),
        (0, 0),
        "the counters went"
    );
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

/// The state a retention tick leaves, table by table, each table's rows sorted: everything but
/// the bookkeeping that tells one entry from many (the applied index, the request ids, a purge
/// log row's sequence number).
fn retention_dump(db: &MetaDb) -> Vec<String> {
    let tables: Vec<String> = db
        .conn
        .prepare("select name from sqlite_master where type = 'table' and name not in ('sm_meta', 'requests', 'sqlite_sequence', 'purges') order by name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    let mut out = Vec::new();
    for t in tables
        .iter()
        .map(|t| format!("select * from {t}"))
        .chain(["select bucket, key, version, at from purges".to_string()])
    {
        let mut st = db.conn.prepare(&t).unwrap();
        let n = st.column_count();
        let mut rows: Vec<String> = st
            .query_map([], |r| {
                let vals = (0..n)
                    .map(|i| r.get::<_, rusqlite::types::Value>(i))
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(format!("{t}: {vals:?}"))
            })
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        rows.sort();
        out.extend(rows);
    }
    out
}

/// The retention work `db` holds at `t` (the purge's cutoff 300, the cold and upload cutoffs
/// 1000): versions to purge, versions to flag cold, expired uploads, expired sessions and purge
/// log rows past their time.
fn retention_left(db: &MetaDb, t: i64) -> [i64; 5] {
    let n = |sql: &str, p: i64| -> i64 { db.conn.query_row(sql, [p], |r| r.get(0)).unwrap() };
    [
        n(
            "select count(*) from objects where deleted_at is not null and deleted_at < ?1",
            300,
        ),
        // past the purge's cutoff only: a version to purge is not counted twice
        n(
            "select count(*) from objects where deleted_at >= 300 and cold = 0 and deleted_at < ?1",
            1000,
        ),
        n("select count(*) from uploads where created_at < ?1", 1000),
        n("select count(*) from sessions where expires_at < ?1", t),
        n(
            "select count(*) from purges where at < ?1",
            t - PURGE_LOG_SECS.to_i64(),
        ),
    ]
}

/// TESTREVIEW27 (report 5): the retention page test had no cold candidate, no expired upload, no
/// session and no purge log row, so the parts of a page after the purge, each bounded by what
/// is left of the limit, never ran. With work in every part and a limit of 2: every page does
/// at most 2 of it all told, the pages end, and they leave the state the whole Retention left.
#[test]
fn k7_2_a_retention_page_takes_every_part_within_its_limit() {
    let t = PURGE_LOG_SECS.to_i64() + 10_000;
    let build = || {
        let mut db = MetaDb::open_memory().unwrap();
        let mut i = 0;
        let mut step = |db: &mut MetaDb, req: RaftRequest| {
            i += 1;
            apply(db, i, &req)
        };
        // 3 purge log rows from a tick long ago
        for k in ["old1", "old2", "old3"] {
            step(&mut db, put(k, 5));
            step(&mut db, delete(k, 10));
        }
        let r = step(
            &mut db,
            RaftRequest::Retention {
                at: 50,
                uploads_before: 0,
                cold_before: 0,
                purge: vec![(B.into(), 30)],
            },
        );
        assert_eq!(
            r,
            RaftResponse::Purged {
                objects: 3,
                bytes: 30
            }
        );
        // 2 versions to purge (deleted before 300), 4 to flag cold (deleted after it)
        for k in ["p1", "p2"] {
            step(&mut db, put(k, 100));
            step(&mut db, delete(k, 200));
        }
        for k in ["c1", "c2", "c3", "c4"] {
            step(&mut db, put(k, 100));
            step(&mut db, delete(k, 400));
        }
        step(&mut db, put("live", 100));
        // 3 expired uploads
        for u in ["u1", "u2", "u3"] {
            step(
                &mut db,
                RaftRequest::MultipartCreate {
                    bucket: B.into(),
                    key: format!("k-{u}"),
                    upload_id: u.into(),
                    content_type: None,
                    user_meta: Vec::new(),
                    at: 100,
                },
            );
        }
        // 5 sessions, expired at the tick
        for s in 1..=5u8 {
            let r = step(
                &mut db,
                RaftRequest::SessionOpen {
                    bucket: B.into(),
                    session: [s; 16],
                    nonce: [s; 32],
                    reserved: 10,
                    chunk_limit: 1,
                    ttl_secs: 3600,
                    at: 100,
                    quota: ROOMY,
                    replaces: None,
                },
            );
            assert_eq!(r, RaftResponse::Ok);
        }
        (db, i)
    };
    let tick = |limit: Option<u32>| {
        let (at, uploads_before, cold_before, purge) = (t, 1000, 1000, vec![(B.into(), 300)]);
        match limit {
            None => RaftRequest::Retention {
                at,
                uploads_before,
                cold_before,
                purge,
            },
            Some(limit) => RaftRequest::RetentionPage {
                at,
                uploads_before,
                cold_before,
                purge,
                limit,
            },
        }
    };
    let (mut whole, i) = build();
    assert_eq!(
        retention_left(&whole, t),
        [2, 4, 3, 5, 3],
        "work in every part"
    );
    let r = apply(&mut whole, i + 1, &tick(None));
    assert_eq!(
        r,
        RaftResponse::Purged {
            objects: 2,
            bytes: 20
        }
    );
    assert_eq!(
        retention_left(&whole, t),
        [0; 5],
        "the whole tick did all of it"
    );

    let (mut paged, mut i) = build();
    let mut objects = 0;
    let mut pages = 0;
    loop {
        let before = retention_left(&paged, t);
        i += 1;
        pages += 1;
        let r = apply(&mut paged, i, &tick(Some(2)));
        let RaftResponse::PurgedPage {
            objects: o, more, ..
        } = r
        else {
            panic!("{r:?}");
        };
        let after = retention_left(&paged, t);
        let done: i64 = before.iter().zip(&after).map(|(b, a)| b - a).sum();
        assert!(
            (0..=2).contains(&done),
            "K7-2: page {pages} did {done} ({before:?} -> {after:?})"
        );
        assert!(before.iter().zip(&after).all(|(b, a)| a <= b));
        objects += o;
        if !more {
            break;
        }
        assert!(pages < 20, "the pages end");
    }
    // 17 rows of work at 2 a page: 8 full pages, then one with 1 and nothing left
    assert_eq!(pages, 9);
    assert_eq!(objects, 2, "the pages purge what the whole tick did");
    assert_eq!(retention_left(&paged, t), [0; 5]);
    assert_eq!(retention_dump(&paged), retention_dump(&whole));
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

/// A list and a single read name the same version of an object: after its first write, after another
/// write over it, and after it was deleted and written again. RED when a list leaves the version out
/// or counts by itself: a device that replaces "version 7" would then replace something else.
#[test]
fn a_list_names_the_version_that_a_read_names() {
    let mut db = MetaDb::open_memory().unwrap();
    let same = |db: &MetaDb, keys: &[&str]| {
        for prefix in ["", "s/"] {
            let page = db.list(B, prefix, None, None, 1000).unwrap();
            let listed: Vec<(&str, u64)> = page
                .entries
                .iter()
                .map(|row| (row.key.as_str(), row.version))
                .collect();
            let read: Vec<(&str, u64)> = keys
                .iter()
                .map(|key| (*key, db.object(B, key, false).unwrap().unwrap().version))
                .collect();
            assert_eq!(listed, read, "with the prefix `{prefix}`");
        }
    };
    for (index, key) in [(5, "s/a"), (6, "s/b"), (9, "s/c")] {
        apply(&mut db, index, &put(key, index as i64));
    }
    same(&db, &["s/a", "s/b", "s/c"]);
    apply(&mut db, 12, &put("s/b", 12));
    same(&db, &["s/a", "s/b", "s/c"]);
    apply(&mut db, 13, &delete("s/a", 13));
    same(&db, &["s/b", "s/c"]);
    apply(&mut db, 20, &put("s/a", 20));
    same(&db, &["s/a", "s/b", "s/c"]);
    assert_eq!(db.object(B, "s/a", false).unwrap().unwrap().version, 20);
}

/// The purges in the order of their numbers, as the off-site copy reads them.
fn purged(db: &MetaDb) -> Vec<(String, u64)> {
    let rows = db.purges_after(0, 100).unwrap();
    rows.into_iter().map(|row| (row.key, row.version)).collect()
}

fn named(rows: &[(&str, u64)]) -> Vec<(String, u64)> {
    let row = |(key, version): &(&str, u64)| (key.to_string(), *version);
    rows.iter().map(row).collect()
}

/// Three files are deleted in the order c, b, a. All ways to end them number the purges in this order. A server with other numbers would
/// make the off-site copy leave out a purge when it becomes the leader.
#[test]
fn the_purges_of_a_tick_have_the_same_numbers_on_every_server() {
    let build = || {
        let mut db = MetaDb::open_memory().unwrap();
        for (index, key) in [(1, "a"), (2, "b"), (3, "c")] {
            apply(&mut db, index, &put(key, 10));
        }
        for (index, key) in [(4, "c"), (5, "b"), (6, "a")] {
            apply(&mut db, index, &delete(key, 10 + index as i64));
        }
        db
    };
    let in_the_order_of_their_end = named(&[("c", 3), ("b", 2), ("a", 1)]);
    let purge = vec![(B.to_string(), 100)];

    let mut whole = build();
    let tick = RaftRequest::Retention {
        at: 1000,
        uploads_before: 0,
        cold_before: 0,
        purge: purge.clone(),
    };
    apply(&mut whole, 7, &tick);
    assert_eq!(purged(&whole), in_the_order_of_their_end);

    let mut paged = build();
    let page = RaftRequest::RetentionPage {
        at: 1000,
        uploads_before: 0,
        cold_before: 0,
        purge,
        limit: 2,
    };
    apply(&mut paged, 7, &page);
    apply(&mut paged, 8, &page);
    assert_eq!(purged(&paged), in_the_order_of_their_end);
}

/// A bucket goes at once or in pages, and the purges have the same numbers. The second version of `a` was written by a server whose clock
/// was behind, so it is older by the clock and newer by its number.
#[test]
fn the_purges_of_a_bucket_have_the_same_numbers_on_every_server() {
    let build = || {
        let mut db = MetaDb::open_memory().unwrap();
        for (index, key, at) in [(1, "b", 20), (2, "a", 20), (3, "a", 10)] {
            apply(&mut db, index, &put(key, at));
        }
        db
    };
    let by_key_and_number = named(&[("a", 2), ("a", 3), ("b", 1)]);

    let mut whole = build();
    let bucket = B.to_string();
    apply(&mut whole, 4, &RaftRequest::BucketPurge { bucket, at: 50 });
    assert_eq!(purged(&whole), by_key_and_number);

    let mut paged = build();
    let page = RaftRequest::PurgeBucketPage {
        bucket: B.into(),
        at: 50,
        limit: 2,
    };
    apply(&mut paged, 4, &page);
    apply(&mut paged, 5, &page);
    assert_eq!(purged(&paged), by_key_and_number);
}

/// A space can have ten million files and three deleted ones. The list of the deleted ones reads three rows and not ten million: it goes
/// over the index `objects_hidden`, which has no other rows, and that index has them in the order of the list already.
#[test]
fn the_deleted_files_of_a_space_are_found_without_the_others() {
    let db = MetaDb::open_memory().unwrap();
    let ask = "explain query plan select key, etag from objects where bucket = ?1 and key > ?2 and key < ?3 \
               and deleted_at > 0 order by key limit ?4";
    let mut ask = db.conn.prepare(ask).unwrap();
    let steps: Vec<String> = ask
        .query_map(params![B, "s/", "s0", 1000], |row| row.get(3))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let [step] = steps.as_slice() else {
        panic!("more than one step, so the rows are sorted afterwards: {steps:?}");
    };
    assert!(
        step.starts_with("SEARCH")
            && step.contains("USING INDEX objects_hidden (bucket=? AND key>? AND key<?)"),
        "{step}"
    );
}

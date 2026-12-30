//! meta.db and RF4's request ids ([`RaftRequest::Proposed`]): an entry proposed again, or
//! applied late, applies once and gets its first answer (K2-3, K2-4); an abort of a session not
//! open yet ends it for good (K2-1); the authority table holds in the log itself (K12-1).

use super::*;

const B: &str = "b";

/// A quota no test write comes near.
const ROOMY: QuotaCheck = QuotaCheck::Enforce(StoredBytes(u64::MAX));

/// The leader of these tests' log.
const LEADER: u64 = 1;

/// Applies `req` as leader `leader` logged it at `index`.
fn apply_by(db: &mut MetaDb, index: u64, leader: u64, req: &RaftRequest) -> RaftResponse {
    let tx = db.conn.transaction().unwrap();
    let r = MetaDb::apply_logged(&tx, index, Some(leader), req, &db.checker).unwrap();
    tx.commit().unwrap();
    r
}

fn apply(db: &mut MetaDb, index: u64, req: &RaftRequest) -> RaftResponse {
    apply_by(db, index, LEADER, req)
}

/// `inner` as the leader logs it: under request `id`, proposed by `from`, at `at`.
fn proposed(id: u8, from: u64, at: i64, inner: RaftRequest) -> RaftRequest {
    RaftRequest::Proposed {
        id: [id; 16],
        from,
        at,
        inner: Box::new(inner),
    }
}

fn put(key: &str, etag: &str, at: i64) -> RaftRequest {
    RaftRequest::Put {
        bucket: B.into(),
        key: key.into(),
        meta: ObjectMeta {
            size: azlin_proto::units::ByteSize::new(10),
            etag: etag.into(),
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

fn open(session: u8, reserved: u64, at: i64) -> RaftRequest {
    RaftRequest::SessionOpen {
        bucket: B.into(),
        session: [session; 16],
        nonce: [session; 32],
        reserved,
        chunk_limit: 1,
        ttl_secs: 3600,
        at,
        quota: ROOMY,
        replaces: None,
    }
}

fn abort(session: u8, at: i64) -> RaftRequest {
    RaftRequest::SessionAbort {
        session: [session; 16],
        at,
    }
}

/// K2-3: a forward's answer was lost (the 30 s timeout, an election) and the proposer sent the
/// same Put again. Both applied: two versions of one write, and a conditional write's second
/// apply answered 412 for a write that exists. Under its request id the second apply gets the
/// first answer and adds nothing.
#[test]
fn k2_3_a_put_proposed_again_applies_once() {
    let mut db = MetaDb::open_memory().unwrap();
    let first = apply(&mut db, 1, &proposed(7, 2, 10, put("k", "v1", 10)));
    assert!(
        matches!(first, RaftResponse::Written { version: 1, .. }),
        "{first:?}"
    );
    let again = apply(&mut db, 2, &proposed(7, 2, 12, put("k", "v1", 12)));
    assert_eq!(again, first, "K2-3: the second apply answers as the first");
    assert_eq!(
        db.versions(B, "k").unwrap().len(),
        1,
        "K2-3: one write, one version"
    );
    // another request id is another write
    let other = apply(&mut db, 3, &proposed(8, 2, 13, put("k", "v2", 13)));
    assert!(
        matches!(other, RaftResponse::Written { version: 3, .. }),
        "{other:?}"
    );
    assert_eq!(db.versions(B, "k").unwrap().len(), 2);
}

/// K2-3: a Delete whose answer was lost is sent again after a client wrote the key anew: the
/// second apply deleted the new write. Under its request id it does not.
#[test]
fn k2_3_a_delete_proposed_again_never_deletes_a_newer_write() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(&mut db, 1, &put("k", "v1", 10));
    let first = apply(&mut db, 2, &proposed(5, 2, 11, delete("k", 11)));
    assert_eq!(first, RaftResponse::Deleted { existed: true });
    apply(&mut db, 3, &put("k", "v2", 12));
    let again = apply(&mut db, 4, &proposed(5, 2, 13, delete("k", 13)));
    assert_eq!(again, first, "the first answer");
    assert_eq!(
        db.object(B, "k", false).unwrap().map(|m| m.etag),
        Some("v2".to_string()),
        "K2-3: the newer write stays"
    );
}

/// K2-4: an operator's restore applied; its status did not reach Turso, then leadership moved,
/// and the new leader read the request still queued and applied it again, tombstoning
/// everything the drive wrote since. Under the request's own id (both leaders derive it) the
/// second proposal gets the first answer and the newer write stays.
#[test]
fn k2_4_a_restore_request_applied_again_by_a_new_leader_changes_nothing() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(&mut db, 1, &put("a", "v1", 10));
    apply(&mut db, 2, &delete("a", 20));
    let rid = azlin_proto::raft::request_id_of("restore_requests:r1");
    let restore = |from: u64, at: i64| RaftRequest::Proposed {
        id: rid,
        from,
        at,
        inner: Box::new(RaftRequest::Restore {
            bucket: B.into(),
            prefix: String::new(),
            as_of: 15,
            at,
        }),
    };
    let first = apply_by(&mut db, 3, 1, &restore(1, 30));
    assert_eq!(first, RaftResponse::Restored { objects: 1 });
    // the drive writes on
    apply(&mut db, 4, &put("a", "v2", 40));
    let retained = db.retained(B).required("retained").unwrap();
    // n2 leads now and proposes the queued request again
    let again = apply_by(&mut db, 5, 2, &restore(2, 50));
    assert_eq!(again, first, "the first answer");
    assert_eq!(
        db.retained(B).required("retained").unwrap(),
        retained,
        "K2-4: a restore applied again tombstones the current copy and grows the retained bytes"
    );
    assert_eq!(
        db.versions(B, "a").unwrap().len(),
        3,
        "v1, its revived copy, v2"
    );
    assert_eq!(
        db.object(B, "a", false).unwrap().map(|m| m.etag),
        Some("v2".to_string()),
        "K2-4: the restore applied again and tombstoned the drive's newer write"
    );
    assert_eq!(
        azlin_proto::raft::request_id_of("restore_requests:r1"),
        rid,
        "every leader derives the same id"
    );
    assert_ne!(azlin_proto::raft::request_id_of("restore_requests:r2"), rid);
}

/// REVIEW28 B3-1, the boundary the leader's age gate (`repair::RESTORE_MAX_AGE`) relies on: the
/// answer kept under a request id is forgotten once a later entry is applied `REQUEST_TTL_SECS`
/// after it. A restore page proposed again after that is not recognised: it applies a second
/// time, rolls the key back to `as_of` and tombstones the drive's newer write. Inside the window
/// it still gets its first answer (the test above).
#[test]
fn k2_4_the_answer_under_a_request_id_is_forgotten_after_the_ttl() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(&mut db, 1, &put("a", "v1", 10));
    apply(&mut db, 2, &delete("a", 20));
    let rid = azlin_proto::raft::request_id_of("restore_requests:r1:first");
    let page = |at: i64| RaftRequest::Proposed {
        id: rid,
        from: LEADER,
        at,
        inner: Box::new(RaftRequest::RestorePage {
            bucket: B.into(),
            prefix: String::new(),
            as_of: 15,
            at,
            after: None,
            limit: 100,
        }),
    };
    let etag = |db: &MetaDb| db.object(B, "a", false).unwrap().map(|m| m.etag);
    let first = apply(&mut db, 3, &page(100));
    assert_eq!(
        first,
        RaftResponse::RestoredPage {
            objects: 1,
            next: None
        }
    );
    assert_eq!(etag(&db).as_deref(), Some("v1"), "revived");
    // the drive writes on
    apply(&mut db, 4, &put("a", "v2", 200));
    // inside the window a repeat gets the first answer and changes nothing
    assert_eq!(apply(&mut db, 5, &page(300)), first);
    assert_eq!(etag(&db).as_deref(), Some("v2"));
    // past it, any other proposed entry forgets the answer ...
    let ttl = azlin_proto::raft::REQUEST_TTL_SECS.to_i64();
    let later = 100 + ttl + 1;
    apply(
        &mut db,
        6,
        &proposed(9, LEADER, later, put("z", "z", later)),
    );
    // ... and the same restore applies again: the newer write is gone from the current state,
    // and so is every key made since (z did not exist at as_of)
    let replay = apply(&mut db, 7, &page(later + 1));
    assert_eq!(
        replay,
        RaftResponse::RestoredPage {
            objects: 2,
            next: None
        },
        "applied a second time: a and z"
    );
    assert_eq!(
        db.object(B, "z", false).unwrap().map(|m| m.etag),
        None,
        "B3-1: a key made after as_of is tombstoned by the replay"
    );
    assert_eq!(
        etag(&db).as_deref(),
        Some("v1"),
        "B3-1: the replay rolled the key back to as_of"
    );
}

/// K2-1: a SessionOpen missed the leader's 10 s wait and was answered 503; the writer aborted
/// it, the abort met no session (NoSuchSession) and changed nothing, then the open applied and
/// held its bytes against the drive's quota for the 7 days of a session. An abort under a
/// request id ends the session whether it opened or not: the late open is refused and holds
/// nothing.
#[test]
fn k2_1_a_session_open_applied_after_its_abort_holds_nothing() {
    let mut db = MetaDb::open_memory().unwrap();
    let ended = apply(&mut db, 1, &proposed(1, 3, 10, abort(9, 10)));
    assert_eq!(ended, RaftResponse::NoSuchSession, "nothing was open");
    let late = apply(&mut db, 2, &proposed(2, 3, 11, open(9, 1_000_000, 11)));
    assert!(
        matches!(late, RaftResponse::Error(_)),
        "K2-1: the late open applied: {late:?}"
    );
    assert_eq!(
        db.reserved(B).unwrap(),
        0,
        "K2-1: the late open holds the drive's quota"
    );
    assert!(db.session(&[9; 16]).unwrap().is_none());
    // the end names no chunk id for the GC
    let o = db.orphans(10).unwrap();
    assert_eq!(o.len(), 1);
    assert_eq!(o[0].chunk_limit, 0);
    // an open and its abort in the usual order still work
    assert_eq!(
        apply(&mut db, 3, &proposed(3, 3, 12, open(4, 100, 12))),
        RaftResponse::Ok
    );
    assert_eq!(db.reserved(B).unwrap(), 100);
    assert_eq!(
        apply(&mut db, 4, &proposed(4, 3, 13, abort(4, 13))),
        RaftResponse::Ok
    );
    assert_eq!(db.reserved(B).unwrap(), 0);
}

/// K12-1: any server of the group could abort (or commit) another server's upload session: a
/// write in flight failed. The server that opened a session is recorded with it, and the log
/// applies its abort and its commit only from that server.
#[test]
fn k12_1_a_session_is_aborted_only_by_the_server_that_opened_it() {
    let mut db = MetaDb::open_memory().unwrap();
    assert_eq!(
        apply(&mut db, 1, &proposed(1, 3, 10, open(5, 100, 10))),
        RaftResponse::Ok
    );
    let foreign = apply(&mut db, 2, &proposed(2, 4, 11, abort(5, 11)));
    assert!(
        matches!(foreign, RaftResponse::Error(_)),
        "K12-1: n4 aborted n3's session: {foreign:?}"
    );
    assert!(db.session(&[5; 16]).unwrap().is_some(), "still open");
    assert_eq!(db.reserved(B).unwrap(), 100);
    assert_eq!(
        apply(&mut db, 3, &proposed(3, 3, 12, abort(5, 12))),
        RaftResponse::Ok,
        "its opener ends it"
    );
    assert!(db.session(&[5; 16]).unwrap().is_none());
}

/// K12-1: an entry only the leader proposes (its own ticks, an operator's order) applies only
/// as the logging leader's own: a GcDone { before: i64::MAX } from another server emptied every
/// delete queue at once.
#[test]
fn k12_1_a_leader_only_entry_applies_only_as_the_logging_leader_s_own() {
    let mut db = MetaDb::open_memory().unwrap();
    let dead = [5u8; 16];
    db.conn
        .execute(
            "insert into deletes(pg, chunk, bucket, at) values(?1, ?2, 'b', 100)",
            rusqlite::params![pg_of(&dead), &dead[..]],
        )
        .unwrap();
    let gc = |from: u64, id: u8| proposed(id, from, 200, RaftRequest::GcDone { before: i64::MAX });
    let r = apply_by(&mut db, 1, 1, &gc(2, 1));
    assert!(
        matches!(r, RaftResponse::Error(_)),
        "K12-1: n2's GcDone applied under leader n1: {r:?}"
    );
    assert_eq!(db.deletes(None, 10).unwrap().len(), 1, "the queue stays");
    assert_eq!(apply_by(&mut db, 2, 1, &gc(1, 2)), RaftResponse::Ok);
    assert!(db.deletes(None, 10).unwrap().is_empty(), "the leader's own");
    // a server's report speaks only for itself
    let report = |reporter: u32| RaftRequest::DrainAdvice {
        reporter,
        at: 10,
        disks: vec![7],
    };
    assert!(matches!(
        apply(&mut db, 3, &proposed(3, 3, 10, report(2))),
        RaftResponse::Error(_)
    ));
    assert!(db
        .drain_advice()
        .required("drain advice")
        .unwrap()
        .is_empty());
    assert_eq!(
        apply(&mut db, 4, &proposed(4, 2, 10, report(2))),
        RaftResponse::Ok
    );
    assert!(db
        .drain_advice()
        .required("drain advice")
        .unwrap()
        .contains(&7));
}

/// RF4: a request id answers again for REQUEST_TTL_SECS, then its row goes (a few with each
/// later entry), so the table does not grow with every write ever made.
#[test]
fn rf4_a_request_id_is_kept_for_its_window_then_forgotten() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(&mut db, 1, &proposed(1, 2, 10, put("a", "e", 10)));
    let count = |db: &MetaDb| -> i64 {
        db.conn
            .query_row("select count(*) from requests", [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(count(&db), 1);
    apply(
        &mut db,
        2,
        &proposed(2, 2, 10 + REQUEST_TTL_SECS.to_i64(), put("b", "e", 11)),
    );
    assert_eq!(count(&db), 2, "within its window");
    apply(
        &mut db,
        3,
        &proposed(3, 2, 11 + REQUEST_TTL_SECS.to_i64(), put("c", "e", 12)),
    );
    assert_eq!(count(&db), 2, "the first id's window ended");
    // the forgotten id is a new request now
    let again = apply(
        &mut db,
        4,
        &proposed(1, 2, 12 + REQUEST_TTL_SECS.to_i64(), put("a", "e", 13)),
    );
    assert!(
        matches!(again, RaftResponse::Written { version: 4, .. }),
        "{again:?}"
    );
}

/// RF4: the leader puts an entry under its request id once, outermost; a Proposed inside
/// another entry is refused and changes nothing.
#[test]
fn rf4_a_proposed_entry_inside_another_is_refused() {
    let mut db = MetaDb::open_memory().unwrap();
    let nested = proposed(1, 2, 10, proposed(2, 2, 10, put("a", "e", 10)));
    assert!(matches!(apply(&mut db, 1, &nested), RaftResponse::Error(_)));
    assert!(db.object(B, "a", false).unwrap().is_none());
}

/// TESTREVIEW27: SessionOpen took any chunk limit, and the GC derives at most one entry's worth
/// (2048) of ids from an ended session's nonce, so a session over it leaked the rest of its
/// shards. Under its request id an open over one entry's chunk ids is refused and holds nothing.
#[test]
fn a_session_open_over_one_entry_s_chunk_ids_is_refused() {
    let mut db = MetaDb::open_memory().unwrap();
    let mut big = open(1, 100, 10);
    if let RaftRequest::SessionOpen { chunk_limit, .. } = &mut big {
        *chunk_limit = 1_192_093;
    }
    let r = apply(&mut db, 1, &proposed(1, 3, 10, big));
    assert!(matches!(r, RaftResponse::Error(_)), "{r:?}");
    assert_eq!(db.reserved(B).unwrap(), 0);
    assert!(db.session(&[1; 16]).unwrap().is_none());
    let mut most = open(2, 100, 10);
    if let RaftRequest::SessionOpen { chunk_limit, .. } = &mut most {
        *chunk_limit = SESSION_CHUNKS_MAX as u32;
    }
    assert_eq!(
        apply(&mut db, 2, &proposed(2, 3, 10, most)),
        RaftResponse::Ok
    );
}

/// TESTREVIEW27: a bucket move's late write (PutIfMoved) of a placed Commit, refused because the
/// key is no longer the mover's copy, answered PreconditionFailed before the commit ran, so its
/// session stayed open and held its bytes for 7 days. Under its request id a commit that writes
/// nothing ends its session: the hold ends and its chunk ids go to the GC.
#[test]
fn a_refused_late_commit_ends_its_session() {
    let mut db = MetaDb::open_memory().unwrap();
    // a client's write, not a mover's copy
    apply(&mut db, 1, &put("k", "client", 10));
    assert_eq!(
        apply(&mut db, 2, &proposed(1, 3, 10, open(4, 100, 10))),
        RaftResponse::Ok
    );
    assert_eq!(db.reserved(B).unwrap(), 100);
    let commit = RaftRequest::Commit {
        bucket: B.into(),
        key: "k".into(),
        meta: ObjectMeta {
            size: azlin_proto::units::ByteSize::new(10),
            etag: "e".into(),
            created_at: 11,
            chunks: vec![ChunkRef::placed(
                azlin_proto::ingest::chunk_id(&[4; 32], 0, 0),
                10,
                [1; 32],
                7,
            )],
            ..Default::default()
        },
        if_match: None,
        if_none_match_any: false,
        quota: ROOMY,
        proof: Proof {
            session: [4; 16],
            object: 0,
            receipts: Vec::new(),
            missing: Vec::new(),
            shards: Vec::new(),
            checked: true,
        },
    };
    let late = RaftRequest::PutIfMoved {
        inner: Box::new(commit),
    };
    let r = apply(&mut db, 3, &proposed(2, 3, 11, late));
    assert_eq!(r, RaftResponse::PreconditionFailed);
    assert_eq!(db.reserved(B).unwrap(), 0, "the session's hold ended");
    assert!(
        db.orphans(10).unwrap().iter().any(|o| o.session == [4; 16]),
        "its chunk ids go to the GC"
    );
    assert_eq!(
        db.object(B, "k", false).unwrap().map(|m| m.etag),
        Some("client".to_string()),
        "the client's write stays"
    );
}

/// ST-34 (TESTFIX27): the off-site restore checked the key before proposing its write, and the
/// write's If-None-Match: * sees live versions only: a client's delete committed between the two
/// let the restore's write through and the deleted key came back. A PutIfAbsent applies only
/// while the key has no version at all, checked in log order; a key never seen is written.
#[test]
fn st_34_a_restore_s_write_never_brings_back_a_key_deleted_before_it_applies() {
    let mut db = MetaDb::open_memory().unwrap();
    let restored = |key: &str, at: i64| {
        let mut w = put(key, "copy", at);
        if let RaftRequest::Put {
            if_none_match_any, ..
        } = &mut w
        {
            *if_none_match_any = true;
        }
        RaftRequest::PutIfAbsent { inner: Box::new(w) }
    };
    // the client writes and deletes the key after the restore's check, before its commit
    apply(&mut db, 1, &put("k", "client", 10));
    apply(&mut db, 2, &delete("k", 11));
    let r = apply(&mut db, 3, &restored("k", 12));
    assert_eq!(
        r,
        RaftResponse::PreconditionFailed,
        "ST-34: the restore wrote back a key deleted before its commit"
    );
    assert!(
        db.object(B, "k", false).unwrap().is_none(),
        "it stays deleted"
    );
    assert_eq!(db.versions(B, "k").unwrap().len(), 1, "nothing added");
    // a key the drive never had is written back
    let r = apply(&mut db, 4, &restored("new", 13));
    assert!(matches!(r, RaftResponse::Written { .. }), "{r:?}");
    // a live version stays too
    let r = apply(&mut db, 5, &restored("new", 14));
    assert_eq!(r, RaftResponse::PreconditionFailed);
}

/// ST-34: a restore's placed commit refused because the key has a version ends its session (the
/// hold ends, its chunk ids go to the GC), as a commit that ran does.
#[test]
fn st_34_a_refused_restore_commit_ends_its_session() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(&mut db, 1, &put("k", "client", 10));
    apply(&mut db, 2, &delete("k", 11));
    assert_eq!(apply(&mut db, 3, &open(4, 100, 12)), RaftResponse::Ok);
    let commit = RaftRequest::Commit {
        bucket: B.into(),
        key: "k".into(),
        meta: ObjectMeta {
            size: azlin_proto::units::ByteSize::new(10),
            etag: "e".into(),
            created_at: 13,
            chunks: vec![ChunkRef::placed(
                azlin_proto::ingest::chunk_id(&[4; 32], 0, 0),
                10,
                [1; 32],
                7,
            )],
            ..Default::default()
        },
        if_match: None,
        if_none_match_any: true,
        quota: ROOMY,
        proof: Proof {
            session: [4; 16],
            object: 0,
            receipts: Vec::new(),
            missing: Vec::new(),
            shards: Vec::new(),
            checked: true,
        },
    };
    let r = apply(
        &mut db,
        4,
        &RaftRequest::PutIfAbsent {
            inner: Box::new(commit),
        },
    );
    assert_eq!(r, RaftResponse::PreconditionFailed);
    assert_eq!(db.reserved(B).unwrap(), 0, "the session's hold ended");
    assert!(
        db.orphans(10).unwrap().iter().any(|o| o.session == [4; 16]),
        "its chunk ids go to the GC"
    );
}

/// RF4 (TESTREVIEW27, report 2, verified at apply_proposed): any entry under a request id that
/// had answered got that first answer and was never applied, so a server could take a derivable
/// id first (an operator's restore's) with a Delete and swallow the restore. An id answers only
/// the entry it was drawn for now: another one under it is refused and applies nothing, the same
/// one again still gets the first answer. (The leader also scopes a server's ids to that
/// server, seal_tests.rs.)
#[test]
fn rf4_a_request_id_answers_only_the_entry_it_was_drawn_for() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(&mut db, 1, &put("a", "v1", 10));
    apply(&mut db, 2, &delete("a", 20));
    let rid = azlin_proto::raft::request_id_of("restore_requests:r1");
    let taken = RaftRequest::Proposed {
        id: rid,
        from: 2,
        at: 30,
        inner: Box::new(delete("other", 30)),
    };
    assert_eq!(
        apply_by(&mut db, 3, 1, &taken),
        RaftResponse::Deleted { existed: false }
    );
    let restore = RaftRequest::Proposed {
        id: rid,
        from: 1,
        at: 40,
        inner: Box::new(RaftRequest::Restore {
            bucket: B.into(),
            prefix: String::new(),
            as_of: 15,
            at: 40,
        }),
    };
    let r = apply_by(&mut db, 4, 1, &restore);
    assert!(
        matches!(r, RaftResponse::Error(_)),
        "RF4: the restore under a taken id is answered as the other entry: {r:?}"
    );
    assert!(
        db.object(B, "a", false).unwrap().is_none(),
        "nothing applied"
    );
    // the entry the id was drawn for, proposed again (another time stamped), gets its answer
    let again = RaftRequest::Proposed {
        id: rid,
        from: 2,
        at: 50,
        inner: Box::new(delete("other", 50)),
    };
    assert_eq!(
        apply_by(&mut db, 5, 1, &again),
        RaftResponse::Deleted { existed: false }
    );
}

/// Every table but the request ids' and sm_meta, row by row.
fn tables(db: &MetaDb) -> Vec<String> {
    let names: Vec<String> = db
        .conn
        .prepare("select name from sqlite_master where type = 'table' order by name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .filter(|n: &String| n != "requests" && n != "sm_meta")
        .collect();
    let mut out = Vec::new();
    for t in names {
        let mut st = db.conn.prepare(&format!("select * from {t}")).unwrap();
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

/// K2-3 (TESTREVIEW27, report 2): a Put proposed again changes nothing at all, not only the
/// number of versions: every table but the request ids' is the same before and after.
#[test]
fn k2_3_a_put_proposed_again_changes_no_table() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(&mut db, 1, &proposed(7, 2, 10, put("k", "v1", 10)));
    let before = tables(&db);
    apply(&mut db, 2, &proposed(7, 2, 12, put("k", "v1", 12)));
    assert_eq!(tables(&db), before, "K2-3: the replay changed meta.db");
}

/// K12-1 (TESTREVIEW27, report 2): a session is committed only by the server that opened it: a
/// Commit from another server is refused, writes no object, and the session stays open.
#[test]
fn k12_1_a_session_is_committed_only_by_its_opener() {
    let mut db = MetaDb::open_memory().unwrap();
    assert_eq!(
        apply(&mut db, 1, &proposed(1, 3, 10, open(5, 100, 10))),
        RaftResponse::Ok
    );
    let commit = |session: u8| RaftRequest::Commit {
        bucket: B.into(),
        key: "k".into(),
        meta: ObjectMeta {
            size: azlin_proto::units::ByteSize::new(10),
            etag: "e".into(),
            created_at: 11,
            chunks: vec![ChunkRef::placed(
                azlin_proto::ingest::chunk_id(&[session; 32], 0, 0),
                10,
                [1; 32],
                7,
            )],
            ..Default::default()
        },
        if_match: None,
        if_none_match_any: false,
        quota: ROOMY,
        proof: Proof {
            session: [session; 16],
            object: 0,
            receipts: Vec::new(),
            missing: Vec::new(),
            shards: Vec::new(),
            checked: true,
        },
    };
    let foreign = apply(&mut db, 2, &proposed(2, 4, 11, commit(5)));
    assert!(
        matches!(foreign, RaftResponse::Error(_)),
        "K12-1: n4 committed n3's session: {foreign:?}"
    );
    assert!(db.object(B, "k", false).unwrap().is_none(), "no object");
    assert_eq!(db.reserved(B).unwrap(), 100, "the session is still open");
    let own = apply(&mut db, 3, &proposed(3, 3, 12, commit(5)));
    assert!(matches!(own, RaftResponse::Written { .. }), "{own:?}");
}

/// A `Put` of `key` as `etag` (`size` bytes) stamped `at`, made only while the object's ETag is
/// `if_match`.
fn put_if(key: &str, etag: &str, size: u64, at: i64, if_match: &str) -> RaftRequest {
    RaftRequest::Put {
        bucket: B.into(),
        key: key.into(),
        meta: ObjectMeta {
            size: azlin_proto::units::ByteSize::new(size),
            etag: etag.into(),
            created_at: at,
            ..Default::default()
        },
        if_match: Some(if_match.into()),
        if_none_match_any: false,
        quota: ROOMY,
    }
}

/// The object `key` as the tables hold it: its ETag and size, how many versions it has, and what
/// the bucket's usage counts (bytes, objects).
fn held(db: &MetaDb, key: &str) -> (Option<(String, u64)>, usize, (u64, u64)) {
    (
        db.object(B, key, false)
            .unwrap()
            .map(|m| (m.etag, m.size.get())),
        db.versions(B, key).unwrap().len(),
        db.usage(B).required("usage").unwrap(),
    )
}

/// E10a (A1, the audit of the owner's edge cases): an older but valid entry applied again - a
/// proposal sent twice, an entry re-proposed after a leader change - is refused by the object's
/// ETag, which the apply transaction compares itself; no clock takes part. The swap e1 -> e2 is
/// applied once; the same swap applied again as a plain entry, and under its request id after the
/// leader's memory of the id is gone, stamped by a leader whose clock is far in the past, honest, a
/// year ahead, and at the end of time (`leader_stamp`: its own clock, but no earlier than the
/// group's time while that is at most ten minutes ahead), answers PreconditionFailed every time and
/// leaves the object, its versions and the bucket's usage as they were. Inside the memory's window
/// the same id answers its first answer (K2-3) and writes nothing.
#[test]
fn a_replayed_conditional_put_is_refused_whatever_the_clock_says() {
    const T0: i64 = 1_800_000_000;
    const YEAR: i64 = 365 * 86_400;
    let swap = |at: i64| put_if("k", "e2", 12, at, "e1");
    let swapped = || {
        let mut db = MetaDb::open_memory().unwrap();
        apply(&mut db, 1, &put("k", "e1", T0 - 10));
        let first = apply(&mut db, 2, &proposed(7, 2, T0, swap(T0)));
        (db, first)
    };
    let (mut db, first) = swapped();
    assert!(
        matches!(first, RaftResponse::Written { version: 2, .. }),
        "{first:?}"
    );
    let settled = held(&db, "k");
    assert_eq!(
        settled,
        (Some(("e2".to_string(), 12)), 2, (12, 1)),
        "the swap landed once: e2 current, e1's version kept, one object of 12 bytes"
    );
    // inside the id's window the same entry answers as the first time and writes nothing
    let again = apply(&mut db, 3, &proposed(7, 2, T0 + 5, swap(T0 + 5)));
    assert_eq!(again, first, "K2-3: the first answer");
    assert_eq!(held(&db, "k"), settled);
    // the stamps of leaders whose clocks are decades behind, right, a year ahead and absurd
    let floor = T0 + 5;
    let stamps = [
        azlin_proto::raft::leader_stamp(0, floor),
        azlin_proto::raft::leader_stamp(floor - 10, floor),
        azlin_proto::raft::leader_stamp(floor + YEAR, floor),
        azlin_proto::raft::leader_stamp(i64::MAX, floor),
    ];
    assert_eq!(
        stamps,
        [0, floor, floor + YEAR, i64::MAX],
        "a clock within ten minutes behind the group's time stamps the group's, a clock further off stamps its own"
    );
    // a plain entry: nothing remembers it, the ETag alone refuses it
    for (n, at) in stamps.into_iter().enumerate() {
        let plain = apply(&mut db, 4 + n as u64, &swap(at));
        assert_eq!(
            plain,
            RaftResponse::PreconditionFailed,
            "plain, stamped {at}: {plain:?}"
        );
        assert_eq!(
            held(&db, "k"),
            settled,
            "plain, stamped {at}: the tables moved"
        );
    }
    // under its id once the leader's memory of the id is over: a later entry forgets it
    let later = T0 + REQUEST_TTL_SECS.to_i64() + 10;
    for at in stamps {
        let (mut db, first) = swapped();
        apply(&mut db, 3, &proposed(9, 2, later, put("z", "z", later)));
        let remembered: i64 = db
            .conn
            .query_row(
                "select count(*) from requests where id = ?1",
                [&[7u8; 16][..]],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            remembered, 0,
            "id 7 is forgotten: its replay is a new request"
        );
        let before = held(&db, "k");
        assert_eq!(
            (&before.0, before.1),
            (&settled.0, settled.1),
            "the swap's object and versions stand; the bucket's usage also counts z"
        );
        let replay = apply(&mut db, 4, &proposed(7, 2, at, swap(at)));
        assert_ne!(replay, first, "stamped {at}: the first answer is gone");
        assert_eq!(
            replay,
            RaftResponse::PreconditionFailed,
            "id 7 again, stamped {at}: {replay:?}"
        );
        assert_eq!(held(&db, "k"), before, "id 7 again, stamped {at}");
    }
}

/// E11 (A2, unit level): two writers read the same version and both put with `if_match` of its
/// ETag. Both proposals enter one Raft log; the apply transaction compares the ETag itself, so the
/// first applied wins (version = its log index) and the second finds the winner's ETag and gets
/// PreconditionFailed - never both, never a silent overwrite, and the loser's body, size and ETag
/// are nowhere. Two replicas that apply the same log end alike, and swapping the two entries in
/// the log swaps the winner on both: the winner is the log's, not the node's or the clock's.
#[test]
fn two_conditional_puts_for_one_etag_exactly_one_wins() {
    let (a, b) = (("ea", 11u64), ("eb", 22u64));
    for (first, second) in [(a, b), (b, a)] {
        let log = [
            put("k", "e1", 10),
            put_if("k", first.0, first.1, 20, "e1"),
            put_if("k", second.0, second.1, 20, "e1"),
        ];
        let mut ends = Vec::new();
        for replica in 0..2 {
            let mut db = MetaDb::open_memory().unwrap();
            let answers: Vec<RaftResponse> = log
                .iter()
                .zip(1u64..)
                .map(|(entry, index)| apply(&mut db, index, entry))
                .collect();
            let written = answers
                .iter()
                .filter(|r| matches!(r, RaftResponse::Written { .. }))
                .count();
            assert_eq!(
                written, 2,
                "replica {replica}: the seed and exactly one swap: {answers:?}"
            );
            assert!(
                matches!(&answers[1], RaftResponse::Written { version: 2, etag, .. } if etag == first.0),
                "replica {replica}: the first applied wins at its log index: {answers:?}"
            );
            assert_eq!(
                answers[2],
                RaftResponse::PreconditionFailed,
                "replica {replica}: the second finds the winner's ETag"
            );
            let end = held(&db, "k");
            assert_eq!(
                end,
                (Some((first.0.to_string(), first.1)), 2, (first.1, 1)),
                "replica {replica}: the winner's body only: its ETag and size current, e1's version kept, the usage the winner's"
            );
            ends.push(end);
        }
        assert_eq!(ends[0], ends[1], "two replicas of one log end alike");
    }
}

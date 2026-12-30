//! meta.db for placed writes: sessions hold quota until they commit, a commit is answered once and
//! repeated with its first answer, and whatever a write leaves behind (an expired or failed
//! session's chunk ids, a chunk nobody references, a position missing at the ack) is recorded
//! for the garbage collection and the repair.

use super::*;
use azlin_proto::ingest::chunk_id;
use azlin_proto::placement::pg_of;

const B: &str = "drive-a";

/// A quota no test write comes near.
const ROOMY: QuotaCheck = QuotaCheck::Enforce(StoredBytes(u64::MAX));

fn quota(bytes: u64) -> QuotaCheck {
    QuotaCheck::Enforce(StoredBytes(bytes))
}

fn apply(db: &mut MetaDb, index: u64, req: RaftRequest) -> RaftResponse {
    let tx = db.conn.transaction().unwrap();
    let r = MetaDb::apply(&tx, index, &req).unwrap();
    tx.commit().unwrap();
    r
}

fn nonce(seed: u8) -> [u8; 32] {
    [seed; 32]
}

fn open_session(sid: u8, reserved: u64, at: i64, quota: QuotaCheck) -> RaftRequest {
    RaftRequest::SessionOpen {
        bucket: B.into(),
        session: [sid; 16],
        nonce: nonce(sid),
        reserved,
        chunk_limit: 4,
        ttl_secs: 3600,
        at,
        quota,
        replaces: None,
    }
}

/// The chunks of a session's first object: ids from its nonce, as the ingest makes them.
fn chunks(sid: u8, n: u32, len: u32) -> Vec<ChunkRef> {
    (0..n)
        .map(|i| ChunkRef::placed(chunk_id(&nonce(sid), 0, i), len, [sid; 32], 7))
        .collect()
}

fn proof(sid: u8) -> Proof {
    Proof {
        session: [sid; 16],
        receipts: Vec::new(),
        missing: Vec::new(),
        shards: Vec::new(),
        checked: true,
        object: 0,
    }
}

fn commit(sid: u8, key: &str, size: u64, at: i64) -> RaftRequest {
    RaftRequest::Commit {
        bucket: B.into(),
        key: key.into(),
        meta: ObjectMeta {
            size: azlin_proto::units::ByteSize::new(size),
            etag: format!("etag-{sid}"),
            created_at: at,
            chunks: chunks(sid, 1, size as u32),
            ..Default::default()
        },
        if_match: None,
        if_none_match_any: false,
        quota: ROOMY,
        proof: proof(sid),
    }
}

#[test]
fn a_placed_chunk_keeps_its_hash_and_epoch_through_meta_db() {
    let mut db = MetaDb::open_memory().unwrap();
    assert_eq!(
        apply(&mut db, 1, open_session(1, 100, 10, ROOMY)),
        RaftResponse::Ok
    );
    let r = apply(&mut db, 2, commit(1, "k", 100, 11));
    assert!(
        matches!(r, RaftResponse::Written { version: 2, .. }),
        "{r:?}"
    );
    let m = db.object(B, "k", false).unwrap().expect("committed");
    assert_eq!(m.chunks, chunks(1, 1, 100));
    assert!(m.chunks[0].is_placed());
    assert_eq!(m.chunks[0].epoch, 7);
    assert_eq!(m.chunks[0].blake3, [1; 32]);
    assert!(m.chunks[0].pieces.is_empty());
    let c = db.chunk(&m.chunks[0].id).required("the chunk row").unwrap();
    assert_eq!(c, m.chunks[0]);
}

#[test]
fn a_commit_whose_proof_the_leader_did_not_check_is_refused() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(&mut db, 1, open_session(1, 100, 10, ROOMY));
    let mut req = commit(1, "k", 100, 11);
    if let RaftRequest::Commit { proof, .. } = &mut req {
        proof.checked = false;
    }
    assert!(matches!(apply(&mut db, 2, req), RaftResponse::Error(_)));
    assert!(db.object(B, "k", false).unwrap().is_none());
}

#[test]
fn a_commit_whose_chunk_ids_do_not_come_from_its_session_is_refused() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(&mut db, 1, open_session(1, 100, 10, ROOMY));
    let mut req = commit(1, "k", 100, 11);
    if let RaftRequest::Commit { meta, .. } = &mut req {
        // ids from another nonce: chosen by the writer, unknown to the cleanup
        meta.chunks = chunks(9, 1, 100);
    }
    assert!(matches!(apply(&mut db, 2, req), RaftResponse::Error(_)));
    // TESTREVIEW27 (existing MINOR, db_placed_tests:115): the refused commit ends its session as
    // an orphan, so the GC drops what it wrote under its own ids, and its hold ends
    let o = db.orphans(10).unwrap();
    assert_eq!(o.len(), 1, "{o:?}");
    assert_eq!((o[0].session, o[0].nonce), ([1; 16], nonce(1)));
    assert_eq!(db.reserved(B).unwrap(), 0);
    assert!(db.session(&[1; 16]).unwrap().is_none());
    assert!(db.object(B, "k", false).unwrap().is_none());
    assert!(matches!(
        db.chunk(&chunks(9, 1, 100)[0].id),
        azlin_proto::outcome::Read::Absent
    ));
    assert_eq!(
        apply(&mut db, 3, commit(1, "k", 100, 12)),
        RaftResponse::NoSuchSession,
        "the ended session never commits after"
    );
}

/// TESTREVIEW27 (new MINOR, meta/db.rs:2001): a commit takes exactly its session's chunk limit
/// of ids and not one more. One fewer refuses objects of exactly the limit for good; one more lets
/// ids past what the orphan GC enumerates into meta.db.
#[test]
fn a_commit_takes_exactly_its_chunk_limit_and_not_one_more() {
    let mut db = MetaDb::open_memory().unwrap();
    // open_session's limit is 4
    apply(&mut db, 1, open_session(1, 100, 10, ROOMY));
    let mut req = commit(1, "four", 100, 11);
    if let RaftRequest::Commit { meta, .. } = &mut req {
        meta.chunks = chunks(1, 4, 25);
    }
    let r = apply(&mut db, 2, req);
    assert!(matches!(r, RaftResponse::Written { .. }), "{r:?}");
    assert_eq!(
        db.object(B, "four", false).unwrap().unwrap().chunks.len(),
        4
    );
    apply(&mut db, 3, open_session(2, 100, 10, ROOMY));
    let mut req = commit(2, "five", 100, 11);
    if let RaftRequest::Commit { meta, .. } = &mut req {
        meta.chunks = chunks(2, 5, 20);
    }
    assert!(matches!(apply(&mut db, 4, req), RaftResponse::Error(_)));
    assert!(db.object(B, "five", false).unwrap().is_none());
    assert!(
        db.orphans(10).unwrap().iter().any(|o| o.session == [2; 16]),
        "the refused session's ids go to the GC"
    );
    assert_eq!(db.reserved(B).unwrap(), 0);
    for c in chunks(2, 5, 20) {
        assert!(
            matches!(db.chunk(&c.id), azlin_proto::outcome::Read::Absent),
            "no chunk row of it"
        );
    }
}

#[test]
fn an_open_session_holds_its_bytes_against_the_quota_until_it_commits() {
    let mut db = MetaDb::open_memory().unwrap();
    assert_eq!(
        apply(&mut db, 1, open_session(1, 60, 10, quota(100))),
        RaftResponse::Ok
    );
    assert_eq!(db.reserved(B).unwrap(), 60);
    assert_eq!(
        apply(&mut db, 2, open_session(2, 50, 10, quota(100))),
        RaftResponse::QuotaExceeded,
        "60 held + 50 > 100"
    );
    assert!(matches!(
        apply(&mut db, 3, commit(1, "a", 60, 11)),
        RaftResponse::Written { .. }
    ));
    assert_eq!(db.reserved(B).unwrap(), 0, "the commit ends the hold");
    assert_eq!(db.usage(B).absent_is((0, 0)).unwrap(), (60, 1));
    assert_eq!(
        apply(&mut db, 4, open_session(3, 40, 12, quota(100))),
        RaftResponse::Ok
    );
    assert_eq!(
        apply(&mut db, 5, open_session(4, 1, 12, quota(100))),
        RaftResponse::QuotaExceeded
    );
}

#[test]
fn a_commit_repeated_with_the_same_session_gets_the_first_answer_and_no_new_version() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(&mut db, 1, open_session(1, 100, 10, ROOMY));
    let first = apply(&mut db, 2, commit(1, "k", 100, 11));
    let again = apply(&mut db, 3, commit(1, "k", 100, 12));
    assert_eq!(first, again);
    assert_eq!(db.versions(B, "k").unwrap().len(), 1);
    assert_eq!(db.usage(B).absent_is((0, 0)).unwrap(), (100, 1));
}

#[test]
fn a_commit_or_abort_of_an_unknown_session_is_refused() {
    let mut db = MetaDb::open_memory().unwrap();
    assert_eq!(
        apply(&mut db, 1, commit(5, "k", 100, 11)),
        RaftResponse::NoSuchSession
    );
    assert_eq!(
        apply(
            &mut db,
            2,
            RaftRequest::SessionAbort {
                session: [5; 16],
                at: 12
            }
        ),
        RaftResponse::NoSuchSession
    );
}

#[test]
fn an_aborted_session_leaves_its_nonce_for_the_garbage_collection_and_frees_its_hold() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(&mut db, 1, open_session(1, 100, 10, ROOMY));
    let r = apply(
        &mut db,
        2,
        RaftRequest::SessionAbort {
            session: [1; 16],
            at: 20,
        },
    );
    assert_eq!(r, RaftResponse::Ok);
    assert_eq!(db.reserved(B).unwrap(), 0);
    let o = db.orphans(10).unwrap();
    assert_eq!(o.len(), 1);
    assert_eq!(
        (o[0].session, o[0].nonce, o[0].chunk_limit, o[0].at),
        ([1; 16], nonce(1), 4, 20)
    );
    assert_eq!(
        apply(&mut db, 3, commit(1, "k", 100, 21)),
        RaftResponse::NoSuchSession,
        "an aborted session never commits"
    );
}

#[test]
fn a_commit_that_fails_its_condition_ends_the_session_and_leaves_an_orphan() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(&mut db, 1, open_session(1, 100, 10, ROOMY));
    apply(&mut db, 2, commit(1, "k", 100, 11));
    apply(&mut db, 3, open_session(2, 100, 12, ROOMY));
    let mut req = commit(2, "k", 100, 13);
    if let RaftRequest::Commit {
        if_none_match_any, ..
    } = &mut req
    {
        *if_none_match_any = true;
    }
    assert_eq!(apply(&mut db, 4, req), RaftResponse::PreconditionFailed);
    assert_eq!(db.reserved(B).unwrap(), 0);
    assert!(db.orphans(10).unwrap().iter().any(|o| o.session == [2; 16]));
    assert!(matches!(db.chunk(&chunks(2, 1, 100)[0].id), Read::Absent));
}

#[test]
fn an_expired_session_becomes_an_orphan_at_the_retention_tick() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(&mut db, 1, open_session(1, 100, 10, ROOMY));
    apply(&mut db, 2, open_session(2, 100, 10, ROOMY));
    apply(&mut db, 3, commit(2, "k", 100, 11));
    let tick = |at: i64| RaftRequest::Retention {
        at,
        uploads_before: 0,
        cold_before: 0,
        purge: vec![],
    };
    apply(&mut db, 4, tick(10 + 3599));
    assert!(db.orphans(10).unwrap().is_empty(), "not expired yet");
    apply(&mut db, 5, tick(10 + 3601));
    let o = db.orphans(10).unwrap();
    assert_eq!(o.len(), 1, "only the uncommitted one: {o:?}");
    assert_eq!(o[0].session, [1; 16]);
    assert!(db.session(&[1; 16]).unwrap().is_none());
    assert!(
        db.session(&[2; 16]).unwrap().is_none(),
        "a committed session's answer is kept only until it expires"
    );
    assert_eq!(db.reserved(B).unwrap(), 0);
}

#[test]
fn a_placed_chunk_whose_last_reference_goes_is_queued_for_its_placement_group() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(&mut db, 1, open_session(1, 100, 10, ROOMY));
    apply(&mut db, 2, commit(1, "k", 100, 11));
    let id = chunks(1, 1, 100)[0].id;
    apply(
        &mut db,
        3,
        RaftRequest::Delete {
            bucket: B.into(),
            key: "k".into(),
            at: 20,
            if_match: None,
        },
    );
    assert!(
        db.deletes(None, 10).unwrap().is_empty(),
        "a tombstone keeps it"
    );
    apply(
        &mut db,
        4,
        RaftRequest::Retention {
            at: 100,
            uploads_before: 0,
            cold_before: 0,
            purge: vec![(B.into(), 50)],
        },
    );
    let d = db.deletes(None, 10).unwrap();
    assert_eq!(d.len(), 1);
    assert_eq!((d[0].pg, d[0].chunk, d[0].at), (pg_of(&id), id, 100));
    assert!(matches!(db.chunk(&id), Read::Absent));
    let p = db.purges_after(0, 10).unwrap();
    assert_eq!(p.len(), 1, "the purge is logged for the off-site copy");
    assert_eq!((p[0].key.as_str(), p[0].version), ("k", 2));
}

#[test]
fn a_copy_of_a_placed_object_shares_its_chunks_and_needs_no_receipts() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(&mut db, 1, open_session(1, 100, 10, ROOMY));
    apply(&mut db, 2, commit(1, "a", 100, 11));
    let src = db.object(B, "a", false).unwrap().unwrap();
    let copy = RaftRequest::Put {
        bucket: B.into(),
        key: "b".into(),
        meta: ObjectMeta {
            created_at: 12,
            ..src.clone()
        },
        if_match: None,
        if_none_match_any: false,
        quota: ROOMY,
    };
    assert!(matches!(
        apply(&mut db, 3, copy),
        RaftResponse::Written { .. }
    ));
    let purge_all = RaftRequest::BucketPurge {
        bucket: B.into(),
        at: 30,
    };
    apply(&mut db, 4, purge_all);
    assert_eq!(db.deletes(None, 10).unwrap().len(), 1, "one chunk, once");
}

/// TESTREVIEW27 (new, db_placed_tests:298): the source of a copy is deleted and purged while the
/// copy still references the shared chunk: the chunk stays out of the GC's queue and readable;
/// only the purge of the copy queues it, once.
#[test]
fn purging_the_source_of_a_copy_leaves_the_shared_chunk_out_of_the_gc_queue() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(&mut db, 1, open_session(1, 100, 10, ROOMY));
    apply(&mut db, 2, commit(1, "a", 100, 11));
    let src = db.object(B, "a", false).unwrap().unwrap();
    let id = src.chunks[0].id;
    let copy = RaftRequest::Put {
        bucket: B.into(),
        key: "b".into(),
        meta: ObjectMeta {
            created_at: 12,
            ..src.clone()
        },
        if_match: None,
        if_none_match_any: false,
        quota: ROOMY,
    };
    assert!(matches!(
        apply(&mut db, 3, copy),
        RaftResponse::Written { .. }
    ));
    let delete = |key: &str, at: i64| RaftRequest::Delete {
        bucket: B.into(),
        key: key.into(),
        at,
        if_match: None,
    };
    let purge = |at: i64, before: i64| RaftRequest::Retention {
        at,
        uploads_before: 0,
        cold_before: 0,
        purge: vec![(B.into(), before)],
    };
    assert_eq!(
        apply(&mut db, 4, delete("a", 20)),
        RaftResponse::Deleted { existed: true }
    );
    apply(&mut db, 5, purge(100, 50));
    assert!(
        db.versions(B, "a").unwrap().is_empty(),
        "the source is purged"
    );
    assert!(
        db.deletes(None, 10).unwrap().is_empty(),
        "the copy still references the chunk"
    );
    assert_eq!(
        db.chunk(&id),
        azlin_proto::outcome::Read::Found(src.chunks[0].clone())
    );
    assert_eq!(
        db.object(B, "b", false).unwrap().expect("the copy").chunks,
        src.chunks
    );
    // the copy goes too: now the chunk is queued, once
    apply(&mut db, 6, delete("b", 110));
    apply(&mut db, 7, purge(200, 150));
    let d = db.deletes(None, 10).unwrap();
    assert_eq!(d.len(), 1, "{d:?}");
    assert_eq!((d[0].pg, d[0].chunk), (pg_of(&id), id));
    assert!(matches!(db.chunk(&id), azlin_proto::outcome::Read::Absent));
}

#[test]
fn a_put_of_a_placed_chunk_that_no_commit_proved_is_refused() {
    let mut db = MetaDb::open_memory().unwrap();
    let put = RaftRequest::Put {
        bucket: B.into(),
        key: "k".into(),
        meta: ObjectMeta {
            size: azlin_proto::units::ByteSize::new(100),
            etag: "e".into(),
            chunks: chunks(1, 1, 100),
            ..Default::default()
        },
        if_match: None,
        if_none_match_any: false,
        quota: ROOMY,
    };
    assert!(matches!(apply(&mut db, 1, put), RaftResponse::Error(_)));
    assert!(db.object(B, "k", false).unwrap().is_none());
}

#[test]
fn a_chunk_saved_with_a_position_missing_is_recorded_for_the_repair() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(&mut db, 1, open_session(1, 100, 10, ROOMY));
    let id = chunks(1, 1, 100)[0].id;
    let mut req = commit(1, "k", 100, 11);
    if let RaftRequest::Commit { proof, .. } = &mut req {
        proof.missing = vec![(id, 0b10_0000)];
    }
    apply(&mut db, 2, req);
    let d = db.degraded(None, 10).unwrap();
    assert_eq!(d.len(), 1);
    assert_eq!(
        (d[0].pg, d[0].chunk, d[0].missing),
        (pg_of(&id), id, 0b10_0000)
    );
}

#[test]
fn a_placed_part_commits_with_its_own_session_and_completes_like_any_part() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(
        &mut db,
        1,
        RaftRequest::MultipartCreate {
            bucket: B.into(),
            key: "big".into(),
            upload_id: "u1".into(),
            content_type: None,
            user_meta: vec![],
            at: 10,
        },
    );
    apply(&mut db, 2, open_session(1, 100, 10, ROOMY));
    let part = RaftRequest::PartCommit {
        bucket: B.into(),
        upload_id: "u1".into(),
        part: PartMeta {
            number: 1,
            size: azlin_proto::units::ByteSize::new(100),
            etag: "00112233445566778899aabbccddeeff".into(),
            chunks: chunks(1, 1, 100),
            at: 11,
        },
        quota: ROOMY,
        proof: proof(1),
    };
    assert!(matches!(
        apply(&mut db, 3, part),
        RaftResponse::Written { .. }
    ));
    assert_eq!(db.reserved(B).unwrap(), 0);
    let done = RaftRequest::MultipartComplete {
        bucket: B.into(),
        key: "big".into(),
        upload_id: "u1".into(),
        parts: vec![(1, "00112233445566778899aabbccddeeff".into())],
        at: 12,
        if_match: None,
        if_none_match_any: false,
        quota: ROOMY,
    };
    assert!(matches!(
        apply(&mut db, 4, done),
        RaftResponse::Written { .. }
    ));
    let m = db.object(B, "big", false).unwrap().unwrap();
    assert_eq!(m.chunks, chunks(1, 1, 100));
}

#[test]
fn the_versions_after_a_cursor_come_in_log_order_for_the_off_site_copy() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(&mut db, 1, open_session(1, 100, 10, ROOMY));
    apply(&mut db, 2, commit(1, "b", 100, 11));
    apply(&mut db, 3, open_session(2, 100, 10, ROOMY));
    apply(&mut db, 4, commit(2, "a", 100, 12));
    let all = db.versions_after(None, 10).unwrap();
    let keys: Vec<(u64, &str)> = all.iter().map(|v| (v.version, v.key.as_str())).collect();
    assert_eq!(keys, vec![(2, "b"), (4, "a")]);
    let after = db.versions_after(Some(&all[0].cursor()), 10).unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].key, "a");
}

#[test]
fn a_meta_db_from_before_placed_chunks_gains_their_columns_when_it_opens() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("meta.db");
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch(
            "create table chunks(id blob primary key, len integer not null, piece_len integer not null,
              rot integer not null, pieces blob not null, refs integer not null);",
        )
        .unwrap();
    }
    let mut db = MetaDb::open(&path).unwrap();
    apply(&mut db, 1, open_session(1, 100, 10, ROOMY));
    assert!(matches!(
        apply(&mut db, 2, commit(1, "k", 100, 11)),
        RaftResponse::Written { .. }
    ));
    let m = db.object(B, "k", false).unwrap().unwrap();
    assert_eq!(m.chunks[0].epoch, 7);
}

#[test]
fn a_liveness_report_replaces_what_its_reporter_said_before() {
    use azlin_proto::placement::liveness::{Liveness, Subject};
    let mut db = MetaDb::open_memory().unwrap();
    let down = Liveness::Down {
        since: 50,
        io_errors: true,
    };
    let report =
        |reporter: u32, entries: Vec<(Subject, Liveness)>, at: i64| RaftRequest::Liveness {
            reporter,
            at,
            entries: entries.into_iter().map(LiveFact::from).collect(),
        };
    apply(
        &mut db,
        1,
        report(
            2,
            vec![(Subject::Disk(3), down), (Subject::Disk(4), Liveness::Up)],
            60,
        ),
    );
    apply(
        &mut db,
        2,
        report(
            1,
            vec![(
                Subject::Server(2),
                Liveness::Down {
                    since: 55,
                    io_errors: false,
                },
            )],
            61,
        ),
    );
    let all = db.liveness().required("liveness").unwrap();
    assert!(all.contains(&(Subject::Disk(3), down)));
    assert!(all.contains(&(Subject::Disk(4), Liveness::Up)));
    // server 2 reports again: it is alive, and disk 4 is no longer in its report
    apply(
        &mut db,
        3,
        report(2, vec![(Subject::Disk(3), Liveness::Up)], 70),
    );
    let all = db.liveness().required("liveness").unwrap();
    assert!(all.contains(&(Subject::Disk(3), Liveness::Up)));
    assert!(!all.iter().any(|(s, _)| *s == Subject::Disk(4)));
    assert!(
        !all.iter().any(|(s, _)| *s == Subject::Server(2)),
        "a server that reports is not down"
    );
}

/// The mark says which entry last changed who is away, so that a server can tell whether another one means the same
/// change. RED when a report without a change moves it (no update would ever begin, because each server reports every few
/// minutes), and when a change does not.
#[test]
fn the_mark_moves_with_who_is_away_and_with_nothing_else() {
    let mut db = MetaDb::open_memory().unwrap();
    let mark = |db: &MetaDb| db.away_mark().required("the mark").unwrap();
    let down = |since: i64| Liveness::Down {
        since,
        io_errors: false,
    };
    let mut at = 0;
    let mut said = |db: &mut MetaDb, reporter: u32, entries: Vec<(Subject, Liveness)>| {
        at += 10;
        let report = RaftRequest::Liveness {
            reporter,
            at: 60,
            entries: entries.into_iter().map(LiveFact::from).collect(),
        };
        apply(db, at, report);
        mark(db)
    };
    assert_eq!(mark(&db), AwayMark::NEVER);

    let all_up = vec![(Subject::Disk(3), Liveness::Up)];
    assert_eq!(said(&mut db, 2, all_up.clone()), AwayMark::NEVER);
    // the leader says that server 3 is away, and says it again
    let away = vec![(Subject::Server(3), down(55))];
    assert_eq!(said(&mut db, 1, away.clone()), AwayMark::at(20));
    assert_eq!(said(&mut db, 1, away), AwayMark::at(20));
    assert_eq!(said(&mut db, 2, all_up), AwayMark::at(20));
    // server 3 speaks for itself, so it is back; then it goes down for its update
    assert_eq!(said(&mut db, 3, vec![]), AwayMark::at(50));
    let update = vec![(Subject::Server(3), Liveness::Maintenance { until: 900 })];
    assert_eq!(said(&mut db, 3, update), AwayMark::at(60));
    // one disk comes back in the same entry in which another one goes
    let first = vec![
        (Subject::Disk(3), down(60)),
        (Subject::Disk(4), Liveness::Up),
    ];
    assert_eq!(said(&mut db, 2, first), AwayMark::at(70));
    let other = vec![
        (Subject::Disk(3), Liveness::Up),
        (Subject::Disk(4), down(70)),
    ];
    assert_eq!(said(&mut db, 2, other), AwayMark::at(80));
}

/// R07: a server's drain advice reaches every server through the group. A report replaces
/// what its reporter advised before (an empty one withdraws it) and leaves the other servers'.
#[test]
fn drain_advice_is_kept_per_reporter_and_replaced_by_its_next_report() {
    let mut db = MetaDb::open_memory().unwrap();
    let advice = |reporter: u32, disks: Vec<u32>| RaftRequest::DrainAdvice {
        reporter,
        at: 60,
        disks,
    };
    assert!(db
        .drain_advice()
        .required("drain advice")
        .unwrap()
        .is_empty());
    apply(&mut db, 1, advice(2, vec![4, 7]));
    apply(&mut db, 2, advice(3, vec![9]));
    let all: Vec<u32> = db
        .drain_advice()
        .required("drain advice")
        .unwrap()
        .into_iter()
        .collect();
    assert_eq!(all, [4, 7, 9]);
    apply(&mut db, 3, advice(2, vec![7]));
    let all: Vec<u32> = db
        .drain_advice()
        .required("drain advice")
        .unwrap()
        .into_iter()
        .collect();
    assert_eq!(all, [7, 9], "server 2 no longer advises disk 4");
    apply(&mut db, 4, advice(3, vec![]));
    let all: Vec<u32> = db
        .drain_advice()
        .required("drain advice")
        .unwrap()
        .into_iter()
        .collect();
    assert_eq!(all, [7], "server 3 withdrew its advice");
}

#[test]
fn the_catalog_keeps_each_saved_chunks_shard_hashes_until_the_chunk_goes() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(&mut db, 1, open_session(1, 100, 10, ROOMY));
    let id = chunks(1, 1, 100)[0].id;
    let shards = vec![
        (0u8, 7u32, [0xa0; 32]),
        (1, 8, [0xa1; 32]),
        (2, 9, [0xa2; 32]),
        // shard 0 once more, on another server
        (0, 10, [0xa0; 32]),
    ];
    let mut req = commit(1, "k", 100, 11);
    if let RaftRequest::Commit { proof, .. } = &mut req {
        proof.shards = vec![(id, shards.clone())];
    }
    apply(&mut db, 2, req);
    assert_eq!(db.chunk_shards(&id), Read::Found(shards));
    apply(
        &mut db,
        3,
        RaftRequest::BucketPurge {
            bucket: B.into(),
            at: 20,
        },
    );
    assert_eq!(db.chunk_shards(&id), Read::Absent);
}

/// The PG engine names a lost chunk by its id; the off-site repair finds the object versions
/// that hold it with a bounded scan of the objects, a page at a time, and then fetches the
/// chunk's range of that version from the copy.
#[test]
fn the_versions_holding_a_chunk_are_found_a_page_at_a_time() {
    let mut db = MetaDb::open_memory().unwrap();
    let mut index = 0;
    for sid in 1..=3u8 {
        index += 1;
        apply(&mut db, index, open_session(sid, 100, 10, ROOMY));
        index += 1;
        apply(&mut db, index, commit(sid, &format!("k{sid}"), 100, 11));
    }
    let wanted = [chunks(2, 1, 100)[0].id, [9u8; 16]];
    let (mut found, mut after, mut pages) = (Vec::new(), 0i64, 0);
    loop {
        let (hits, next) = db.versions_holding(&wanted, after, 1).unwrap();
        found.extend(hits);
        pages += 1;
        match next {
            Some(n) => after = n,
            None => break,
        }
    }
    assert!(pages >= 3, "one row a page: {pages}");
    assert_eq!(found.len(), 1, "{found:?}");
    let u = &found[0];
    assert_eq!((u.bucket.as_str(), u.key.as_str(), u.offset), (B, "k2", 0));
    assert_eq!(u.chunk.id, wanted[0]);
}

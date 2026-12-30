//! C06 (ARCH27 RF4 f): the Raft protocol gate versions an entry's encoding (the golden bytes in
//! azlin-proto); this pins what each variant's apply does. Every variant applies to the same
//! starting meta.db, and the BLAKE3 of its answer and of every table after it is pinned in
//! `raft_apply_golden.txt`. A change of a variant's apply then fails here: it must be a new
//! variant under a higher protocol, since replicas of two releases would otherwise apply the
//! same entry differently and diverge.

use azlin_proto::contract4::native::Right;
use azlin_proto::ingest::chunk_id;
use azlin_proto::placement::liveness::{Liveness, Subject};
use azlin_regbase::{KeyEpoch, LeaderTime, MetaGroupId};
use azlin_registry::check::{About, Asker, Whether};
use azlin_registry::dispatch::Command;
use azlin_registry::keys::KeyCmd;
use azlin_registry::rows::{KeyKind, KeyState, RevokeReason};
use azlin_registry::testkit::filler_signer;
use azlin_registry::{Change, KeyEpochRow, RegistryStore};
use openraft::{CommittedLeaderId, LogId};

use super::super::registry::{order, right, SqlRegistry};
use super::super::sm::apply_batch;
use super::*;

const B: &str = "b";
const ROOMY: QuotaCheck = QuotaCheck::Enforce(StoredBytes(u64::MAX));
/// The leader that logs every entry here.
const LEADER: u64 = 1;

fn apply_at(db: &mut MetaDb, index: u64, req: &RaftRequest) -> RaftResponse {
    let tx = db.conn.transaction().unwrap();
    let r = match req {
        // the state machine takes a batch apart, in one transaction
        RaftRequest::Batch { requests } => {
            let entry = LogId::new(CommittedLeaderId::new(1, LEADER), index);
            RaftResponse::Batch(apply_batch(&tx, &entry, requests, &db.checker).unwrap())
        }
        one => MetaDb::apply_logged(&tx, index, Some(LEADER), one, &db.checker).unwrap(),
    };
    tx.commit().unwrap();
    r
}

/// The state that `req` applies to: [`setup`]'s, and for an order of the registry a group with a key.
fn begin(req: &RaftRequest) -> MetaDb {
    let db = setup();
    if let RaftRequest::Registry { .. } = req {
        let key = KeyEpochRow {
            group: MetaGroupId::FIRST,
            kind: KeyKind::Identity,
            epoch: KeyEpoch::FIRST,
            public: filler_signer(1),
            cert: None,
            not_before: LeaderTime::from_secs(10),
            not_after: LeaderTime::from_secs(1_000),
            state: KeyState::Active,
            failure: None,
            sealed: Vec::new(),
        };
        SqlRegistry::new(&db.conn)
            .commit(&[Change::PutKeyEpoch(key)])
            .unwrap();
    }
    db
}

fn loc(seed: u8) -> Locator {
    Locator {
        disk: format!("azlin-data{seed}"),
        volume: 1,
        offset: u64::from(seed) * 4096,
        len: 64,
        blake3: [seed; 32],
    }
}

fn put(key: &str, at: i64) -> RaftRequest {
    RaftRequest::Put {
        bucket: B.into(),
        key: key.into(),
        meta: ObjectMeta {
            size: azlin_proto::units::ByteSize::new(10),
            etag: format!("e-{key}"),
            created_at: at,
            ..Default::default()
        },
        if_match: None,
        if_none_match_any: false,
        quota: ROOMY,
    }
}

fn proof(session: u8) -> Proof {
    Proof {
        session: [session; 16],
        object: 0,
        receipts: Vec::new(),
        missing: Vec::new(),
        shards: Vec::new(),
        checked: true,
    }
}

fn part(number: u32, chunks: Vec<ChunkRef>) -> PartMeta {
    PartMeta {
        number,
        size: azlin_proto::units::ByteSize::new(5),
        etag: azlin_proto::hex(&[number as u8; 16]),
        chunks,
        at: 30,
    }
}

/// The starting state every example applies to: live and deleted versions, a block chunk, an
/// open upload session, an upload with a part, a bucket move's copy and an ended session.
fn setup() -> MetaDb {
    let mut db = MetaDb::open_memory().unwrap();
    apply_at(&mut db, 1, &put("k", 10));
    let mut blk = put("blk", 11);
    if let RaftRequest::Put { meta, .. } = &mut blk {
        meta.chunks = vec![ChunkRef {
            id: [9; 16],
            len: 100,
            piece_len: 64,
            rot: 0,
            pieces: vec![Some(loc(1)), Some(loc(2))],
            blake3: [0; 32],
            epoch: 0,
        }];
    }
    apply_at(&mut db, 2, &blk);
    apply_at(&mut db, 3, &put("old", 12));
    apply_at(
        &mut db,
        4,
        &RaftRequest::Delete {
            bucket: B.into(),
            key: "old".into(),
            at: 20,
            if_match: None,
        },
    );
    apply_at(&mut db, 5, &open(1));
    apply_at(
        &mut db,
        6,
        &RaftRequest::MultipartCreate {
            bucket: B.into(),
            key: "mp".into(),
            upload_id: "u1".into(),
            content_type: None,
            user_meta: Vec::new(),
            at: 25,
        },
    );
    apply_at(
        &mut db,
        7,
        &RaftRequest::PartPut {
            bucket: B.into(),
            upload_id: "u1".into(),
            part: part(1, Vec::new()),
            quota: ROOMY,
        },
    );
    // a bucket move's copy (OD21), which DeleteMoved and PutIfMoved act on
    let mut moved = put("mv", 13);
    if let RaftRequest::Put { meta, .. } = &mut moved {
        meta.user_meta = vec![(azlin_proto::raft::MOVED_META.into(), "1".into())];
    }
    apply_at(&mut db, 8, &moved);
    // an ended session, which GcDone forgets
    apply_at(&mut db, 9, &open(4));
    apply_at(
        &mut db,
        10,
        &RaftRequest::SessionAbort {
            session: [4; 16],
            at: 27,
        },
    );
    db
}

fn open(session: u8) -> RaftRequest {
    RaftRequest::SessionOpen {
        bucket: B.into(),
        session: [session; 16],
        nonce: [session; 32],
        reserved: 100,
        chunk_limit: 2,
        ttl_secs: 3600,
        at: 26,
        quota: ROOMY,
        replaces: None,
    }
}

/// Which variant `r` is: no `_` arm, so a new variant does not compile until it is listed here
/// and given an example below.
fn variant_index(r: &RaftRequest) -> usize {
    match r {
        RaftRequest::Put { .. } => 0,
        RaftRequest::Delete { .. } => 1,
        RaftRequest::MultipartCreate { .. } => 2,
        RaftRequest::PartPut { .. } => 3,
        RaftRequest::MultipartComplete { .. } => 4,
        RaftRequest::MultipartAbort { .. } => 5,
        RaftRequest::PieceRelocated { .. } => 6,
        RaftRequest::BucketPurge { .. } => 7,
        RaftRequest::Restore { .. } => 8,
        RaftRequest::Retention { .. } => 9,
        RaftRequest::ColdMoved { .. } => 10,
        RaftRequest::Noop => 11,
        RaftRequest::SessionOpen { .. } => 12,
        RaftRequest::SessionAbort { .. } => 13,
        RaftRequest::Commit { .. } => 14,
        RaftRequest::PartCommit { .. } => 15,
        RaftRequest::Liveness { .. } => 16,
        RaftRequest::FoundGroup { .. } => 17,
        RaftRequest::Charged { .. } => 18,
        RaftRequest::GcDone { .. } => 19,
        RaftRequest::DrainAdvice { .. } => 20,
        RaftRequest::DeleteMoved { .. } => 21,
        RaftRequest::PutIfMoved { .. } => 22,
        RaftRequest::Proposed { .. } => 23,
        RaftRequest::PurgeBucketPage { .. } => 24,
        RaftRequest::RetentionPage { .. } => 25,
        RaftRequest::RestorePage { .. } => 26,
        RaftRequest::PutIfAbsent { .. } => 27,
        RaftRequest::PieceMissing { .. } => 28,
        RaftRequest::Batch { .. } => 29,
        RaftRequest::Registry { .. } => 30,
        RaftRequest::Asked { .. } => 31,
    }
}

/// One example of every variant, each doing real work on [`setup`]'s state.
fn examples() -> Vec<(&'static str, RaftRequest)> {
    let placed = |i: u32| ChunkRef::placed(chunk_id(&[1; 32], 0, i), 10, [i as u8; 32], 7);
    let mut absent = put("fresh", 40);
    if let RaftRequest::Put {
        if_none_match_any, ..
    } = &mut absent
    {
        *if_none_match_any = true;
    }
    vec![
        ("put", put("new", 40)),
        (
            "delete",
            RaftRequest::Delete {
                bucket: B.into(),
                key: "k".into(),
                at: 40,
                if_match: None,
            },
        ),
        (
            "multipart_create",
            RaftRequest::MultipartCreate {
                bucket: B.into(),
                key: "mp2".into(),
                upload_id: "u2".into(),
                content_type: Some("text/plain".into()),
                user_meta: vec![("a".into(), "b".into())],
                at: 40,
            },
        ),
        (
            "part_put",
            RaftRequest::PartPut {
                bucket: B.into(),
                upload_id: "u1".into(),
                part: part(2, Vec::new()),
                quota: ROOMY,
            },
        ),
        (
            "multipart_complete",
            RaftRequest::MultipartComplete {
                bucket: B.into(),
                key: "mp".into(),
                upload_id: "u1".into(),
                parts: vec![(1, azlin_proto::hex(&[1u8; 16]))],
                at: 40,
                if_match: None,
                if_none_match_any: false,
                quota: ROOMY,
            },
        ),
        (
            "multipart_abort",
            RaftRequest::MultipartAbort {
                bucket: B.into(),
                upload_id: "u1".into(),
                at: 40,
            },
        ),
        (
            "piece_relocated",
            RaftRequest::PieceRelocated {
                chunk_id: [9; 16],
                slot: 0,
                locator: Some(loc(3)),
            },
        ),
        (
            "bucket_purge",
            RaftRequest::BucketPurge {
                bucket: B.into(),
                at: 40,
            },
        ),
        (
            "restore",
            RaftRequest::Restore {
                bucket: B.into(),
                prefix: String::new(),
                as_of: 15,
                at: 40,
            },
        ),
        (
            "retention",
            RaftRequest::Retention {
                at: 10_000_000,
                uploads_before: 10_000,
                cold_before: 10_000,
                purge: vec![(B.into(), 10_000)],
            },
        ),
        (
            "cold_moved",
            RaftRequest::ColdMoved {
                slot: 1,
                moves: vec![([9; 16], loc(4))],
            },
        ),
        ("noop", RaftRequest::Noop),
        ("session_open", open(2)),
        (
            "session_abort",
            RaftRequest::SessionAbort {
                session: [1; 16],
                at: 40,
            },
        ),
        (
            "commit",
            RaftRequest::Commit {
                bucket: B.into(),
                key: "placed".into(),
                meta: ObjectMeta {
                    size: azlin_proto::units::ByteSize::new(20),
                    etag: "ep".into(),
                    created_at: 40,
                    chunks: vec![placed(0), placed(1)],
                    ..Default::default()
                },
                if_match: None,
                if_none_match_any: false,
                quota: ROOMY,
                proof: proof(1),
            },
        ),
        (
            "part_commit",
            RaftRequest::PartCommit {
                bucket: B.into(),
                upload_id: "u1".into(),
                part: part(3, vec![placed(0)]),
                quota: ROOMY,
                proof: proof(1),
            },
        ),
        (
            "liveness",
            RaftRequest::Liveness {
                reporter: 1,
                at: 40,
                entries: vec![LiveFact::from((
                    Subject::Disk(4),
                    Liveness::Down {
                        since: 30,
                        io_errors: true,
                    },
                ))],
            },
        ),
        ("found_group", RaftRequest::FoundGroup { id: "g-1".into() }),
        (
            "charged",
            RaftRequest::Charged {
                share: "s1".into(),
                cap_bytes: 1 << 30,
                inner: Box::new(put("shared/x", 40)),
            },
        ),
        ("gc_done", RaftRequest::GcDone { before: 50 }),
        (
            "drain_advice",
            RaftRequest::DrainAdvice {
                reporter: 1,
                at: 40,
                disks: vec![4, 7],
            },
        ),
        (
            "delete_moved",
            RaftRequest::DeleteMoved {
                bucket: B.into(),
                key: "mv".into(),
                at: 40,
            },
        ),
        (
            "put_if_moved",
            RaftRequest::PutIfMoved {
                inner: Box::new(put("mv", 40)),
            },
        ),
        (
            "proposed",
            RaftRequest::Proposed {
                id: [7; 16],
                from: LEADER,
                at: 40,
                inner: Box::new(RaftRequest::Delete {
                    bucket: B.into(),
                    key: "k".into(),
                    at: 40,
                    if_match: None,
                }),
            },
        ),
        (
            "purge_bucket_page",
            RaftRequest::PurgeBucketPage {
                bucket: B.into(),
                at: 40,
                limit: 2,
            },
        ),
        (
            "retention_page",
            RaftRequest::RetentionPage {
                at: 10_000_000,
                uploads_before: 10_000,
                cold_before: 10_000,
                purge: vec![(B.into(), 10_000)],
                limit: 2,
            },
        ),
        (
            "restore_page",
            RaftRequest::RestorePage {
                bucket: B.into(),
                prefix: String::new(),
                as_of: 15,
                at: 40,
                after: None,
                limit: 1,
            },
        ),
        (
            "put_if_absent",
            RaftRequest::PutIfAbsent {
                inner: Box::new(absent),
            },
        ),
        (
            "piece_missing",
            RaftRequest::PieceMissing {
                chunk_id: [9; 16],
                slot: 0,
                k: 1,
            },
        ),
        (
            "batch",
            RaftRequest::Batch {
                requests: vec![
                    put("one of two", 40),
                    RaftRequest::Delete {
                        bucket: B.into(),
                        key: "k".into(),
                        at: 41,
                        if_match: None,
                    },
                ],
            },
        ),
        ("registry", key_revoked()),
        ("asked", right::asked(&anybody(), put("asked", 40))),
    ]
}

/// The identity key of the group is stolen.
fn key_revoked() -> RaftRequest {
    let order = Command::GroupKey(KeyCmd::Revoke {
        kind: KeyKind::Identity,
        epoch: KeyEpoch::FIRST,
        reason: RevokeReason::Operator,
    });
    let mut request = order::request(&order);
    if let RaftRequest::Registry { at, .. } = &mut request {
        *at = 40;
    }
    request
}

/// A question that everybody may ask.
fn anybody() -> Whether {
    Whether {
        asker: Asker::Stranger,
        right: Right::Anybody,
        about: About::Account,
    }
}

/// The tables that are not state of the log but counters derived from it: `bucket_retained` is
/// kept by the apply from `objects` and rebuilt at every open, no replica compares it with
/// another's, and the pinned digests are of what the log decides (REVIEW28 B1-7).
const DERIVED_TABLES: &str = "'bucket_retained'";

/// BLAKE3 of `resp` and of every table of `db` but the derived ones ([`DERIVED_TABLES`]), each
/// table's rows in a fixed order.
fn digest(db: &MetaDb, resp: &RaftResponse) -> String {
    let mut h = blake3::Hasher::new();
    h.update(&postcard::to_allocvec(resp).unwrap());
    let tables: Vec<String> = db
        .conn
        .prepare(&format!(
            "select name from sqlite_master where type = 'table' and name not in ({DERIVED_TABLES}) order by name"
        ))
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    for t in tables {
        let mut st = db.conn.prepare(&format!("select * from {t}")).unwrap();
        let n = st.column_count();
        let mut rows: Vec<String> = st
            .query_map([], |r| {
                let vals = (0..n)
                    .map(|i| r.get::<_, rusqlite::types::Value>(i))
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(format!("{vals:?}"))
            })
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        rows.sort();
        // a table that the registry or the feed got later says nothing about an entry that does not touch it
        let came_later = t.starts_with("reg_") || t.starts_with("feed");
        if rows.is_empty() && came_later {
            continue;
        }
        h.update(t.as_bytes());
        for r in rows {
            h.update(r.as_bytes());
            h.update(b"\n");
        }
    }
    h.finalize().to_hex().to_string()
}

/// C06: every variant's apply to the starting state gives its pinned digest. A changed one names
/// the variant whose apply changed meaning, and is never rewritten. A missing line (a new
/// variant) is computed here: the test prints it, and `UPDATE_PINS=1` appends it (ARCH27 RF12:
/// the lines were to be pasted by hand from the first run's output).
#[test]
fn rf12_pin_c06_every_raft_entry_variant_applies_as_its_pinned_digest() {
    // UPDATE_PINS where CI runs fails here, whether or not the pin holds
    let updating = azlin_proto::pins::updating();
    let examples = examples();
    let mut seen: Vec<usize> = examples.iter().map(|(_, r)| variant_index(r)).collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(
        seen,
        (0..=31).collect::<Vec<_>>(),
        "one example of every variant"
    );
    let golden: Vec<(String, String)> = include_str!("raft_apply_golden.txt")
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| {
            let mut f = l.split_whitespace();
            (f.next().unwrap().to_string(), f.next().unwrap().to_string())
        })
        .collect();
    let mut changed = Vec::new();
    let mut missing = Vec::new();
    for (name, req) in &examples {
        let mut db = begin(req);
        let resp = apply_at(&mut db, 100, req);
        let got = digest(&db, &resp);
        match golden.iter().find(|(n, _)| n == name) {
            Some((_, want)) if *want == got => {}
            Some((_, want)) => changed.push(format!("{name}: {want} -> {got} ({resp:?})")),
            None => missing.push(format!("{name} {got}")),
        }
    }
    assert!(
        changed.is_empty(),
        "C06: these variants apply differently now (a changed apply is a new variant with a \
         higher protocol):\n{}",
        changed.join("\n")
    );
    if !missing.is_empty() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/s3d/meta/raft_apply_golden.txt");
        assert!(
            updating,
            "C06: these variants have no line in meta/raft_apply_golden.txt; the lines, computed here (regenerate: {}):\n{}",
            azlin_proto::pins::REGENERATE,
            missing.join("\n")
        );
        let mut text = std::fs::read_to_string(&path).unwrap();
        if !text.ends_with('\n') {
            text.push('\n');
        }
        for l in &missing {
            text.push_str(l);
            text.push('\n');
        }
        azlin_proto::pins::file(&path, &text);
        return;
    }
    assert_eq!(golden.len(), examples.len(), "one line per variant");
}

/// Every example does real work on [`setup`]'s state: none but Noop leaves the state and the
/// answer as Noop does (TESTREVIEW27 report 5: DeleteMoved, PutIfMoved and GcDone were pinned
/// on a refusal or on nothing to do, so their apply was not pinned at all).
#[test]
fn c06_every_example_but_noop_does_real_work() {
    for (name, req) in examples() {
        if matches!(req, RaftRequest::Noop) {
            continue;
        }
        let noop = {
            let mut db = begin(&req);
            let r = apply_at(&mut db, 100, &RaftRequest::Noop);
            digest(&db, &r)
        };
        let mut db = begin(&req);
        let r = apply_at(&mut db, 100, &req);
        assert_ne!(digest(&db, &r), noop, "{name} ({r:?}) does nothing");
        assert!(
            !matches!(
                r,
                RaftResponse::Error(_)
                    | RaftResponse::PreconditionFailed
                    | RaftResponse::QuotaExceeded
                    | RaftResponse::NotFound
                    | RaftResponse::NoSuchUpload
                    | RaftResponse::InvalidPart
                    | RaftResponse::EntityTooSmall
                    | RaftResponse::NoSuchSession
                    | RaftResponse::RightGone
            ),
            "{name}: a refusal ({r:?}) pinned as its example"
        );
    }
}

/// The digest is a function of the state: the same apply gives the same digest twice, and a
/// different state another (so the pin can fail).
#[test]
fn c06_the_apply_digest_tells_states_apart() {
    let (mut a, mut b) = (setup(), setup());
    let ra = apply_at(&mut a, 100, &put("x", 40));
    let rb = apply_at(&mut b, 100, &put("x", 40));
    assert_eq!(digest(&a, &ra), digest(&b, &rb));
    let rc = apply_at(&mut b, 101, &put("y", 40));
    assert_ne!(digest(&a, &ra), digest(&b, &rc));
}

/// Every table but the bookkeeping of the applied entries (the leader time in `sm_meta`, the
/// request ids' answers), each table's rows sorted: what a refused entry leaves alone.
fn tables(db: &MetaDb) -> Vec<String> {
    let names: Vec<String> = db
        .conn
        .prepare("select name from sqlite_master where type = 'table' and name not in ('sm_meta', 'requests') order by name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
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

/// What a refused example leaves of [`setup`]'s state.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Leaves {
    /// Nothing changes.
    Unchanged,
    /// Session 1 ends (its chunk ids go to the GC) and nothing else changes in objects.
    SessionEnded,
}

/// TESTREVIEW27 (report 5, C06): the pinned digests had one example per variant, from one
/// starting state, each on its happy path, and the digests pin whatever apply did when they were
/// generated. Each variant's refusing branches, applied to [`setup`]'s state (after an entry that
/// sets it up, where one is needed): the answer is the one the spec gives (S3's precondition,
/// quota and part errors, the session and authority rules of RF4, ST-34, K2's request ids),
/// written here by hand, and a refusal changes nothing it should not.
#[test]
fn c06_each_variant_s_refusing_branch_answers_as_the_spec_says() {
    let placed =
        |nonce: u8, i: u32| ChunkRef::placed(chunk_id(&[nonce; 32], 0, i), 10, [i as u8; 32], 7);
    let tight = QuotaCheck::Enforce(StoredBytes(5));
    fn with(mut r: RaftRequest, f: impl Fn(&mut RaftRequest)) -> RaftRequest {
        f(&mut r);
        r
    }
    let commit = |chunks: Vec<ChunkRef>, quota: QuotaCheck, proof: Proof| RaftRequest::Commit {
        bucket: B.into(),
        key: "placed".into(),
        meta: ObjectMeta {
            size: azlin_proto::units::ByteSize::new(20),
            etag: "ep".into(),
            created_at: 40,
            chunks,
            ..Default::default()
        },
        if_match: None,
        if_none_match_any: false,
        quota,
        proof,
    };
    let unchecked = Proof {
        checked: false,
        ..proof(1)
    };
    let complete =
        |upload: &str, etag: [u8; 16], quota: QuotaCheck| RaftRequest::MultipartComplete {
            bucket: B.into(),
            key: "mp".into(),
            upload_id: upload.into(),
            parts: vec![(1, azlin_proto::hex(&etag))],
            at: 40,
            if_match: None,
            if_none_match_any: false,
            quota,
        };
    let proposed = |id: u8, from: u64, inner: RaftRequest| RaftRequest::Proposed {
        id: [id; 16],
        from,
        at: 40,
        inner: Box::new(inner),
    };
    let delete = |key: &str| RaftRequest::Delete {
        bucket: B.into(),
        key: key.into(),
        at: 40,
        if_match: None,
    };
    let retention = RaftRequest::Retention {
        at: 10_000_000,
        uploads_before: 10_000,
        cold_before: 10_000,
        purge: vec![(B.into(), 10_000)],
    };
    let error = |m: &str| RaftResponse::Error(m.to_string());
    use Leaves::*;
    let cases: Vec<(&str, Option<RaftRequest>, RaftRequest, RaftResponse, Leaves)> = vec![
        (
            "put: If-Match of another ETag",
            None,
            with(put("k", 40), |r| {
                if let RaftRequest::Put { if_match, .. } = r {
                    *if_match = Some("\"other\"".into());
                }
            }),
            RaftResponse::PreconditionFailed,
            Unchanged,
        ),
        (
            "put: If-None-Match: * over a live key",
            None,
            with(put("k", 40), |r| {
                if let RaftRequest::Put {
                    if_none_match_any, ..
                } = r
                {
                    *if_none_match_any = true;
                }
            }),
            RaftResponse::PreconditionFailed,
            Unchanged,
        ),
        (
            "put: past the quota",
            None,
            with(put("new", 40), |r| {
                if let RaftRequest::Put { quota, .. } = r {
                    *quota = tight;
                }
            }),
            RaftResponse::QuotaExceeded,
            Unchanged,
        ),
        (
            "put: a placed chunk no commit brought in",
            None,
            with(put("new", 40), |r| {
                if let RaftRequest::Put { meta, .. } = r {
                    meta.chunks = vec![placed(1, 0)];
                }
            }),
            RaftResponse::Error(format!(
                "placed chunk {} was never committed",
                azlin_proto::hex(&placed(1, 0).id)
            )),
            Unchanged,
        ),
        (
            "delete: If-Match of another ETag",
            None,
            with(delete("k"), |r| {
                if let RaftRequest::Delete { if_match, .. } = r {
                    *if_match = Some("\"other\"".into());
                }
            }),
            RaftResponse::PreconditionFailed,
            Unchanged,
        ),
        (
            "part_put: no such upload",
            None,
            RaftRequest::PartPut {
                bucket: B.into(),
                upload_id: "u9".into(),
                part: part(2, Vec::new()),
                quota: ROOMY,
            },
            RaftResponse::NoSuchUpload,
            Unchanged,
        ),
        (
            "multipart_complete: a part's ETag that is not the part's",
            None,
            complete("u1", [2; 16], ROOMY),
            RaftResponse::InvalidPart,
            Unchanged,
        ),
        (
            "multipart_complete: no such upload",
            None,
            complete("u9", [1; 16], ROOMY),
            RaftResponse::NoSuchUpload,
            Unchanged,
        ),
        (
            "multipart_complete: past the quota",
            None,
            complete("u1", [1; 16], tight),
            RaftResponse::QuotaExceeded,
            Unchanged,
        ),
        (
            "multipart_abort: no such upload",
            None,
            RaftRequest::MultipartAbort {
                bucket: B.into(),
                upload_id: "u9".into(),
                at: 40,
            },
            RaftResponse::NoSuchUpload,
            Unchanged,
        ),
        (
            "session_open: an open session's id under another nonce",
            None,
            with(open(1), |r| {
                if let RaftRequest::SessionOpen { nonce, .. } = r {
                    *nonce = [9; 32];
                }
            }),
            error("the session exists already"),
            Unchanged,
        ),
        (
            "session_abort: no such session",
            None,
            RaftRequest::SessionAbort {
                session: [5; 16],
                at: 40,
            },
            RaftResponse::NoSuchSession,
            Unchanged,
        ),
        (
            "commit: receipts the leader did not check",
            None,
            commit(vec![placed(1, 0)], ROOMY, unchecked.clone()),
            error("a placed commit whose receipts the leader did not check"),
            Unchanged,
        ),
        (
            "commit: no such session",
            None,
            commit(vec![placed(5, 0)], ROOMY, proof(5)),
            RaftResponse::NoSuchSession,
            Unchanged,
        ),
        (
            "commit: chunk ids from another nonce",
            None,
            commit(vec![placed(2, 0)], ROOMY, proof(1)),
            error("the chunk ids do not come from the session"),
            SessionEnded,
        ),
        (
            "commit: past the quota",
            None,
            commit(vec![placed(1, 0)], tight, proof(1)),
            RaftResponse::QuotaExceeded,
            SessionEnded,
        ),
        (
            "part_commit: receipts the leader did not check",
            None,
            RaftRequest::PartCommit {
                bucket: B.into(),
                upload_id: "u1".into(),
                part: part(3, vec![placed(1, 0)]),
                quota: ROOMY,
                proof: unchecked.clone(),
            },
            error("a placed commit whose receipts the leader did not check"),
            Unchanged,
        ),
        (
            "charged: not a write",
            None,
            RaftRequest::Charged {
                share: "s1".into(),
                cap_bytes: 1 << 30,
                inner: Box::new(RaftRequest::Noop),
            },
            error("only a write is charged to a share"),
            Unchanged,
        ),
        (
            "charged: past the share's cap",
            None,
            RaftRequest::Charged {
                share: "s1".into(),
                cap_bytes: 5,
                inner: Box::new(put("shared/x", 40)),
            },
            RaftResponse::QuotaExceeded,
            Unchanged,
        ),
        (
            "delete_moved: a key that is no mover's copy",
            None,
            RaftRequest::DeleteMoved {
                bucket: B.into(),
                key: "k".into(),
                at: 40,
            },
            RaftResponse::PreconditionFailed,
            Unchanged,
        ),
        (
            "put_if_moved: over a key that is no mover's copy",
            None,
            RaftRequest::PutIfMoved {
                inner: Box::new(put("k", 40)),
            },
            RaftResponse::PreconditionFailed,
            Unchanged,
        ),
        (
            "put_if_moved: not a write of one key",
            None,
            RaftRequest::PutIfMoved {
                inner: Box::new(RaftRequest::Noop),
            },
            error("PutIfMoved carries a write of one key"),
            Unchanged,
        ),
        (
            "put_if_absent: over a deleted version (ST-34)",
            None,
            RaftRequest::PutIfAbsent {
                inner: Box::new(put("old", 40)),
            },
            RaftResponse::PreconditionFailed,
            Unchanged,
        ),
        (
            "put_if_absent: not a write of one key",
            None,
            RaftRequest::PutIfAbsent {
                inner: Box::new(RaftRequest::Noop),
            },
            error("PutIfAbsent carries a write of one key"),
            Unchanged,
        ),
        (
            "proposed: another entry under a request id already answered (K2)",
            Some(proposed(7, LEADER, delete("k"))),
            proposed(7, LEADER, delete("blk")),
            RaftResponse::Error(format!(
                "request id {} answered another entry: this one is not applied",
                azlin_proto::hex(&[7u8; 16])
            )),
            Unchanged,
        ),
        (
            "proposed: a leader's entry from another server (RF4)",
            None,
            proposed(6, 2, retention.clone()),
            error("Retention from n2: only the leader's own (n1) is applied"),
            Unchanged,
        ),
        (
            "proposed: a report about another server (RF4)",
            None,
            proposed(
                6,
                2,
                RaftRequest::DrainAdvice {
                    reporter: 1,
                    at: 40,
                    disks: vec![4],
                },
            ),
            error("DrainAdvice about n1 from n2: a server reports only for itself"),
            Unchanged,
        ),
        (
            "proposed: an abort of another server's session (RF4)",
            Some(proposed(8, LEADER, open(3))),
            proposed(
                9,
                2,
                RaftRequest::SessionAbort {
                    session: [3; 16],
                    at: 40,
                },
            ),
            RaftResponse::Error(format!(
                "SessionAbort of session {} from n2: the session is n1's",
                azlin_proto::hex(&[3u8; 16])
            )),
            Unchanged,
        ),
        (
            "proposed: a proposed entry inside a charged one",
            None,
            RaftRequest::Charged {
                share: "s1".into(),
                cap_bytes: 1 << 30,
                inner: Box::new(proposed(5, LEADER, put("new", 40))),
            },
            error("only a write is charged to a share"),
            Unchanged,
        ),
    ];
    let session_open = |db: &MetaDb| -> bool {
        db.conn
            .query_row(
                "select count(*) from sessions where id = ?1",
                [&[1u8; 16][..]],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
            == 1
    };
    let objects = |db: &MetaDb| -> Vec<String> {
        tables(db)
            .into_iter()
            .filter(|r| r.starts_with("objects: "))
            .collect()
    };
    for (what, before, req, want, leaves) in cases {
        let mut db = setup();
        if let Some(pre) = &before {
            let r = apply_at(&mut db, 99, pre);
            assert!(!matches!(r, RaftResponse::Error(_)), "{what}: {r:?}");
        }
        let was = tables(&db);
        let was_objects = objects(&db);
        let got = apply_at(&mut db, 100, &req);
        assert_eq!(got, want, "{what}");
        match leaves {
            Unchanged => assert_eq!(tables(&db), was, "{what}: a refusal changed the state"),
            SessionEnded => {
                assert!(!session_open(&db), "{what}: the session is still open");
                assert_eq!(objects(&db), was_objects, "{what}: an object changed");
            }
        }
    }
}

/// One answer of `db` as text: a query that gives one value (an aggregate, so one row), `-` when
/// it is NULL.
fn text(db: &MetaDb, sql: &str) -> String {
    db.conn
        .query_row(sql, [], |r| r.get::<_, Option<String>>(0))
        .unwrap()
        .unwrap_or_else(|| "-".into())
}

/// `bucket b`'s object rows as `key:created:deleted`, in key and version order (`-`: live).
const OBJECTS_OF_B: &str = "select group_concat(key || ':' || created_at || ':' || coalesce(deleted_at, '-'), ',') from (select key, created_at, deleted_at from objects where bucket = 'b' order by key, version)";
/// What the bucket stores, `bytes/objects`.
const USAGE_OF_B: &str = "select bytes || '/' || objects from bucket_usage where bucket = 'b'";

/// REVIEW28 B5-TS2: the pinned digests apply every variant to ONE starting state ([`setup`]), so a
/// change in a branch that state does not reach passed them: `restore` runs on keys all created
/// before `as_of`, a key created after it (undone), a page that starts `after` a key,
/// `SessionOpen.replaces`, a `Put` over a version a share wrote, `PieceRelocated` with no
/// locator. Each of these starts from [`setup`] plus what it needs and says what the apply does,
/// written from the spec by hand (not a digest of whatever the code did): the answer and the rows
/// it leaves. The restore of a key deleted before `as_of` pins the decision Q7 of ARCH28 section 5
/// (REVIEW28 B5-6): a restore gives back each key's LATEST VERSION at `as_of`, a deleted one
/// included, and today's apply path stays as it is; the other reading, the key's STATE at
/// `as_of`, is a new variant under a new protocol (a replica of the old release would apply the
/// same entry differently and diverge), and when someone makes it, this case is the one that
/// fails first. (RED not run: it passes on the code it was written from, and fails on a change
/// of any of these branches.)
#[test]
fn b5_ts2_the_branches_the_starting_state_does_not_reach_apply_as_the_spec_says() {
    type Answer = fn(&RaftResponse) -> bool;
    struct Case {
        what: &'static str,
        /// Entries applied after [`setup`] and before the request, at the log indexes 90 and up.
        before: Vec<RaftRequest>,
        req: RaftRequest,
        answer: Answer,
        /// A query that gives one text, and the text it must give after the request.
        rows: Vec<(&'static str, &'static str)>,
    }
    let session_reserved = |id: &str| -> &'static str {
        // the three sessions of the cases below, by the byte their id repeats
        match id {
            "02" => "select cast(reserved as text) from sessions where id = x'02020202020202020202020202020202'",
            _ => "select cast(reserved as text) from sessions where id = x'03030303030303030303030303030303'",
        }
    };
    let open_with = |id: u8, replaces: Option<&str>| RaftRequest::SessionOpen {
        bucket: B.into(),
        session: [id; 16],
        nonce: [id; 32],
        reserved: 100,
        chunk_limit: 2,
        ttl_secs: 3600,
        at: 26,
        quota: ROOMY,
        replaces: replaces.map(str::to_string),
    };
    let restore = |as_of: i64| RaftRequest::Restore {
        bucket: B.into(),
        prefix: String::new(),
        as_of,
        at: 40,
    };
    let cases = vec![
        Case {
            what: "restore as of 25: a key deleted at 20 comes back (Q7: the latest version at as_of; today's apply path)",
            before: vec![],
            req: restore(25),
            answer: |r| matches!(r, RaftResponse::Restored { objects: 1 }),
            rows: vec![
                (OBJECTS_OF_B, "blk:11:-,k:10:-,mv:13:-,old:12:20,old:40:-"),
                (USAGE_OF_B, "40/4"),
            ],
        },
        Case {
            what: "restore as of 15: a key created at 30 is undone, the deleted one comes back",
            before: vec![put("late", 30)],
            req: restore(15),
            answer: |r| matches!(r, RaftResponse::Restored { objects: 2 }),
            rows: vec![
                (
                    OBJECTS_OF_B,
                    "blk:11:-,k:10:-,late:30:40,mv:13:-,old:12:20,old:40:-",
                ),
                (USAGE_OF_B, "40/4"),
            ],
        },
        Case {
            what: "restore page after \"late\": the key at the cursor and the ones before it are not touched",
            before: vec![put("late", 30)],
            req: RaftRequest::RestorePage {
                bucket: B.into(),
                prefix: String::new(),
                as_of: 15,
                at: 40,
                after: Some("late".into()),
                limit: 10,
            },
            answer: |r| matches!(r, RaftResponse::RestoredPage { objects: 1, next: None }),
            rows: vec![
                (
                    OBJECTS_OF_B,
                    "blk:11:-,k:10:-,late:30:-,mv:13:-,old:12:20,old:40:-",
                ),
                (USAGE_OF_B, "50/5"),
            ],
        },
        Case {
            what: "session open replacing \"k\" (10 bytes): the session holds 100 less what the overwrite frees",
            before: vec![],
            req: open_with(2, Some("k")),
            answer: |r| matches!(r, RaftResponse::Ok),
            rows: vec![(session_reserved("02"), "90")],
        },
        Case {
            what: "session open replacing nothing holds all 100 (the control)",
            before: vec![],
            req: open_with(3, None),
            answer: |r| matches!(r, RaftResponse::Ok),
            rows: vec![(session_reserved("03"), "100")],
        },
        Case {
            what: "an owner's put over a version a share wrote: the share gives its bytes back, the owner takes them",
            before: vec![RaftRequest::Charged {
                share: "s1".into(),
                cap_bytes: 1 << 30,
                inner: Box::new(put("shared/x", 40)),
            }],
            req: put("shared/x", 41),
            answer: |r| matches!(r, RaftResponse::Written { .. }),
            rows: vec![
                (
                    "select bytes || '/' || objects from share_usage where bucket = 'b' and share = 's1'",
                    "0/0",
                ),
                (
                    OBJECTS_OF_B,
                    "blk:11:-,k:10:-,mv:13:-,old:12:20,shared/x:40:41,shared/x:41:-",
                ),
                (USAGE_OF_B, "40/4"),
            ],
        },
        Case {
            what: "a piece relocated to no locator: marked missing, its old bytes become garbage",
            before: vec![],
            req: RaftRequest::PieceRelocated {
                chunk_id: [9; 16],
                slot: 0,
                locator: None,
            },
            answer: |r| matches!(r, RaftResponse::Ok),
            rows: vec![
                (
                    "select cast(count(*) as text) from missing where slot = 0 and chunk_id = x'09090909090909090909090909090909'",
                    "1",
                ),
                ("select cast(count(*) as text) from garbage where slot = 0", "1"),
            ],
        },
    ];
    for c in cases {
        let mut db = setup();
        for (i, b) in c.before.iter().enumerate() {
            let r = apply_at(&mut db, 90 + i as u64, b);
            assert!(!matches!(r, RaftResponse::Error(_)), "{}: {r:?}", c.what);
        }
        let got = apply_at(&mut db, 100, &c.req);
        assert!((c.answer)(&got), "{}: answered {got:?}", c.what);
        for (sql, want) in &c.rows {
            assert_eq!(text(&db, sql), *want, "{}: {sql}", c.what);
        }
    }
}

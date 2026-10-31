//! C06 (ARCH27 RF4 f): the Raft protocol gate versions an entry's encoding (the golden bytes in
//! azlin-proto); this pins what each variant's apply does. Every variant applies to the same
//! starting meta.db, and the BLAKE3 of its answer and of every table after it is pinned in
//! `raft_apply_golden.txt`. A change of a variant's apply then fails here: it must be a new
//! variant under a higher protocol, since replicas of two releases would otherwise apply the
//! same entry differently and diverge.

use super::*;
use azlin_proto::ingest::chunk_id;
use azlin_proto::placement::liveness::{Liveness, Subject};

const B: &str = "b";
const ROOMY: QuotaCheck = QuotaCheck::Enforce(StoredBytes(u64::MAX));
/// The leader that logs every entry here.
const LEADER: u64 = 1;

fn apply_at(db: &mut MetaDb, index: u64, req: &RaftRequest) -> RaftResponse {
    let tx = db.conn.transaction().unwrap();
    let r = MetaDb::apply_logged(&tx, index, Some(LEADER), req).unwrap();
    tx.commit().unwrap();
    r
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
            size: 10,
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
        size: 5,
        etag: azlin_proto::hex(&[number as u8; 16]),
        chunks,
        at: 30,
    }
}

/// The starting state every example applies to: live and deleted versions, a block chunk, an
/// open upload session, an upload with a part.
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
                    size: 20,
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
                key: "k".into(),
                at: 40,
            },
        ),
        (
            "put_if_moved",
            RaftRequest::PutIfMoved {
                inner: Box::new(put("k", 40)),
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
    ]
}

/// BLAKE3 of `resp` and of every table of `db`, each table's rows in a fixed order.
fn digest(db: &MetaDb, resp: &RaftResponse) -> String {
    let mut h = blake3::Hasher::new();
    h.update(&postcard::to_allocvec(resp).unwrap());
    let tables: Vec<String> = db
        .conn
        .prepare("select name from sqlite_master where type = 'table' order by name")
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
        (0..=27).collect::<Vec<_>>(),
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
        let mut db = setup();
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

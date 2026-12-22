//! REVIEW27 regression tests (REGRESS27): one per finding, each reproducing the failure on the code REVIEW27
//! read. A known open bug is `#[ignore = "RNN open: ..."]`; its fix lane removes the marker in the commit of the
//! fix. Index: iso/docs/REVIEW27-TESTS.md.
//!
//! meta.db (`meta/db.rs`): R10 (a re-proposed SessionOpen or CompleteMultipartUpload was not answered as the
//! first; fixed by 8a188db8), R22 (an upload's head was read with every part's chunk list; fixed by a74e7967), R38
//! (`enc` panicked on the apply path; fixed by 0659d24e).

use super::*;

/// A quota no test write comes near.
const ROOMY: QuotaCheck = QuotaCheck::Enforce(StoredBytes(u64::MAX));

/// Applies one entry in a transaction of its own, as the state machine does.
fn apply(db: &mut MetaDb, index: u64, req: &RaftRequest) -> RaftResponse {
    let tx = db.conn.transaction().unwrap();
    let r = MetaDb::apply(&tx, index, req).unwrap();
    tx.commit().unwrap();
    r
}

/// A block chunk (not placed: `epoch` 0), its id made of `seed`.
fn chunk(seed: u8) -> ChunkRef {
    let loc = |d: &str| {
        Some(Locator {
            disk: d.into(),
            volume: 1,
            offset: 0,
            len: 64,
            blake3: [seed; 32],
        })
    };
    ChunkRef {
        id: [seed; 16],
        len: 100,
        piece_len: 64,
        rot: 0,
        pieces: vec![loc("d0"), loc("d1"), None],
        blake3: [0; 32],
        epoch: 0,
    }
}

fn create_upload(db: &mut MetaDb, index: u64) {
    apply(
        db,
        index,
        &RaftRequest::MultipartCreate {
            bucket: "b".into(),
            key: "k".into(),
            upload_id: "u".into(),
            content_type: None,
            user_meta: vec![],
            at: 1,
        },
    );
}

/// Part `number` of upload `u`, `size` bytes, with one chunk per seed.
fn put_part(db: &mut MetaDb, index: u64, number: u32, size: u64, seeds: &[u8]) {
    let part = PartMeta {
        number,
        size: azlin_proto::units::ByteSize::new(size),
        etag: azlin_proto::hex(&[number as u8; 16]),
        chunks: seeds.iter().map(|s| chunk(*s)).collect(),
        at: 1,
    };
    let r = apply(
        db,
        index,
        &RaftRequest::PartPut {
            bucket: "b".into(),
            upload_id: "u".into(),
            part,
            quota: ROOMY,
        },
    );
    // a part's put answers as a PUT does (its version, ETag, time and size)
    assert!(
        matches!(r, RaftResponse::Written { .. }),
        "part {number}: {r:?}"
    );
}

fn session_open(session: u8, nonce: u8, at: i64) -> RaftRequest {
    RaftRequest::SessionOpen {
        bucket: "b".into(),
        session: [session; 16],
        nonce: [nonce; 32],
        reserved: 1000,
        chunk_limit: 1,
        ttl_secs: 3600,
        at,
        quota: ROOMY,
        replaces: None,
    }
}

/// R10: a follower forwards a PUT's SessionOpen to the leader; the leader applies it and then
/// dies, or answers after the 30 s timeout. The follower sends the same entry again (mod.rs
/// `propose`: any ClusterError is retried), and the leader (stamping a new time) applies it a
/// second time. The second apply must answer as the first did: the session is open, so the PUT
/// goes on. Today it answers `Error("the session exists already")`, which placed.rs turns into a
/// 500, and the first session holds its bytes against the quota for 7 days.
#[test]
fn r10_a_repeated_session_open_is_answered_as_the_first() {
    let mut db = MetaDb::open_memory().unwrap();
    assert_eq!(apply(&mut db, 1, &session_open(1, 7, 10)), RaftResponse::Ok);
    let again = apply(&mut db, 2, &session_open(1, 7, 12));
    assert_eq!(
        again,
        RaftResponse::Ok,
        "R10: the same SessionOpen (same id, bucket and nonce) applied a second time, as a forward \
         retried after the leader applied it, must answer Ok, not an error"
    );
    assert_eq!(
        db.reserved("b").unwrap(),
        1000,
        "the session holds its bytes once"
    );
    // a session under the same id for another write (another nonce) is still refused
    assert_ne!(
        apply(&mut db, 3, &session_open(1, 8, 13)),
        RaftResponse::Ok,
        "another nonce is another write: its open must not take over the session"
    );
}

/// R10: the same for CompleteMultipartUpload. The leader applied the Complete (the object
/// exists, the upload is gone), the forward failed ambiguously and is sent again: AWS answers
/// 200 for a repeated Complete of a finished upload; s3d answers NoSuchUpload (a 404), and rclone
/// or the SDKs fail or upload everything again.
#[test]
fn r10_a_repeated_multipart_complete_is_answered_as_the_first() {
    let mut db = MetaDb::open_memory().unwrap();
    create_upload(&mut db, 1);
    put_part(&mut db, 2, 1, MIN_PART_SIZE.get(), &[1]);
    put_part(&mut db, 3, 2, 10, &[2]);
    let complete = RaftRequest::MultipartComplete {
        bucket: "b".into(),
        key: "k".into(),
        upload_id: "u".into(),
        parts: vec![
            (1, azlin_proto::hex(&[1u8; 16])),
            (2, azlin_proto::hex(&[2u8; 16])),
        ],
        at: 5,
        if_match: None,
        if_none_match_any: false,
        quota: ROOMY,
    };
    let first = apply(&mut db, 4, &complete);
    assert!(
        matches!(first, RaftResponse::Written { .. }),
        "the first Complete writes the object: {first:?}"
    );
    let again = apply(&mut db, 5, &complete);
    assert_eq!(
        again, first,
        "R10: a Complete applied a second time (a forward retried after the leader applied it) \
         must get the first answer, not {again:?}"
    );
    assert_eq!(
        db.versions("b", "k").unwrap().len(),
        1,
        "one object, not a second version"
    );
}

/// R22: UploadPart, CompleteMultipartUpload, AbortMultipartUpload and ListParts all start with
/// `upload_of` -> `Node::upload_get` -> `MetaDb::upload`, which loads every part's whole chunk
/// list (`load_upload`: one `must_chunk` per chunk of every part) under the state machine's
/// mutex. None of them needs a chunk: the key, the part numbers, sizes and ETags do. With 10,000
/// parts that is O(N^2) work per upload while the leader's apply waits.
///
/// The probe: the parts' chunk rows are taken away. A head read that does not load the chunk
/// lists does not notice; today's read fails on the first missing chunk row. (If the fix reads
/// the head through a new function, e.g. `upload_head`, call that here instead.)
#[test]
fn r22_an_uploads_head_is_read_without_its_parts_chunk_lists() {
    let mut db = MetaDb::open_memory().unwrap();
    create_upload(&mut db, 1);
    put_part(&mut db, 2, 1, MIN_PART_SIZE.get(), &[11, 12]);
    put_part(&mut db, 3, 2, MIN_PART_SIZE.get(), &[21, 22]);
    put_part(&mut db, 4, 3, 10, &[31, 32]);
    db.conn.execute("delete from chunks", []).unwrap();
    let up = db.upload("b", "u");
    let parts: Vec<(u32, u64)> = match &up {
        Ok(Some(u)) => u.parts.iter().map(|p| (p.number, p.size.get())).collect(),
        _ => Vec::new(),
    };
    assert!(
        matches!(up, Ok(Some(_))),
        "R22: reading an upload for UploadPart/Complete/Abort/ListParts loads every part's chunk \
         list (one chunk row per chunk, under the sm mutex): {up:?}"
    );
    assert_eq!(
        parts,
        vec![(1, MIN_PART_SIZE.get()), (2, MIN_PART_SIZE.get()), (3, 10)],
        "the head still names every part with its size"
    );
}

/// A value whose serialization fails, as a value postcard cannot encode would.
struct Unencodable;

impl serde::Serialize for Unencodable {
    fn serialize<S: serde::Serializer>(&self, _s: S) -> std::result::Result<S::Ok, S::Error> {
        Err(<S::Error as serde::ser::Error>::custom(
            "a value postcard cannot encode",
        ))
    }
}

/// R38: `enc` (`postcard::to_allocvec(v).expect("postcard")`) ran inside the apply of every
/// entry that stores an encoded value (locators, liveness states). An encoding failure was a
/// panic there, and with `panic = "abort"` the node died on the apply path instead of the entry
/// failing with an error. Fixed by 0659d24e: `enc` returns `MetaError::Encoding`, which its
/// callers pass on. No type the state machine stores today fails to encode, so this is shown
/// with one that does.
#[test]
fn r38_a_value_that_does_not_encode_is_an_error_not_a_panic() {
    let r = std::panic::catch_unwind(|| enc(&Unencodable));
    assert!(
        matches!(r, Ok(Err(MetaError::Encoding(_)))),
        "R38: meta/db.rs enc() must answer a value that does not encode with an encoding error, \
         never panic (on the apply path a panic aborts the node): {r:?}"
    );
}

//! The quota in the state machine: what a bucket holds is its objects' stored bytes and the parts
//! of its unfinished uploads, every write that adds bytes is checked against it when it applies,
//! in log order, so two writes that each fit alone do not both land.

use super::*;

const B: &str = "drive-q";
const MIB: u64 = 1024 * 1024;
/// The bucket's quota in these tests.
const Q: u64 = 64 * MIB;

fn quota() -> QuotaCheck {
    QuotaCheck::Enforce(StoredBytes(Q))
}

fn apply(db: &mut MetaDb, index: u64, req: RaftRequest) -> RaftResponse {
    let tx = db.conn.transaction().unwrap();
    let r = MetaDb::apply(&tx, index, &req).unwrap();
    tx.commit().unwrap();
    r
}

fn written(r: &RaftResponse) -> bool {
    matches!(r, RaftResponse::Written { .. })
}

fn put(key: &str, size: u64, quota: QuotaCheck) -> RaftRequest {
    RaftRequest::Put {
        bucket: B.into(),
        key: key.into(),
        meta: ObjectMeta {
            size: azlin_proto::units::ByteSize::new(size),
            etag: azlin_proto::hex(&[7; 16]),
            ..Default::default()
        },
        if_match: None,
        if_none_match_any: false,
        quota,
    }
}

fn create(upload: &str) -> RaftRequest {
    RaftRequest::MultipartCreate {
        bucket: B.into(),
        key: format!("{upload}.bin"),
        upload_id: upload.into(),
        content_type: None,
        user_meta: vec![],
        at: 1,
    }
}

fn etag(number: u32) -> String {
    azlin_proto::hex(&[number as u8; 16])
}

fn part(upload: &str, number: u32, size: u64) -> RaftRequest {
    RaftRequest::PartPut {
        bucket: B.into(),
        upload_id: upload.into(),
        part: PartMeta {
            number,
            size: azlin_proto::units::ByteSize::new(size),
            etag: etag(number),
            chunks: Vec::new(),
            at: 2,
        },
        quota: quota(),
    }
}

fn complete(upload: &str, numbers: &[u32]) -> RaftRequest {
    RaftRequest::MultipartComplete {
        bucket: B.into(),
        key: format!("{upload}.bin"),
        upload_id: upload.into(),
        parts: numbers.iter().map(|n| (*n, etag(*n))).collect(),
        at: 3,
        if_match: None,
        if_none_match_any: false,
        quota: quota(),
    }
}

fn open(session: u8, reserved: u64) -> RaftRequest {
    RaftRequest::SessionOpen {
        bucket: B.into(),
        session: [session; 16],
        nonce: [session; 32],
        reserved,
        chunk_limit: 4,
        ttl_secs: 3600,
        at: 10,
        quota: quota(),
        replaces: None,
    }
}

/// A bucket 6 MiB below its quota and an upload of 5 MiB parts: the first part fits, the second
/// would pass the quota and is refused, and while the first waits for its completion neither a
/// PUT nor a session finds the room it takes. Before, the parts were outside what the bucket
/// held, so a drive could store any amount in parts until its completion.
#[test]
fn the_parts_of_an_unfinished_upload_count_against_the_quota() {
    let mut db = MetaDb::open_memory().unwrap();
    assert!(written(&apply(
        &mut db,
        1,
        put("have", Q - 6 * MIB, quota())
    )));
    apply(&mut db, 2, create("u"));
    assert!(written(&apply(&mut db, 3, part("u", 1, 5 * MIB))));
    assert_eq!(
        db.held(B).required("held").unwrap(),
        Q - MIB,
        "the stored bytes and the part"
    );
    assert_eq!(
        apply(&mut db, 4, part("u", 2, 5 * MIB)),
        RaftResponse::QuotaExceeded,
        "the second part passes the quota"
    );
    assert_eq!(
        apply(&mut db, 5, put("small", 2 * MIB, quota())),
        RaftResponse::QuotaExceeded,
        "a PUT that fits only without the upload's part"
    );
    assert_eq!(
        apply(&mut db, 6, open(1, 2 * MIB)),
        RaftResponse::QuotaExceeded,
        "a session that fits only without the upload's part"
    );
    // a part sent again replaces the earlier one: it is not counted twice
    assert!(written(&apply(&mut db, 7, part("u", 1, 5 * MIB))));
    assert_eq!(db.held(B).required("held").unwrap(), Q - MIB);
}

/// Two uploads that each fit alone and overflow together: the first part to apply lands, the
/// other is refused, and the bucket never holds more than its quota.
#[test]
fn of_two_uploads_that_overflow_together_only_one_lands() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(&mut db, 1, create("a"));
    apply(&mut db, 2, create("b"));
    assert!(written(&apply(&mut db, 3, part("a", 1, 40 * MIB))));
    assert_eq!(
        apply(&mut db, 4, part("b", 1, 40 * MIB)),
        RaftResponse::QuotaExceeded
    );
    assert!(written(&apply(&mut db, 5, complete("a", &[1]))));
    assert!(db.held(B).required("held").unwrap() <= Q);
}

/// Two 1 MiB writes at 1.5 MiB below the quota: exactly one of them lands, whether they come as
/// placed writes (their sessions hold the bytes from the opening on) or as plain PUTs.
#[test]
fn two_writes_that_each_fit_alone_do_not_both_land() {
    let mut db = MetaDb::open_memory().unwrap();
    let before = Q - 3 * MIB / 2;
    assert!(written(&apply(&mut db, 1, put("have", before, quota()))));
    assert_eq!(apply(&mut db, 2, open(1, MIB)), RaftResponse::Ok);
    assert_eq!(apply(&mut db, 3, open(2, MIB)), RaftResponse::QuotaExceeded);
    let mut db = MetaDb::open_memory().unwrap();
    assert!(written(&apply(&mut db, 1, put("have", before, quota()))));
    assert!(written(&apply(&mut db, 2, put("one", MIB, quota()))));
    assert_eq!(
        apply(&mut db, 3, put("two", MIB, quota())),
        RaftResponse::QuotaExceeded
    );
}

/// A completion turns its parts into the object: they are not held twice, so an upload that fit
/// part by part completes, and the parts it leaves out are freed with it. An abort frees every
/// part of its upload.
#[test]
fn a_completion_holds_its_parts_once_and_an_abort_frees_them() {
    let mut db = MetaDb::open_memory().unwrap();
    assert!(written(&apply(
        &mut db,
        1,
        put("have", Q - 16 * MIB, quota())
    )));
    apply(&mut db, 2, create("u"));
    assert!(written(&apply(&mut db, 3, part("u", 1, 5 * MIB))));
    assert!(written(&apply(&mut db, 4, part("u", 2, 5 * MIB))));
    assert!(written(&apply(&mut db, 5, part("u", 3, 5 * MIB))));
    assert_eq!(db.held(B).required("held").unwrap(), Q - MIB);
    assert!(written(&apply(&mut db, 6, complete("u", &[1, 2]))));
    assert_eq!(
        db.held(B).required("held").unwrap(),
        Q - 6 * MIB,
        "the left-out part went with the upload"
    );
    apply(&mut db, 7, create("v"));
    assert!(written(&apply(&mut db, 8, part("v", 1, 5 * MIB))));
    assert_eq!(
        apply(&mut db, 9, put("small", 2 * MIB, quota())),
        RaftResponse::QuotaExceeded
    );
    let abort = RaftRequest::MultipartAbort {
        bucket: B.into(),
        upload_id: "v".into(),
        at: 10,
    };
    assert_eq!(apply(&mut db, 10, abort), RaftResponse::Ok);
    assert_eq!(db.held(B).required("held").unwrap(), Q - 6 * MIB);
    assert!(written(&apply(&mut db, 11, put("small", 2 * MIB, quota()))));
}

/// A quota of 0 holds nothing (it is not "no quota"), and only the operator's restore from the
/// off-site copy goes past the check.
#[test]
fn a_zero_quota_takes_no_write_and_only_an_operator_restore_goes_past_it() {
    let mut db = MetaDb::open_memory().unwrap();
    let zero = QuotaCheck::Enforce(StoredBytes(0));
    assert_eq!(
        apply(&mut db, 1, put("k", 1, zero)),
        RaftResponse::QuotaExceeded
    );
    let restore = QuotaCheck::Exempt(ExemptReason::OffsiteRestore);
    assert!(written(&apply(&mut db, 2, put("k", 2 * Q, restore))));
    assert_eq!(
        apply(&mut db, 3, put("more", 1, quota())),
        RaftResponse::QuotaExceeded,
        "the restored bytes count"
    );
}

/// A session for an overwrite of `key`: it holds what the write adds net of the version it
/// replaces.
fn open_replacing(session: u8, reserved: u64, key: &str) -> RaftRequest {
    match open(session, reserved) {
        RaftRequest::SessionOpen {
            bucket,
            session,
            nonce,
            reserved,
            chunk_limit,
            ttl_secs,
            at,
            quota,
            ..
        } => RaftRequest::SessionOpen {
            bucket,
            session,
            nonce,
            reserved,
            chunk_limit,
            ttl_secs,
            at,
            quota,
            replaces: Some(key.into()),
        },
        other => other,
    }
}

/// A drive at its quota rewrites an object of the same size (AzDrive's metadata on a full
/// drive): the session holds only the net growth. Before, it held the whole new size, so an
/// overwrite that changes nothing in size was refused as a full drive.
#[test]
fn a_session_for_an_overwrite_holds_only_what_it_adds_over_the_version_it_replaces() {
    let mut db = MetaDb::open_memory().unwrap();
    assert!(written(&apply(&mut db, 1, put("index", 4 * MIB, quota()))));
    assert!(written(&apply(
        &mut db,
        2,
        put("fill", Q - 4 * MIB, quota())
    )));
    assert_eq!(db.held(B).required("held").unwrap(), Q, "the drive is full");
    assert_eq!(
        apply(&mut db, 3, open_replacing(1, 4 * MIB, "index")),
        RaftResponse::Ok
    );
    assert_eq!(
        db.reserved(B).unwrap(),
        0,
        "a same-size rewrite holds nothing"
    );
    assert_eq!(
        apply(&mut db, 4, open_replacing(2, 4 * MIB, "index")),
        RaftResponse::Ok,
        "and a second one beside it fits too"
    );
    assert_eq!(
        apply(&mut db, 5, open_replacing(3, 5 * MIB, "index")),
        RaftResponse::QuotaExceeded,
        "one MiB more than it frees"
    );
    assert_eq!(
        apply(&mut db, 6, open(4, 4 * MIB)),
        RaftResponse::QuotaExceeded,
        "a new key frees nothing"
    );
}

fn charged(share: &str, cap: u64, inner: RaftRequest) -> RaftRequest {
    RaftRequest::Charged {
        share: share.into(),
        cap_bytes: cap,
        inner: Box::new(inner),
    }
}

/// A share's multipart parts and upload sessions are held against the share's cap from the first
/// part on, never against the owner's quota (S14): a participant fills no owner's drive with parts
/// it never completes, and a full owner's drive stops no share upload that fits its cap. The
/// owner's own session still finds the owner's last room. Before, a part could not be charged to
/// a share at all, and every open session held room against the owner.
#[test]
fn a_share_s_parts_and_sessions_count_against_its_cap_not_the_owner_s_quota() {
    let mut db = MetaDb::open_memory().unwrap();
    let cap = 12 * MIB;
    assert!(written(&apply(&mut db, 1, put("have", Q - MIB, quota()))));
    apply(&mut db, 2, create("u"));
    // two parts of 5 MiB fit the share's cap, though the owner has 1 MiB left
    for (i, n) in [1, 2].into_iter().enumerate() {
        let r = apply(
            &mut db,
            3 + i as u64,
            charged("s1", cap, part("u", n, 5 * MIB)),
        );
        assert!(written(&r), "part {n}: {r:?}");
    }
    assert_eq!(
        db.held(B).required("held").unwrap(),
        Q - MIB,
        "the owner holds its own bytes only"
    );
    // a third would take the share past its cap
    assert_eq!(
        apply(&mut db, 5, charged("s1", cap, part("u", 3, 5 * MIB))),
        RaftResponse::QuotaExceeded
    );
    // the share's sessions hold against its cap and its parts: 10 MiB + 3 MiB is past 12 MiB
    assert_eq!(
        apply(&mut db, 6, charged("s1", cap, open(1, 3 * MIB))),
        RaftResponse::QuotaExceeded
    );
    assert_eq!(
        apply(&mut db, 7, charged("s1", cap, open(2, MIB))),
        RaftResponse::Ok
    );
    // the share's open session takes none of the owner's last MiB
    assert_eq!(apply(&mut db, 8, open(3, MIB)), RaftResponse::Ok);
    // the completed upload is the share's object, its parts no longer held twice
    let done = apply(&mut db, 9, charged("s1", cap, complete("u", &[1, 2])));
    assert!(written(&done), "{done:?}");
    assert_eq!(db.share_usage(B, "s1").unwrap(), (10 * MIB, 1));
    assert_eq!(db.held(B).required("held").unwrap(), Q - MIB);
}

/// OD28 (n25): trash and versions do not count toward the quota during their retention, but
/// only up to 1x of it: what a drive retains past that is what the leader's stamp and the
/// front's early check take off, so writing and deleting over and over is refused rather than
/// holding many times the quota. A purge gives the bytes back.
#[test]
fn what_a_drive_retains_past_its_quota_counts_toward_it() {
    let mut db = MetaDb::open_memory().unwrap();
    assert!(written(&apply(&mut db, 1, put("a", 40 * MIB, quota()))));
    assert!(
        written(&apply(&mut db, 2, put("a", 40 * MIB, quota()))),
        "an overwrite: the old version is retained"
    );
    assert_eq!(db.retained(B).required("retained").unwrap(), 40 * MIB);
    apply(
        &mut db,
        3,
        RaftRequest::Delete {
            bucket: B.into(),
            key: "a".into(),
            at: 10,
            if_match: None,
        },
    );
    assert_eq!(db.retained(B).required("retained").unwrap(), 80 * MIB);
    let q = Q as i64;
    assert_eq!(
        retained_over(q, db.retained(B).required("retained").unwrap()),
        16 * MIB,
        "80 MiB retained against a 64 MiB quota"
    );
    assert_eq!(retained_over(q, 10 * MIB), 0, "within 1x: free");
    assert_eq!(
        retained_over(-1, 5),
        5,
        "no quota: nothing retained is free"
    );
    apply(
        &mut db,
        4,
        RaftRequest::Retention {
            at: 100,
            uploads_before: 0,
            cold_before: 0,
            purge: vec![(B.into(), 11)],
        },
    );
    assert_eq!(
        db.retained(B).required("retained").unwrap(),
        0,
        "the purge gives it back"
    );
}

/// TESTREVIEW27 (new, quota_tests.rs:110), the state machine's half: a drive that retains 80 MiB
/// against its 64 MiB quota is stamped 48 MiB by the leader ([`super::super::super::stamp_quota`]
/// with [`retained_over`]), and the apply holds its writes to that line: 48 MiB go in, one byte
/// more does not.
#[test]
fn a_drive_retaining_80_mib_against_64_mib_is_held_to_48_mib() {
    let mut db = MetaDb::open_memory().unwrap();
    assert!(written(&apply(&mut db, 1, put("a", 40 * MIB, quota()))));
    assert!(written(&apply(&mut db, 2, put("a", 40 * MIB, quota()))));
    let del = RaftRequest::Delete {
        bucket: B.into(),
        key: "a".into(),
        at: 10,
        if_match: None,
    };
    apply(&mut db, 3, del);
    assert_eq!(db.retained(B).required("retained").unwrap(), 80 * MIB);
    assert_eq!(
        db.held(B).required("held").unwrap(),
        0,
        "nothing stored live"
    );
    let snap = azlin_proto::control::ControlSnapshot {
        // the row as Turso lists it (serde fills what it leaves out)
        buckets: vec![serde_json::from_value(serde_json::json!({
            "name": B,
            "block_id": 1,
            "quota_bytes": Q,
            "read_only": false,
            "canary": false,
            "created_at": 0,
        }))
        .expect("a bucket row")],
        ..Default::default()
    };
    let over = retained_over(Q as i64, db.retained(B).required("retained").unwrap());
    let stamped = |key: &str, size: u64| {
        let mut req = put(key, size, QuotaCheck::Enforce(StoredBytes(u64::MAX)));
        super::super::super::stamp_quota(&mut req, &snap, over, false).expect("a known bucket");
        req
    };
    let mut probe = stamped("p", 1);
    assert_eq!(
        *probe.quota_mut().expect("a write").1,
        QuotaCheck::Enforce(StoredBytes(48 * MIB))
    );
    assert!(written(&apply(&mut db, 4, stamped("b", 48 * MIB))));
    assert_eq!(
        apply(&mut db, 5, stamped("c", 1)),
        RaftResponse::QuotaExceeded,
        "one byte past the line"
    );
}

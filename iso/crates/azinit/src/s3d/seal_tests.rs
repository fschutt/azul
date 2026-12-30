//! The leader's seal on an entry before its log ([`seal_entry`], RF4), run as `propose_local`
//! runs it: over a meta.db and the leader's control rows. TESTREVIEW27 (report 2, P3): the
//! leader's own path, not the helpers it calls.

use super::*;
use azlin_proto::control::{Bucket, ControlSnapshot, ShareGrant};
use azlin_proto::raft::{ExemptReason, ObjectMeta, PartMeta, Proof, StoredBytes, Sure};

use crate::s3d::meta::db::MetaDb;

/// The leader in these tests.
const ME: u64 = 1;
const QUOTA: i64 = 1 << 30;
const CAP: i64 = 1 << 20;

fn bucket(name: &str) -> Bucket {
    Bucket {
        name: name.into(),
        block_id: 1,
        quota_bytes: azlin_proto::units::ByteSize::new(QUOTA as u64),
        read_only: false,
        canary: false,
        created_at: 0,
        deleted_at: None,
        retention_days: azlin_proto::units::Days::new(14),
        lockdown_until: None,
        ban_until: None,
        read_only_reason: azlin_proto::control::ReadOnlyWhy::Unpaid,
    }
}

fn grant() -> ShareGrant {
    ShareGrant {
        id: "s1".into(),
        bucket: "owner".into(),
        prefix: "shared/".into(),
        owner_drive: "d1".into(),
        grantee_drive: "d2".into(),
        perms: "rw".into(),
        cap_bytes: azlin_proto::units::ByteSize::new(CAP as u64),
        created_at: 1,
        accepted_at: Some(2),
        revoked_at: None,
    }
}

fn snap() -> ControlSnapshot {
    ControlSnapshot {
        buckets: vec![bucket("owner"), bucket("victim")],
        share_grants: vec![grant()],
        ..Default::default()
    }
}

fn apply(db: &mut MetaDb, index: u64, req: &RaftRequest) -> RaftResponse {
    let tx = db.conn.transaction().unwrap();
    let r = MetaDb::apply(&tx, index, req).unwrap();
    tx.commit().unwrap();
    r
}

fn seal(
    db: &MetaDb,
    snap: &ControlSnapshot,
    now: i64,
    req: RaftRequest,
    from: u64,
    id: Option<[u8; 16]>,
) -> Result<RaftRequest, SealRefusal> {
    let v = LeaderView {
        db,
        snap,
        frozen_bytes: &std::collections::HashMap::new(),
        now,
        sure: Sure::Agreed,
        me: ME,
        group_speaks_6: true,
    };
    seal_entry(&v, req, from, id)
}

const ANY: QuotaCheck = QuotaCheck::Enforce(StoredBytes(u64::MAX));

fn part() -> PartMeta {
    PartMeta {
        number: 1,
        size: azlin_proto::units::ByteSize::new(5),
        etag: "e".into(),
        chunks: Vec::new(),
        at: 0,
    }
}

fn upload(key: &str, id: &str) -> RaftRequest {
    RaftRequest::MultipartCreate {
        bucket: "owner".into(),
        key: key.into(),
        upload_id: id.into(),
        content_type: None,
        user_meta: Vec::new(),
        at: 10,
    }
}

/// One write of every kind a share may be charged for, to `bucket`: keyed ones at `key`, parts
/// of upload `upload`.
fn writes(bucket: &str, key: &str, upload: &str) -> Vec<RaftRequest> {
    let b = || bucket.to_string();
    let k = || key.to_string();
    vec![
        RaftRequest::Put {
            bucket: b(),
            key: k(),
            meta: ObjectMeta::default(),
            if_match: None,
            if_none_match_any: false,
            quota: ANY,
        },
        RaftRequest::Commit {
            bucket: b(),
            key: k(),
            meta: ObjectMeta::default(),
            if_match: None,
            if_none_match_any: false,
            quota: ANY,
            proof: Proof::default(),
        },
        RaftRequest::MultipartComplete {
            bucket: b(),
            key: k(),
            upload_id: upload.into(),
            parts: Vec::new(),
            at: 0,
            if_match: None,
            if_none_match_any: false,
            quota: ANY,
        },
        RaftRequest::SessionOpen {
            bucket: b(),
            session: [9; 16],
            nonce: [9; 32],
            reserved: 1,
            chunk_limit: 1,
            ttl_secs: 60,
            at: 0,
            quota: ANY,
            replaces: Some(k()),
        },
        RaftRequest::PartPut {
            bucket: b(),
            upload_id: upload.into(),
            part: part(),
            quota: ANY,
        },
        RaftRequest::PartCommit {
            bucket: b(),
            upload_id: upload.into(),
            part: part(),
            quota: ANY,
            proof: Proof::default(),
        },
    ]
}

fn charged(inner: RaftRequest) -> RaftRequest {
    RaftRequest::Charged {
        share: "s1".into(),
        cap_bytes: u64::MAX,
        inner: Box::new(inner),
    }
}

/// K12-1 (TESTREVIEW27, report 2): every kind of write charged to a share is held to the grant
/// on the leader's own path: in the grant's bucket and under its prefix it is logged with the
/// grant's cap; in another bucket, at a key outside the prefix, or as a part of an upload whose
/// key is outside it (or that the bucket does not have), it is refused. Before, only Put and
/// SessionOpen were checked, and a part slipped through as naming no key.
#[test]
fn k12_1_every_charged_write_kind_is_held_to_the_grant() {
    let mut db = MetaDb::open_memory().unwrap();
    apply(&mut db, 1, &upload("shared/big", "u-in"));
    apply(&mut db, 2, &upload("private/big", "u-out"));
    let snap = snap();
    for w in writes("owner", "shared/x", "u-in") {
        let kind = w.kind();
        let sealed = seal(&db, &snap, 100, charged(w), 2, Some([1; 16]))
            .unwrap_or_else(|e| panic!("{kind} in the grant: {e:?}"));
        let RaftRequest::Proposed { inner, .. } = sealed else {
            panic!("{kind}: not under its request id");
        };
        assert!(
            matches!(*inner, RaftRequest::Charged { cap_bytes, .. } if cap_bytes == CAP as u64),
            "{kind}: the grant's cap"
        );
    }
    let refused = |w: RaftRequest, what: &str| {
        let kind = w.kind();
        let r = seal(&db, &snap, 100, charged(w), 2, Some([1; 16]));
        assert!(
            matches!(r, Err(SealRefusal::Refused(_))),
            "K12-1: a charged {kind} {what} is logged: {r:?}"
        );
    };
    for w in writes("victim", "shared/x", "u-in") {
        refused(w, "in another bucket");
    }
    for w in writes("owner", "private/x", "u-out") {
        refused(w, "outside the prefix");
    }
    for w in writes("owner", "shared/x", "u-gone") {
        if matches!(
            w,
            RaftRequest::PartPut { .. } | RaftRequest::PartCommit { .. }
        ) {
            refused(w, "of an upload the bucket does not have");
        }
    }
}

/// The time of an entry is the one of the group, and never the one that a server proposed with it. The entry says as well whether the
/// servers agree on that time: a wait ends only with an entry on whose time they do. That the time never goes back is a matter of
/// `raft::clock::stamps`, which has its own tests.
#[test]
fn the_leader_s_seal_writes_the_time_of_the_group_and_whether_it_is_agreed() {
    let db = MetaDb::open_memory().unwrap();
    let snap = snap();
    // a server of the group says that it is the year 2255
    let of_a_server = 9_000_000_000;
    let delete = RaftRequest::Delete {
        bucket: "owner".into(),
        key: "k".into(),
        at: of_a_server,
        if_match: None,
    };
    let sealed = seal(&db, &snap, 1100, delete, ME, Some([2; 16])).unwrap();
    assert_eq!(sealed.time(), Some(1100));
    assert_eq!(sealed.uncharged().time(), Some(1100));
    for sure in [Sure::Agreed, Sure::NotAgreed] {
        let v = LeaderView {
            db: &db,
            snap: &snap,
            frozen_bytes: &std::collections::HashMap::new(),
            now: 1100,
            sure,
            me: ME,
            group_speaks_6: true,
        };
        let order = RaftRequest::Registry {
            from: azlin_proto::raft::OrderFrom::Leader,
            at: of_a_server,
            // whoever proposes it does not say it either
            sure: Sure::Agreed,
            order: Vec::new(),
            objects: None,
        };
        let sealed = seal_entry(&v, order, ME, Some([3; 16])).unwrap();
        let agreed = match sure {
            Sure::Agreed => Some(1100),
            Sure::NotAgreed => None,
        };
        assert_eq!((sealed.time(), sealed.agreed_time()), (Some(1100), agreed));
    }
}

/// K2-2 (TESTREVIEW27, report 2, P3): the leader's seal refuses a session under a nonce another
/// write holds and one over an entry's chunk ids; the same session asked again (R10) and a fresh
/// nonce go on.
#[test]
fn k2_2_the_leader_s_seal_refuses_a_session_under_a_nonce_in_use() {
    let mut db = MetaDb::open_memory().unwrap();
    let open = |session: u8, nonce: u8, limit: u32| RaftRequest::SessionOpen {
        bucket: "owner".into(),
        session: [session; 16],
        nonce: [nonce; 32],
        reserved: 1,
        chunk_limit: limit,
        ttl_secs: 3600,
        at: 0,
        quota: ANY,
        replaces: None,
    };
    let mut first = open(1, 7, 1);
    first.stamp(10, Sure::Agreed);
    assert_eq!(apply(&mut db, 1, &first), RaftResponse::Ok);
    let snap = snap();
    let r = seal(&db, &snap, 20, open(2, 7, 1), 2, None);
    assert!(
        matches!(r, Err(SealRefusal::Refused(_))),
        "K2-2: a session under a nonce in use is logged: {r:?}"
    );
    assert!(seal(&db, &snap, 20, open(1, 7, 1), 2, None).is_ok(), "R10");
    assert!(seal(&db, &snap, 20, open(3, 8, 1), 2, None).is_ok());
    let over = open(4, 9, raft::MAX_CHUNKS_PER_ENTRY as u32 + 1);
    assert!(matches!(
        seal(&db, &snap, 20, over, 2, None),
        Err(SealRefusal::Refused(_))
    ));
}

/// K12-1 (TESTREVIEW27, report 2, P3): on the leader's own path a peer's quota exemption becomes
/// the bucket's quota, the leader's own stays.
#[test]
fn k12_1_the_leader_s_seal_keeps_no_peer_s_exemption() {
    let db = MetaDb::open_memory().unwrap();
    let snap = snap();
    let exempt = || {
        let mut w = writes("owner", "k", "u").remove(0);
        if let Some((_, q)) = w.quota_mut() {
            *q = QuotaCheck::Exempt(ExemptReason::OffsiteRestore);
        }
        w
    };
    // It is refused and not only held to the quota: with this word the entry would also bring a deleted file back.
    let by_peer = seal(&db, &snap, 10, exempt(), 2, None);
    assert!(
        matches!(by_peer, Err(SealRefusal::Refused(_))),
        "K12-1: a peer's exemption is logged: {by_peer:?}"
    );
    let mut own = seal(&db, &snap, 10, exempt(), ME, None).unwrap();
    assert_eq!(
        own.quota_mut().map(|(_, q)| *q),
        Some(QuotaCheck::Exempt(ExemptReason::OffsiteRestore))
    );
}

/// RF4 (TESTREVIEW27, report 2): the leader logs a server's entry under that server's scoped
/// request id, and an operator's restore under the id derived from its request; before every
/// node reads protocol 6 it logs the entry as it is.
#[test]
fn rf4_the_leader_s_seal_scopes_a_server_s_request_id() {
    let db = MetaDb::open_memory().unwrap();
    let snap = snap();
    let delete = RaftRequest::Delete {
        bucket: "owner".into(),
        key: "k".into(),
        at: 0,
        if_match: None,
    };
    let rid = azlin_proto::raft::request_id_of("restore_requests:r1");
    let sealed = seal(&db, &snap, 10, delete.clone(), 2, Some(rid)).unwrap();
    let RaftRequest::Proposed { id, from, at, .. } = sealed else {
        panic!("not under a request id");
    };
    assert_eq!(from, 2);
    assert_eq!(at, 10);
    assert_ne!(id, rid, "a server cannot log under the restore's id");
    assert_eq!(id, azlin_proto::raft::scoped_request_id(rid, 2, &delete));
    let restore = RaftRequest::Restore {
        bucket: "owner".into(),
        prefix: String::new(),
        as_of: 0,
        at: 0,
    };
    let RaftRequest::Proposed { id, .. } = seal(&db, &snap, 10, restore, ME, Some(rid)).unwrap()
    else {
        panic!("not under a request id");
    };
    assert_eq!(id, rid, "the operator's restore keeps its derived id");
    let v = LeaderView {
        db: &db,
        snap: &snap,
        frozen_bytes: &std::collections::HashMap::new(),
        now: 10,
        sure: Sure::Agreed,
        me: ME,
        group_speaks_6: false,
    };
    assert!(
        matches!(
            seal_entry(&v, delete, 2, Some(rid)),
            Ok(RaftRequest::Delete { .. })
        ),
        "as it is before protocol 6"
    );
}

/// K5-1 (TESTREVIEW27 mod.rs:357): what the leader takes off a bucket's quota (the bytes of shares
/// that are no longer live, what the drive retains past its quota) comes from meta.db. When either
/// does not read, the entry is not logged: before the fix `retained(..).unwrap_or(0)` and
/// `shares_of(..).unwrap_or_default()` took nothing off, and the write was stamped with the full
/// quota on a meta.db error.
#[test]
fn a_failed_retained_read_does_not_stamp_the_full_quota() {
    let st = snap();
    let put = || RaftRequest::Put {
        bucket: "owner".into(),
        key: "k".into(),
        meta: ObjectMeta::default(),
        if_match: None,
        if_none_match_any: false,
        quota: ANY,
    };
    let db = MetaDb::open_memory().unwrap();
    assert!(
        seal(&db, &st, 100, put(), ME, None).is_ok(),
        "setup: a write to a known bucket is sealed"
    );
    for table in ["objects", "share_usage"] {
        let db = MetaDb::open_memory().unwrap();
        db.break_table_for_test(table);
        let sealed = seal(&db, &st, 100, put(), ME, None);
        assert!(
            matches!(sealed, Err(SealRefusal::Failed(_))),
            "K5-1: with {table} unread the write was sealed: {sealed:?}"
        );
    }
}

/// ARCH27 K1-6 (RF6): an owner's index commit on a read-only drive carried the drive's line
/// (its bytes at the freeze plus `INDEX_ALLOWANCE`) from the front, and the leader's stamp put the
/// plan quota back: concurrent commits, each of which fit the line alone, went past it together
/// by up to their number x 64 MiB. The leader holds them to the line itself.
#[test]
fn k1_6_the_leader_holds_an_index_commit_to_the_drives_line() {
    const MIB: u64 = 1 << 20;
    let put = || RaftRequest::Put {
        bucket: "owner".into(),
        key: ".azlin/meta/log/1".into(),
        meta: ObjectMeta::default(),
        if_match: None,
        if_none_match_any: false,
        quota: ANY,
    };
    let stamped = |snap: &ControlSnapshot, frozen: &std::collections::HashMap<String, u64>| {
        let db = MetaDb::open_memory().unwrap();
        let v = LeaderView {
            db: &db,
            snap,
            frozen_bytes: frozen,
            now: 100,
            sure: Sure::Agreed,
            me: ME,
            group_speaks_6: false,
        };
        let mut sealed = seal_entry(&v, put(), 2, None).expect("sealed");
        *sealed.quota_mut().expect("a quota").1
    };
    let full = QuotaCheck::Enforce(StoredBytes(QUOTA as u64));
    let frozen: std::collections::HashMap<String, u64> = [("owner".to_string(), 100 * MIB)].into();
    let mut read_only = snap();
    read_only.buckets[0].read_only = true;
    assert_eq!(
        stamped(&read_only, &frozen),
        QuotaCheck::Enforce(StoredBytes(100 * MIB + auth_allowance())),
        "K1-6: the stamp gave an index commit the plan quota"
    );
    assert_eq!(
        stamped(&snap(), &frozen),
        full,
        "a writable drive: its quota"
    );
    assert_eq!(
        stamped(&read_only, &std::collections::HashMap::new()),
        full,
        "no bytes recorded at the freeze: the front refuses it, the quota stays"
    );
}

fn auth_allowance() -> u64 {
    crate::s3d::s3::auth::INDEX_ALLOWANCE
}

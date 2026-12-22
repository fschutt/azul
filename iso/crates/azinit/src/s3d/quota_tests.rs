//! The leader's quota stamp: every write that adds bytes is logged with the quota of the bucket's
//! control row, whatever the proposing node put there, and a bucket the leader's control state
//! does not know is refused instead of written without a quota.

use azlin_proto::control::{Bucket, ControlSnapshot};
use azlin_proto::raft::{
    ExemptReason, ObjectMeta, PartMeta, Proof, QuotaCheck, RaftRequest, StoredBytes,
};

use super::stamp_quota;

fn bucket(name: &str, quota_bytes: i64) -> Bucket {
    Bucket {
        name: name.into(),
        block_id: 1,
        quota_bytes: azlin_proto::units::ByteSize::from_i64(quota_bytes).unwrap_or_default(),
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

fn snap(buckets: Vec<Bucket>) -> ControlSnapshot {
    ControlSnapshot {
        buckets,
        ..Default::default()
    }
}

/// What a proposing node sends: its own idea of the quota, which the leader replaces.
const PROPOSED: QuotaCheck = QuotaCheck::Enforce(StoredBytes(u64::MAX));

fn part(number: u32) -> PartMeta {
    PartMeta {
        number,
        size: azlin_proto::units::ByteSize::new(1),
        etag: "e".into(),
        chunks: Vec::new(),
        at: 0,
    }
}

/// One entry of every kind that adds bytes, to `bucket`.
fn writes(bucket: &str, quota: QuotaCheck) -> Vec<RaftRequest> {
    vec![
        RaftRequest::Put {
            bucket: bucket.into(),
            key: "k".into(),
            meta: ObjectMeta::default(),
            if_match: None,
            if_none_match_any: false,
            quota,
        },
        RaftRequest::Commit {
            bucket: bucket.into(),
            key: "k".into(),
            meta: ObjectMeta::default(),
            if_match: None,
            if_none_match_any: false,
            quota,
            proof: Proof::default(),
        },
        RaftRequest::SessionOpen {
            bucket: bucket.into(),
            session: [1; 16],
            nonce: [1; 32],
            reserved: 1,
            chunk_limit: 1,
            ttl_secs: 60,
            at: 0,
            quota,
            replaces: None,
        },
        RaftRequest::PartPut {
            bucket: bucket.into(),
            upload_id: "u".into(),
            part: part(1),
            quota,
        },
        RaftRequest::PartCommit {
            bucket: bucket.into(),
            upload_id: "u".into(),
            part: part(2),
            quota,
            proof: Proof::default(),
        },
        RaftRequest::MultipartComplete {
            bucket: bucket.into(),
            key: "k".into(),
            upload_id: "u".into(),
            parts: vec![(1, "e".into())],
            at: 0,
            if_match: None,
            if_none_match_any: false,
            quota,
        },
    ]
}

fn stamped(req: &mut RaftRequest) -> QuotaCheck {
    *req.quota_mut().expect("a write that adds bytes").1
}

#[test]
fn every_write_that_adds_bytes_is_logged_with_the_leader_s_quota() {
    let st = snap(vec![bucket("d-a", 1000), bucket("d-minus", -5)]);
    for mut req in writes("d-a", PROPOSED) {
        stamp_quota(&mut req, &st, 0, false).expect("a known bucket");
        assert_eq!(
            stamped(&mut req),
            QuotaCheck::Enforce(StoredBytes(1000)),
            "{req:?}"
        );
    }
    for mut req in writes("d-minus", PROPOSED) {
        stamp_quota(&mut req, &st, 0, false).expect("a known bucket");
        assert_eq!(
            stamped(&mut req),
            QuotaCheck::Enforce(StoredBytes(0)),
            "a quota below zero holds nothing: {req:?}"
        );
    }
}

/// Before, a bucket missing from the leader's control state was stamped 0, which the state
/// machine read as "no quota": any amount went in.
#[test]
fn a_bucket_the_leader_does_not_know_is_refused_not_unlimited() {
    let st = snap(vec![bucket("d-a", 1000)]);
    for mut req in writes("d-gone", PROPOSED) {
        let refused = stamp_quota(&mut req, &st, 0, false);
        assert!(refused.is_err(), "{req:?}");
        assert!(refused.unwrap_err().contains("d-gone"));
    }
}

/// K12-1: a write marked exempt from the quota (the off-site restore's) was logged so from any
/// pinned server that forwarded it, so one server could write past every drive's quota. The
/// leader keeps only its own exemption; a peer's write gets the bucket's quota.
#[test]
fn k12_1_a_peer_s_quota_exemption_is_not_kept() {
    let st = snap(vec![bucket("d-a", 1000)]);
    let restore = QuotaCheck::Exempt(ExemptReason::OffsiteRestore);
    for mut req in writes("d-a", restore) {
        stamp_quota(&mut req, &st, 0, true).expect("a known bucket");
        assert_eq!(
            stamped(&mut req),
            QuotaCheck::Enforce(StoredBytes(1000)),
            "K12-1: a peer's exemption is kept: {req:?}"
        );
    }
    for mut req in writes("d-a", restore) {
        stamp_quota(&mut req, &st, 0, false).expect("a known bucket");
        assert_eq!(
            stamped(&mut req),
            restore,
            "the leader's own stays: {req:?}"
        );
    }
}

#[test]
fn an_operator_s_exemption_stays_and_other_entries_carry_no_quota() {
    let st = snap(vec![bucket("d-a", 1000)]);
    let restore = QuotaCheck::Exempt(ExemptReason::OffsiteRestore);
    for mut req in writes("d-a", restore) {
        stamp_quota(&mut req, &st, 0, false).expect("an exemption");
        assert_eq!(stamped(&mut req), restore, "{req:?}");
    }
    let mut delete = RaftRequest::Delete {
        bucket: "d-gone".into(),
        key: "k".into(),
        at: 0,
        if_match: None,
    };
    assert!(
        stamp_quota(&mut delete, &st, 0, false).is_ok(),
        "a delete adds nothing"
    );
    assert!(delete.quota_mut().is_none());
}

/// TESTREVIEW27 (new, quota_tests.rs:110): what the leader takes off the bucket's quota (the
/// bytes of shares that are no longer live, and what the drive retains past 1x of its quota,
/// OD28) reaches the stamp, saturating: never below 0, never wrapping, and an operator's
/// exemption keeps whatever is taken off.
#[test]
fn the_stamp_takes_retained_bytes_and_orphaned_shares_off_the_quota() {
    let st = snap(vec![bucket("d-a", 1000)]);
    let stamp = |orphaned: u64| {
        writes("d-a", PROPOSED)
            .into_iter()
            .map(|mut req| {
                stamp_quota(&mut req, &st, orphaned, false).expect("a known bucket");
                stamped(&mut req)
            })
            .collect::<Vec<_>>()
    };
    let all = |q: u64| vec![QuotaCheck::Enforce(StoredBytes(q)); writes("d-a", PROPOSED).len()];
    assert_eq!(stamp(300), all(700));
    assert_eq!(stamp(999), all(1));
    assert_eq!(stamp(1000), all(0), "all of it taken off");
    assert_eq!(stamp(5000), all(0), "more than the quota holds nothing");
    assert_eq!(stamp(u64::MAX), all(0), "no wrap");
    // 80 MiB retained against a 64 MiB quota: 16 MiB come off, 48 MiB is the line
    const MIB: u64 = 1024 * 1024;
    let st = snap(vec![bucket("d-r", 64 * MIB as i64)]);
    let over = super::meta::db::retained_over(64 * MIB as i64, 80 * MIB);
    assert_eq!(over, 16 * MIB);
    for mut req in writes("d-r", PROPOSED) {
        stamp_quota(&mut req, &st, over, false).expect("a known bucket");
        assert_eq!(
            stamped(&mut req),
            QuotaCheck::Enforce(StoredBytes(48 * MIB))
        );
    }
    let restore = QuotaCheck::Exempt(ExemptReason::OffsiteRestore);
    for mut req in writes("d-a", restore) {
        stamp_quota(&mut req, &st, 900, false).expect("an exemption");
        assert_eq!(stamped(&mut req), restore, "{req:?}");
    }
}

/// K1-6: an index commit on a read-only drive carries the drive's line (its bytes at the freeze
/// and an allowance) as its quota; the leader replaced it with the plan's, so concurrent commits,
/// each fitting the line alone, applied past it. The line stays when it is the lower; a drive
/// that takes writes is stamped with the plan's quota whatever the front put there.
#[test]
fn k1_6_a_read_only_drive_keeps_its_index_line() {
    let mut frozen = bucket("d-ro", 1000);
    frozen.read_only = true;
    let st = snap(vec![frozen, bucket("d-a", 1000)]);
    let line = QuotaCheck::Enforce(StoredBytes(300));
    for mut req in writes("d-ro", line) {
        stamp_quota(&mut req, &st, 0, true).expect("a known bucket");
        assert_eq!(stamped(&mut req), line, "the line was lifted: {req:?}");
    }
    // never above the plan's quota less what it no longer owns
    for mut req in writes("d-ro", QuotaCheck::Enforce(StoredBytes(5000))) {
        stamp_quota(&mut req, &st, 900, true).expect("a known bucket");
        assert_eq!(stamped(&mut req), QuotaCheck::Enforce(StoredBytes(100)));
    }
    for mut req in writes("d-a", line) {
        stamp_quota(&mut req, &st, 0, true).expect("a known bucket");
        assert_eq!(stamped(&mut req), QuotaCheck::Enforce(StoredBytes(1000)));
    }
}

/// ARCH27 PATTERN (s3d/mod.rs delete pause): the leader read the pause from whatever control
/// state it had; a leader whose poll lagged let deletes through a lockdown. It refuses deletes
/// while its state is too old to tell, as the front refuses writes.
#[test]
fn a_leader_with_an_old_control_state_does_not_delete_through_a_pause() {
    use super::delete_pause_refusal;
    use azlin_proto::units::UnixSecs;
    assert!(
        delete_pause_refusal(false, None, UnixSecs::new(100)).is_some(),
        "old state, no pause known"
    );
    assert!(
        delete_pause_refusal(true, Some(200), UnixSecs::new(100)).is_some(),
        "the pause holds"
    );
    assert!(
        delete_pause_refusal(true, Some(100), UnixSecs::new(100)).is_none(),
        "ended"
    );
    assert!(delete_pause_refusal(true, None, UnixSecs::new(100)).is_none());
}

/// ARCH27 PATTERN (s3d/mod.rs delete throttle): the per-bucket count lived in the leader's
/// memory and started over at every leader change. A bucket's first delete in a window starts
/// from what meta.db applied in it (`seed`): a new leader refuses at the limit too.
#[test]
fn the_delete_throttle_goes_on_from_the_window_s_applied_deletes() {
    use super::count_delete;
    let mut w = (0i64, std::collections::HashMap::new());
    // the last leader applied 9 of 10 in window 5: one more, then refused
    assert!(count_delete(&mut w, 5, "b", Some(9), 10));
    assert!(
        !count_delete(&mut w, 5, "b", None, 10),
        "a new leader counted from 0"
    );
    // another bucket and the next window start on their own
    assert!(count_delete(&mut w, 5, "c", Some(0), 10));
    assert!(count_delete(&mut w, 6, "b", Some(0), 10));
}

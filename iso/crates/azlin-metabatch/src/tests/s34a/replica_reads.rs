//! S34A-11 to S34A-14: where a read may be answered (planning/architecture.md 2.4 "Reads go to any replica where that is
//! safe", 2.5 `lagging`, 12 E7, "Without a majority, read-only").

use azlin_proto::units::Millis;

use super::support::t;
use crate::queue::MonoTime;
use crate::replica::{
    replica_decision, Found, ReadDecision, ReadKind, ReplicaPolicy, ReplicaState,
    DEFAULT_MAX_ENTRIES_BEHIND, DEFAULT_MAX_SILENCE,
};

/// The node's clock in these tests: far enough from the origin that no replica of the tests heard its leader before it.
const NOW_MS: u64 = 10_000_000;

fn now() -> MonoTime {
    t(NOW_MS)
}

fn policy() -> ReplicaPolicy {
    ReplicaPolicy::default()
}

fn decide(kind: ReadKind, found: Found, min_index: Option<u64>, r: &ReplicaState) -> ReadDecision {
    replica_decision(kind, found, min_index, r, &policy(), now())
}

/// The leader of a group that holds a majority.
fn leader() -> ReplicaState {
    ReplicaState {
        applied: 500,
        leader_commit_seen: None,
        last_heard_leader: None,
        is_leader: true,
        has_majority: true,
    }
}

/// A replica that has applied 500 entries, heard its leader `silent_ms` ago and is `behind` entries behind the leader's
/// commit index it heard.
fn replica(silent_ms: u64, behind: u64) -> ReplicaState {
    ReplicaState {
        applied: 500,
        leader_commit_seen: Some(500 + behind),
        last_heard_leader: Some(t(NOW_MS - silent_ms)),
        is_leader: false,
        has_majority: true,
    }
}

/// A replica that never heard its leader.
fn deaf_replica() -> ReplicaState {
    ReplicaState {
        applied: 500,
        leader_commit_seen: None,
        last_heard_leader: None,
        is_leader: false,
        has_majority: true,
    }
}

fn without_majority(r: ReplicaState) -> ReplicaState {
    ReplicaState {
        has_majority: false,
        ..r
    }
}

/// "Object rows and their stripe lists never change after their commit [...], so any voter or learner that has applied
/// the commit answers `object_get` and `object_locate`" and `head_get` "may come from any replica too": a row the node has is
/// served, however far behind it is, whoever it is, whatever index the client names.
#[test]
fn s34a_11_reads_that_may_come_from_a_replica() {
    let far_behind = ReplicaState {
        applied: 0,
        leader_commit_seen: Some(1_000_000),
        last_heard_leader: None,
        is_leader: false,
        has_majority: true,
    };
    for kind in [
        ReadKind::ObjectGet,
        ReadKind::ObjectLocate,
        ReadKind::HeadGet,
    ] {
        for hint in [None, Some(0), Some(500), Some(1_000_000), Some(u64::MAX)] {
            for r in [
                &far_behind,
                &deaf_replica(),
                &replica(0, 0),
                &replica(3_600_000 / 100, 50_000),
                &leader(),
                &without_majority(far_behind),
                &without_majority(leader()),
            ] {
                assert_eq!(
                    decide(kind, Found::Row, hint, r),
                    ReadDecision::Serve,
                    "{kind:?} {hint:?} {r:?}"
                );
            }
        }
    }
}

/// "A replica that has not applied it yet answers `lagging`": with the index the client names, a replica that has not
/// applied it says `lagging`, one that has says the row does not exist; without an index only a replica that is provably
/// current may say so; one that never heard the leader may not.
#[test]
fn s34a_12_an_absent_row_is_lagging_unless_absence_is_proved() {
    for kind in [
        ReadKind::ObjectGet,
        ReadKind::ObjectLocate,
        ReadKind::HeadGet,
    ] {
        // with the client's index (the replica has applied 500)
        for r in [replica(0, 0), deaf_replica(), replica(3_600_000, 50_000)] {
            assert_eq!(
                decide(kind, Found::Absent, Some(501), &r),
                ReadDecision::Lagging,
                "{kind:?} {r:?}"
            );
            assert_eq!(
                decide(kind, Found::Absent, Some(u64::MAX), &r),
                ReadDecision::Lagging
            );
            assert_eq!(
                decide(kind, Found::Absent, Some(500), &r),
                ReadDecision::NotFound,
                "{kind:?} {r:?}"
            );
            assert_eq!(
                decide(kind, Found::Absent, Some(1), &r),
                ReadDecision::NotFound
            );
            assert_eq!(
                decide(kind, Found::Absent, Some(0), &r),
                ReadDecision::NotFound
            );
        }

        // without one: current within the lag bound, and only then
        assert_eq!(
            decide(kind, Found::Absent, None, &replica(0, 0)),
            ReadDecision::NotFound
        );
        // a replica that never heard the leader is lagging, never "not found"
        assert_eq!(
            decide(kind, Found::Absent, None, &deaf_replica()),
            ReadDecision::Lagging
        );
        let heard_no_commit = ReplicaState {
            leader_commit_seen: None,
            ..replica(0, 0)
        };
        assert_eq!(
            decide(kind, Found::Absent, None, &heard_no_commit),
            ReadDecision::Lagging
        );
        let commit_but_never_heard = ReplicaState {
            last_heard_leader: None,
            ..replica(0, 0)
        };
        assert_eq!(
            decide(kind, Found::Absent, None, &commit_but_never_heard),
            ReadDecision::Lagging
        );
    }
}

/// The lag bound has two edges, and each is inclusive: silent for exactly `max_silence` is current, one millisecond more is
/// not; behind by exactly `max_entries_behind` is current, one entry more is not.
#[test]
fn s34a_12_the_lag_bound_has_two_exact_edges() {
    let silence = DEFAULT_MAX_SILENCE.get();
    let entries = u64::from(DEFAULT_MAX_ENTRIES_BEHIND);
    let absent = |r: &ReplicaState| decide(ReadKind::ObjectGet, Found::Absent, None, r);

    assert_eq!(absent(&replica(silence, 0)), ReadDecision::NotFound);
    assert_eq!(absent(&replica(silence + 1, 0)), ReadDecision::Lagging);
    assert_eq!(absent(&replica(0, entries)), ReadDecision::NotFound);
    assert_eq!(absent(&replica(0, entries + 1)), ReadDecision::Lagging);
    assert_eq!(absent(&replica(silence, entries)), ReadDecision::NotFound);
    assert_eq!(
        absent(&replica(silence + 1, entries + 1)),
        ReadDecision::Lagging
    );

    // a commit index below what the replica applied is no lag
    let ahead = ReplicaState {
        leader_commit_seen: Some(10),
        ..replica(0, 0)
    };
    assert_eq!(absent(&ahead), ReadDecision::NotFound);

    // the policy is data: a stricter one moves both edges
    let strict = ReplicaPolicy {
        max_silence: Millis::new(1_000),
        max_entries_behind: 0,
    };
    let judge = |r: &ReplicaState| {
        replica_decision(ReadKind::ObjectGet, Found::Absent, None, r, &strict, now())
    };
    assert_eq!(judge(&replica(1_000, 0)), ReadDecision::NotFound);
    assert_eq!(judge(&replica(1_001, 0)), ReadDecision::Lagging);
    assert_eq!(judge(&replica(0, 1)), ReadDecision::Lagging);
    assert_eq!(judge(&replica(0, 0)), ReadDecision::NotFound);

    // the leader is current by being the leader: an absent row on it is not found, whatever the heartbeat fields say
    assert_eq!(absent(&leader()), ReadDecision::NotFound);
    // a leader that has not applied what the client has seen cannot say so, and has no leader to send the client to
    assert_eq!(
        decide(ReadKind::ObjectGet, Found::Absent, Some(501), &leader()),
        ReadDecision::RetryAfter
    );
    assert_eq!(
        decide(ReadKind::ObjectGet, Found::Absent, Some(500), &leader()),
        ReadDecision::NotFound
    );
}

/// "Only writes go to the leader: sessions, commits, `head_set`, refresh, appends, team-log entries", and "a revoked
/// device gets no answer once the lag bound has passed" (12 E7): a replica that is not provably current forwards the
/// access check to the leader instead of answering.
#[test]
fn s34a_13_writes_and_security_reads_go_to_the_leader() {
    for found in [Found::Row, Found::Absent] {
        for hint in [None, Some(0), Some(501)] {
            // a write: the leader serves it, a replica forwards it, whatever the replica knows
            assert_eq!(
                decide(ReadKind::Write, found, hint, &leader()),
                ReadDecision::Serve
            );
            assert_eq!(
                decide(ReadKind::Write, found, hint, &replica(0, 0)),
                ReadDecision::Leader
            );
            assert_eq!(
                decide(ReadKind::Write, found, hint, &deaf_replica()),
                ReadDecision::Leader
            );
        }

        // the access check
        assert_eq!(
            decide(ReadKind::RegistryCheck, found, None, &leader()),
            ReadDecision::Serve
        );
        assert_eq!(
            decide(ReadKind::RegistryCheck, found, None, &replica(0, 0)),
            ReadDecision::Serve
        );
        assert_eq!(
            decide(ReadKind::RegistryCheck, found, Some(500), &replica(0, 0)),
            ReadDecision::Serve
        );
        // a replica behind the client's own commit forwards, although the heartbeat says it is current
        assert_eq!(
            decide(ReadKind::RegistryCheck, found, Some(501), &replica(0, 0)),
            ReadDecision::Leader
        );
        // not provably current: forwarded
        let silence = DEFAULT_MAX_SILENCE.get();
        let entries = u64::from(DEFAULT_MAX_ENTRIES_BEHIND);
        assert_eq!(
            decide(
                ReadKind::RegistryCheck,
                found,
                None,
                &replica(silence, entries)
            ),
            ReadDecision::Serve
        );
        assert_eq!(
            decide(
                ReadKind::RegistryCheck,
                found,
                None,
                &replica(silence + 1, 0)
            ),
            ReadDecision::Leader
        );
        assert_eq!(
            decide(
                ReadKind::RegistryCheck,
                found,
                None,
                &replica(0, entries + 1)
            ),
            ReadDecision::Leader
        );
        assert_eq!(
            decide(ReadKind::RegistryCheck, found, None, &deaf_replica()),
            ReadDecision::Leader
        );
    }

    // `object_verify` is durability evidence: only the leader gives it
    assert_eq!(
        decide(ReadKind::ObjectVerify, Found::Row, None, &leader()),
        ReadDecision::Serve
    );
    assert_eq!(
        decide(ReadKind::ObjectVerify, Found::Row, None, &replica(0, 0)),
        ReadDecision::Leader
    );
    assert_eq!(
        decide(ReadKind::ObjectVerify, Found::Absent, None, &replica(0, 0)),
        ReadDecision::Leader
    );
    assert_eq!(
        decide(ReadKind::ObjectVerify, Found::Absent, None, &leader()),
        ReadDecision::NotFound
    );
}

/// "Without a majority, read-only": reads go on from the state the node has, writes are `retry_after`, and a read that
/// would need the leader is served marked possibly stale, never `lagging` (there is no leader to ask) and never `not found`
/// without proof. The access check is `retry_after`: a revoked device is not admitted on stale state.
#[test]
fn s34a_14_without_a_majority_reads_continue_marked_stale() {
    for base in [
        leader(),
        replica(0, 0),
        deaf_replica(),
        replica(3_600_000, 50_000),
    ] {
        let r = without_majority(base);
        // rows that never change, and heads: served
        for kind in [
            ReadKind::ObjectGet,
            ReadKind::ObjectLocate,
            ReadKind::HeadGet,
            ReadKind::HeadList,
            ReadKind::LogGet,
        ] {
            assert_eq!(
                decide(kind, Found::Row, None, &r),
                ReadDecision::Serve,
                "{kind:?} {r:?}"
            );
            // an absent row with no proof of currency
            assert_eq!(
                decide(kind, Found::Absent, None, &r),
                ReadDecision::ServePossiblyStale,
                "{kind:?} {r:?}"
            );
            assert_eq!(
                decide(kind, Found::Absent, Some(501), &r),
                ReadDecision::ServePossiblyStale,
                "{kind:?} {r:?}"
            );
            // proof by the client's own index still holds without a majority
            assert_eq!(
                decide(kind, Found::Absent, Some(500), &r),
                ReadDecision::NotFound,
                "{kind:?} {r:?}"
            );
        }
        // `object_verify` needs the leader and there is none: served marked possibly stale
        for found in [Found::Row, Found::Absent] {
            assert_eq!(
                decide(ReadKind::ObjectVerify, found, None, &r),
                ReadDecision::ServePossiblyStale
            );
            assert_eq!(
                decide(ReadKind::ObjectVerify, found, Some(501), &r),
                ReadDecision::ServePossiblyStale
            );
            // writes and access checks
            assert_eq!(
                decide(ReadKind::Write, found, None, &r),
                ReadDecision::RetryAfter,
                "{r:?}"
            );
            assert_eq!(
                decide(ReadKind::RegistryCheck, found, None, &r),
                ReadDecision::RetryAfter,
                "{r:?}"
            );
            assert_eq!(
                decide(ReadKind::RegistryCheck, found, Some(0), &r),
                ReadDecision::RetryAfter,
                "{r:?}"
            );
        }
    }
}

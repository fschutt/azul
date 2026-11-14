//! S34A-16 and S34A-17: what the public signatures say and do not say.

use azlin_proto::units::{ByteSize, Millis};

use super::support::{req, t};
use crate::batcher::{Batch, BatchLimits, Batcher, Refused};
use crate::queue::{AccountKey, Cost, MonoTime, Request, RequestId};
use crate::replica::{
    replica_decision, Found, ReadDecision, ReadKind, ReplicaPolicy, ReplicaState,
};
use crate::stats::BatchStats;

/// planning/architecture.md 2.4: "The leader holds no device connections: `watch` streams end on every node (5.13)." A
/// documentation test: the decision of where a read is answered takes a kind, whether the row is there, the client's
/// index, what the node knows, how current it must be and the node's clock, and nothing about a device or a stream. The
/// whole signature is pinned by a function pointer type: a parameter added to it is a compile error here.
#[test]
#[allow(clippy::type_complexity)] // the point of the test is to write the whole function pointer type out
fn s34a_16_the_leader_holds_no_device_connections() {
    let pinned: fn(
        ReadKind,
        Found,
        Option<u64>,
        &ReplicaState,
        &ReplicaPolicy,
        MonoTime,
    ) -> ReadDecision = replica_decision;
    let leader = ReplicaState {
        applied: 1,
        leader_commit_seen: None,
        last_heard_leader: None,
        is_leader: true,
        has_majority: true,
    };
    assert_eq!(
        pinned(
            ReadKind::Write,
            Found::Absent,
            None,
            &leader,
            &ReplicaPolicy::default(),
            t(0)
        ),
        ReadDecision::Serve
    );
}

/// The units and clocks of the public signatures: a span is `Millis`, a size is `ByteSize`, a time is `MonoTime`, and
/// the signatures of the whole API are pinned by function pointer types, so a raw integer in one is a compile error here.
/// (The scan of the source for a raw integer named for a unit is `s34a_20_hygiene`.)
#[test]
#[allow(clippy::type_complexity)] // the point of the test is to write the function pointer types out
fn s34a_17_units_and_clocks() {
    // the batcher's surface
    let _push: fn(&mut Batcher<u64>, Request<u64>, MonoTime) -> Result<(), Refused> = Batcher::push;
    let _push_internal: fn(&mut Batcher<u64>, u64, Cost, MonoTime) -> Result<(), Refused> =
        Batcher::push_internal;
    let _poll: fn(&mut Batcher<u64>, MonoTime) -> Option<Batch<u64>> = Batcher::poll;
    let _deadline: fn(&Batcher<u64>) -> Option<MonoTime> = Batcher::next_deadline;
    let _cancel: fn(&mut Batcher<u64>, &AccountKey, &RequestId) -> bool = Batcher::cancel;
    let _stats: fn(&Batcher<u64>) -> &BatchStats = Batcher::stats;
    let _wait: fn(&BatchLimits) -> Millis = BatchLimits::max_wait;
    let _bytes: fn(&BatchLimits) -> ByteSize = BatchLimits::max_bytes;
    let _since: fn(MonoTime, MonoTime) -> Millis = MonoTime::since;
    let _plus: fn(MonoTime, Millis) -> MonoTime = MonoTime::plus;
    let _from: fn(Millis) -> MonoTime = MonoTime::from_millis;

    // `MonoTime`: a span since the origin, saturating, never negative
    assert_eq!(t(5).plus(Millis::new(7)), t(12));
    assert_eq!(t(5).since(t(3)), Millis::new(2));
    assert_eq!(
        t(3).since(t(5)),
        Millis::ZERO,
        "a later `earlier` is a stale reading, not a negative wait"
    );
    assert_eq!(t(7).since_origin(), Millis::new(7));
    assert_eq!(MonoTime::ORIGIN, t(0));
    let last = t(u64::MAX);
    assert_eq!(last.plus(Millis::new(1)), last, "saturating");

    // two `MonoTime` of different batchers are one clock: they compare
    let mut a: Batcher<u64> = Batcher::new(BatchLimits::default());
    let mut b: Batcher<u64> = Batcher::new(BatchLimits::default());
    a.push(req(1, 1, 10, 1), t(3)).unwrap();
    b.push(req(1, 1, 10, 1), t(9)).unwrap();
    assert!(a.next_deadline() < b.next_deadline());
    assert_eq!(a.next_deadline(), Some(t(5)));
}

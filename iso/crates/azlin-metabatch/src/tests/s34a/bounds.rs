//! S34A-06: every queue is bounded (planning/architecture.md 1.4 rule 4), a refusal of one account changes nothing
//! observable, and so never changes another account's queue.

use super::support::{acct, drain, limits, req, t, SeededRng};
use crate::batcher::{Batcher, Refused};
use crate::queue::MonoTime;
use crate::stats::BatchStats;

/// Everything a caller can see of a batcher: the queue depths, the deadline, the statistics, the internal entries.
#[derive(Debug, PartialEq)]
struct Snapshot {
    queued: u32,
    per_account: Vec<u32>,
    deadline: Option<MonoTime>,
    stats: BatchStats,
    internal: u32,
}

fn snapshot(b: &Batcher<u64>) -> Snapshot {
    Snapshot {
        queued: b.queued(),
        per_account: (0..8).map(|a| b.queued_for(&acct(a))).collect(),
        deadline: b.next_deadline(),
        stats: b.stats().clone(),
        internal: b.pending_internal(),
    }
}

#[test]
fn s34a_06_queues_are_bounded() {
    // an account queues 3 at most, the group 7
    let mut b: Batcher<u64> = Batcher::new(limits(2, 100, 1 << 20, 3, 7));
    for i in 0..3 {
        b.push(req(1, i, 10, i), t(0)).unwrap();
    }

    // the account's fourth request is refused, and nothing observable changed (the later time included)
    let before = snapshot(&b);
    assert_eq!(
        b.push(req(1, 3, 10, 3), t(5)),
        Err(Refused::Overloaded {
            account_queue_full: true
        })
    );
    assert_eq!(snapshot(&b), before);

    // the other accounts are unaffected: their pushes succeed, account 1's queue stays as it was
    b.push(req(2, 0, 10, 10), t(1)).unwrap();
    b.push(req(2, 1, 10, 11), t(1)).unwrap();
    b.push(req(3, 0, 10, 12), t(1)).unwrap();
    b.push(req(3, 1, 10, 13), t(1)).unwrap();
    assert_eq!(b.queued(), 7);
    assert_eq!(b.queued_for(&acct(1)), 3);
    assert_eq!(b.queued_for(&acct(2)), 2);
    assert_eq!(b.queued_for(&acct(3)), 2);

    // the group's queue is full: an account with room is refused for the group, not for itself
    let before = snapshot(&b);
    assert_eq!(
        b.push(req(4, 0, 10, 20), t(9)),
        Err(Refused::Overloaded {
            account_queue_full: false
        })
    );
    assert_eq!(snapshot(&b), before);
    // an account at its own cap is told so first
    assert_eq!(
        b.push(req(1, 7, 10, 21), t(9)),
        Err(Refused::Overloaded {
            account_queue_full: true
        })
    );
    assert_eq!(snapshot(&b), before);

    // a poll makes room again, and the refused requests were never queued
    let left: Vec<u64> = drain(&mut b, t(100))
        .into_iter()
        .flat_map(|batch| batch.requests.into_iter().map(|r| r.payload))
        .collect();
    assert_eq!(left.len(), 7);
    assert!(!left.contains(&3) && !left.contains(&20) && !left.contains(&21));
    assert_eq!(b.queued(), 0);
    b.push(req(4, 0, 10, 22), t(101)).unwrap();
}

/// The counts never exceed the limits, whatever the pushes and polls do, and a refusal changes nothing.
fn bounded_stream(seed: u64) {
    let mut rng = SeededRng::new(seed);
    let per_account = 1 + rng.below(5) as u32;
    let total = per_account + rng.below(12) as u32;
    let mut b: Batcher<u64> = Batcher::new(limits(
        1 + rng.below(4),
        1 + rng.below(6) as u32,
        1 << 20,
        per_account,
        total,
    ));
    let mut now = 0u64;
    let mut id = 0u64;
    for _ in 0..300 {
        now += rng.below(3);
        if rng.chance(750) {
            id += 1;
            let account = rng.below(6) as u8;
            let before = snapshot(&b);
            if b.push(req(account, id, 10, id), t(now)).is_err() {
                assert_eq!(
                    snapshot(&b),
                    before,
                    "seed {seed}: a refused push changed something"
                );
            }
        } else {
            b.poll(t(now));
        }
        assert!(
            b.queued() <= total,
            "seed {seed}: {} queued, the cap is {total}",
            b.queued()
        );
        for a in 0..8 {
            assert!(
                b.queued_for(&acct(a)) <= per_account,
                "seed {seed}: account {a} is over its cap"
            );
        }
        b.check().unwrap();
    }
}

#[test]
fn s34a_06_property_counts_never_exceed_the_limits() {
    for seed in 0..500 {
        bounded_stream(seed);
    }
}

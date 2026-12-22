//! S34A-07: the leader's own entries (the tick) never wait behind accounts.

use azlin_proto::units::ByteSize;

use super::support::{drain, limits, req, t};
use crate::batcher::{BatchLimits, Batcher, FlushReason, Refused, INTERNAL_COST_MAX, INTERNAL_MAX};
use crate::queue::Cost;

fn small() -> Cost {
    Cost::of(ByteSize::new(64))
}

/// An internal entry pushed behind 20,000 account requests is in the very next batch, first of the batch's entries.
#[test]
fn s34a_07_the_tick_never_waits_behind_accounts() {
    let mut b: Batcher<u64> = Batcher::new(limits(2, 1_000, 4 << 20, 25_000, 30_000));
    for i in 0..20_000u64 {
        b.push(req((i % 5) as u8 + 1, i, 100, i), t(0)).unwrap();
    }
    b.push_internal(7_000_000, small(), t(0)).unwrap();
    assert_eq!(b.pending_internal(), 1);

    let batch = b.poll(t(0)).expect("20,000 requests are a full batch");
    assert_eq!(
        batch.internal,
        [7_000_000],
        "the tick is in the very next batch"
    );
    assert_eq!(batch.requests.len(), 1_000, "and takes no account's slot");
    assert_eq!(batch.reason, FlushReason::Full);
    assert_eq!(b.pending_internal(), 0);
    let next = b.poll(t(0)).expect("still full");
    assert!(next.internal.is_empty(), "an entry leaves once");
}

/// `INTERNAL_MAX` entries wait; the next is refused, and it is no account's cap that refused it.
#[test]
fn s34a_07_internal_entries_are_bounded_on_their_own() {
    // the accounts' queues are full: internal entries are refused for their own bound only
    let mut b: Batcher<u64> = Batcher::new(limits(2, 100, 1 << 20, 2, 3));
    b.push(req(1, 1, 10, 1), t(0)).unwrap();
    b.push(req(1, 2, 10, 2), t(0)).unwrap();
    b.push(req(2, 1, 10, 3), t(0)).unwrap();
    assert!(
        b.push(req(2, 2, 10, 4), t(0)).is_err(),
        "the group's queue is full"
    );
    for n in 0..INTERNAL_MAX {
        b.push_internal(u64::from(n), small(), t(0)).unwrap();
    }
    assert_eq!(b.pending_internal(), INTERNAL_MAX);
    assert_eq!(
        b.push_internal(99, small(), t(0)),
        Err(Refused::Overloaded {
            account_queue_full: false
        })
    );
    assert_eq!(
        b.pending_internal(),
        INTERNAL_MAX,
        "a refusal changes nothing"
    );

    // they leave together, in the order they came, and the bound is free again
    let batch = b.poll(t(2)).expect("deadline");
    assert_eq!(
        batch.internal,
        (0..u64::from(INTERNAL_MAX)).collect::<Vec<u64>>()
    );
    assert_eq!(batch.requests.len(), 3);
    b.push_internal(100, small(), t(3)).unwrap();
}

/// An entry is bounded in bytes too: `INTERNAL_COST_MAX` is accepted, one byte more is refused.
#[test]
fn s34a_07_an_internal_entry_has_a_byte_bound() {
    let mut b: Batcher<u64> = Batcher::new(BatchLimits::default());
    assert_eq!(
        b.push_internal(1, Cost::of(INTERNAL_COST_MAX), t(0)),
        Ok(())
    );
    let over = Cost::of(INTERNAL_COST_MAX.saturating_add(ByteSize::new(1)));
    assert_eq!(b.push_internal(2, over, t(0)), Err(Refused::TooBig));
    assert_eq!(b.pending_internal(), 1);
}

/// Internal entries count in no account's share: the account requests of a batch are exactly what they are without them.
#[test]
fn s34a_07_internal_entries_are_not_counted_in_any_accounts_fairness() {
    let build = |with_internal: bool| {
        let mut b: Batcher<u64> = Batcher::new(limits(2, 6, 1 << 20, 1_000, 10_000));
        for i in 0..40u64 {
            b.push(req((i % 4) as u8 + 1, i, 10, i), t(0)).unwrap();
        }
        if with_internal {
            for n in 0..INTERNAL_MAX {
                b.push_internal(1_000 + u64::from(n), small(), t(0))
                    .unwrap();
            }
        }
        drain(&mut b, t(2))
    };
    let with = build(true);
    let without = build(false);
    assert_eq!(with.len(), without.len());
    for (a, b) in with.iter().zip(&without) {
        assert_eq!(
            a.requests, b.requests,
            "the requests of every batch are the same"
        );
        assert_eq!(a.reason, b.reason);
    }
    assert_eq!(with[0].internal.len(), INTERNAL_MAX as usize);
    assert!(with[1..].iter().all(|batch| batch.internal.is_empty()));
}

/// An internal entry alone is batched like a request: it waits `max_wait`, counted from its own arrival, and a batch of
/// internal entries alone counts as a batch and not as a request.
#[test]
fn s34a_07_an_internal_entry_alone_waits_its_own_two_milliseconds() {
    let mut b: Batcher<u64> = Batcher::new(BatchLimits::default());
    b.push_internal(5, small(), t(3)).unwrap();
    assert_eq!(b.next_deadline(), Some(t(5)));
    assert_eq!(b.poll(t(4)), None);
    let batch = b.poll(t(5)).expect("deadline");
    assert_eq!(batch.reason, FlushReason::Deadline);
    assert_eq!(batch.internal, [5]);
    assert!(batch.requests.is_empty());
    assert_eq!(b.stats().batches, 1);
    assert_eq!(b.stats().requests, 0);
    assert_eq!(b.next_deadline(), None);

    // an older internal entry sets the deadline of a younger request
    b.push_internal(6, small(), t(10)).unwrap();
    b.push(req(1, 1, 10, 1), t(11)).unwrap();
    assert_eq!(b.next_deadline(), Some(t(12)));
    let batch = b.poll(t(12)).expect("the entry has waited");
    assert_eq!((batch.internal.len(), batch.requests.len()), (1, 1));
}

//! S34A-08: a request id already queued for an account is a duplicate; a queued request can be cancelled.

use super::support::{acct, drain, limits, req, rid, t};
use crate::batcher::{BatchLimits, Batcher, Refused};

#[test]
fn s34a_08_duplicates_and_cancel() {
    let mut b: Batcher<u64> = Batcher::new(BatchLimits::default());
    b.push(req(1, 7, 10, 1), t(0)).unwrap();

    // the same (account, id) again: a duplicate, and nothing changed
    let (queued, deadline, stats) = (b.queued(), b.next_deadline(), b.stats().clone());
    assert_eq!(b.push(req(1, 7, 10, 2), t(1)), Err(Refused::Duplicate));
    assert_eq!(
        (b.queued(), b.next_deadline(), b.stats().clone()),
        (queued, deadline, stats)
    );

    // the same id from another account is another request
    assert_eq!(b.push(req(2, 7, 10, 3), t(1)), Ok(()));
    assert_eq!(b.queued(), 2);

    // cancel removes a queued request, once
    assert!(b.cancel(&acct(1), &rid(7)));
    assert!(!b.cancel(&acct(1), &rid(7)));
    assert!(
        !b.cancel(&acct(3), &rid(7)),
        "an account with nothing queued"
    );
    assert!(!b.cancel(&acct(1), &rid(8)), "an id that was never pushed");
    assert_eq!(b.queued(), 1);
    assert_eq!(b.queued_for(&acct(1)), 0);

    // a cancelled request never appears in a batch
    let payloads: Vec<u64> = drain(&mut b, t(100))
        .into_iter()
        .flat_map(|batch| batch.requests.into_iter().map(|r| r.payload))
        .collect();
    assert_eq!(payloads, [3]);

    // once cancelled (or gone in a batch) the id is free again: the apply side's request id answers a repeat
    assert_eq!(b.push(req(1, 7, 10, 4), t(101)), Ok(()));
    let again = drain(&mut b, t(200));
    assert_eq!(again.len(), 1);
    assert_eq!(
        b.push(req(1, 7, 10, 5), t(201)),
        Ok(()),
        "left in a batch: no longer queued"
    );
}

/// A duplicate is told as a duplicate, not as an overload, even when the account's queue is full: a retry of a request
/// in flight is no overload.
#[test]
fn s34a_08_a_duplicate_at_capacity_is_a_duplicate() {
    let mut b: Batcher<u64> = Batcher::new(limits(2, 100, 1 << 20, 2, 10));
    b.push(req(1, 1, 10, 1), t(0)).unwrap();
    b.push(req(1, 2, 10, 2), t(0)).unwrap();
    assert_eq!(b.push(req(1, 1, 10, 3), t(0)), Err(Refused::Duplicate));
    assert_eq!(
        b.push(req(1, 3, 10, 4), t(0)),
        Err(Refused::Overloaded {
            account_queue_full: true
        })
    );
}

/// Cancelling the oldest request moves the deadline to the next one, and cancelling the last one empties the batcher.
#[test]
fn s34a_08_cancel_moves_the_deadline() {
    let mut b: Batcher<u64> = Batcher::new(BatchLimits::default());
    b.push(req(1, 1, 10, 1), t(0)).unwrap();
    b.push(req(2, 1, 10, 2), t(5)).unwrap();
    assert_eq!(b.next_deadline(), Some(t(2)));
    assert!(b.cancel(&acct(1), &rid(1)));
    assert_eq!(b.next_deadline(), Some(t(7)));
    assert!(b.cancel(&acct(2), &rid(1)));
    assert_eq!(b.next_deadline(), None);
    assert_eq!(b.poll(t(1_000)), None);
    b.check().unwrap();
}

/// A cancel that takes a batch below full makes the batch wait for its deadline again.
#[test]
fn s34a_08_cancel_can_undo_a_full_batch() {
    let mut b: Batcher<u64> = Batcher::new(limits(2, 3, 1 << 20, 10, 10));
    for i in 0..3 {
        b.push(req(1, i, 10, i), t(0)).unwrap();
    }
    assert_eq!(
        b.next_deadline(),
        Some(t(0)),
        "three requests are a full batch of three"
    );
    assert!(b.cancel(&acct(1), &rid(1)));
    assert_eq!(b.poll(t(1)), None);
    assert_eq!(b.next_deadline(), Some(t(2)));
}

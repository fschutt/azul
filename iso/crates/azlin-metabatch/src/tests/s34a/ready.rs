//! S34A-01: a batch is ready when it is full or when the oldest request has waited two milliseconds.

use azlin_proto::units::Millis;

use super::support::{req, t};
use crate::batcher::{BatchLimits, Batcher, FlushReason};

/// planning/architecture.md 2.4 "up to 2 ms or 1,000 requests": 999 requests at t = 0 wait for the deadline, the
/// 1,000th makes the batch due at once, and the two milliseconds count from the OLDEST queued request's arrival.
#[test]
fn s34a_01_a_batch_is_ready_when_full_or_after_two_milliseconds() {
    let defaults = BatchLimits::default();
    assert_eq!(defaults.max_wait(), Millis::new(2));
    assert_eq!(defaults.max_requests(), 1_000);

    // an empty batcher never returns a batch and has no deadline
    let mut empty: Batcher<u64> = Batcher::new(defaults);
    assert_eq!(empty.next_deadline(), None);
    assert_eq!(empty.poll(t(0)), None);
    assert_eq!(empty.poll(t(u64::MAX)), None);

    // 999 requests at t = 0: one millisecond is not two
    let mut b: Batcher<u64> = Batcher::new(defaults);
    for i in 0..999u64 {
        b.push(req((i % 7) as u8, i, 100, i), t(0)).unwrap();
    }
    assert_eq!(b.poll(t(0)), None);
    assert_eq!(b.poll(t(1)), None);
    assert_eq!(b.next_deadline(), Some(t(2)));
    let batch = b
        .poll(t(2))
        .expect("two milliseconds after the oldest arrival");
    assert_eq!(batch.reason, FlushReason::Deadline);
    assert_eq!(batch.requests.len(), 999);
    assert!(batch.internal.is_empty());
    assert_eq!(b.queued(), 0);
    assert_eq!(b.next_deadline(), None);
    assert_eq!(b.poll(t(1_000)), None);

    // the 1,000th request makes a full batch at once, whatever the time
    let mut b: Batcher<u64> = Batcher::new(defaults);
    for i in 0..999u64 {
        b.push(req((i % 7) as u8, i, 100, i), t(0)).unwrap();
    }
    b.push(req(1, 5_000, 100, 999), t(1)).unwrap();
    assert_eq!(b.next_deadline(), Some(t(1)), "a full batch is due at once");
    let batch = b.poll(t(1)).expect("full");
    assert_eq!(batch.reason, FlushReason::Full);
    assert_eq!(batch.requests.len(), 1_000);
    assert_eq!(b.queued(), 0);
}

/// The wait is counted from the OLDEST queued request, not from the last flush and not from the newest request.
#[test]
fn s34a_01_the_two_milliseconds_count_from_the_oldest_arrival() {
    let mut b: Batcher<u64> = Batcher::new(BatchLimits::default());

    // a flush at t = 2 does not start the next wait
    b.push(req(1, 1, 100, 1), t(0)).unwrap();
    let first = b.poll(t(2)).expect("deadline");
    assert_eq!(first.reason, FlushReason::Deadline);
    b.push(req(1, 2, 100, 2), t(5)).unwrap();
    assert_eq!(
        b.poll(t(6)),
        None,
        "4 ms after the last flush, 1 ms after the arrival"
    );
    assert_eq!(b.next_deadline(), Some(t(7)));
    assert_eq!(b.poll(t(7)).expect("deadline").requests.len(), 1);

    // two requests: the older one sets the deadline, `next_deadline` is its arrival + max_wait exactly
    b.push(req(1, 3, 100, 3), t(10)).unwrap();
    b.push(req(2, 4, 100, 4), t(11)).unwrap();
    assert_eq!(b.next_deadline(), Some(t(12)), "10 + 2, not 11 + 2");
    assert_eq!(b.poll(t(11)), None);
    let batch = b
        .poll(t(12))
        .expect("the oldest has waited two milliseconds");
    assert_eq!(batch.requests.len(), 2, "the newer request rides along");
    assert_eq!(b.next_deadline(), None);
}

/// The deadline is a boundary: the poll at the deadline returns the batch, the poll one millisecond before does not.
#[test]
fn s34a_01_the_deadline_is_an_exact_boundary() {
    for wait in [1u64, 2, 5, 40] {
        let limits = super::support::limits(wait, 1_000, 1 << 20, 100, 1_000);
        let mut b: Batcher<u64> = Batcher::new(limits);
        b.push(req(1, 1, 10, 1), t(100)).unwrap();
        assert_eq!(b.next_deadline(), Some(t(100 + wait)));
        assert_eq!(b.poll(t(100 + wait - 1)), None, "wait {wait}");
        assert!(b.poll(t(100 + wait)).is_some(), "wait {wait}");
    }
}

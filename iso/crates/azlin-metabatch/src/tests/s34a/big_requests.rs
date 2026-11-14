//! S34A-05: a request that does not fit what is left of a batch is skipped for it, does not block the others, and is
//! taken first in the next batch; a request above the batch's byte cap is refused at the door.

use azlin_proto::units::ByteSize;

use super::support::{drain, limits, req, t};
use crate::batcher::{Batcher, FlushReason, Refused};

fn payloads(batch: &crate::batcher::Batch<u64>) -> Vec<u64> {
    batch.requests.iter().map(|r| r.payload).collect()
}

/// A request bigger than the room left is skipped, the others behind it go on, and the skipped one leads the next batch.
#[test]
fn s34a_05_a_big_request_is_not_starved_and_does_not_block() {
    // a batch holds 1,000 bytes: accounts 1, 2 and 3 queue 600, 600 and 300
    let mut b: Batcher<u64> = Batcher::new(limits(2, 100, 1_000, 100, 1_000));
    b.push(req(1, 1, 600, 1), t(0)).unwrap();
    b.push(req(2, 1, 600, 2), t(0)).unwrap();
    b.push(req(3, 1, 300, 3), t(0)).unwrap();
    let first = b
        .poll(t(0))
        .expect("1,500 bytes queued are over the batch's 1,000");
    assert_eq!(first.reason, FlushReason::Bytes);
    assert_eq!(
        payloads(&first),
        [1, 3],
        "account 2's 600 bytes do not fit the 400 left; account 3's 300 do"
    );
    assert!(first.request_bytes() <= ByteSize::new(1_000));
    assert_eq!(b.queued(), 1);
    assert_eq!(b.queued_for(&super::support::acct(2)), 1);

    // later small requests of accounts 1 and 3 arrive: the skipped request is FIRST in the next batch with room
    b.push(req(1, 2, 100, 4), t(3)).unwrap();
    b.push(req(3, 2, 100, 5), t(3)).unwrap();
    let second = b.poll(t(3)).expect("the skipped request has waited");
    assert_eq!(
        second.requests.first().map(|r| r.payload),
        Some(2),
        "first, ahead of the ring"
    );
    assert_eq!(
        payloads(&second),
        [2, 4, 5],
        "then the ring goes on from the account served last"
    );
    assert!(second.request_bytes() <= ByteSize::new(1_000));
    assert_eq!(b.queued(), 0);
}

/// A request as big as the whole batch is taken ALONE in the batch after the one that skipped it.
#[test]
fn s34a_05_a_request_as_big_as_a_batch_goes_alone() {
    let mut b: Batcher<u64> = Batcher::new(limits(2, 100, 1_000, 100, 1_000));
    b.push(req(1, 1, 100, 1), t(0)).unwrap();
    b.push(req(2, 1, 1_000, 2), t(0)).unwrap(); // exactly the batch's bytes: accepted
    let first = b
        .poll(t(0))
        .expect("1,100 bytes are over the batch's 1,000");
    assert_eq!(first.reason, FlushReason::Bytes);
    assert_eq!(
        payloads(&first),
        [1],
        "the 1,000 bytes do not fit the 900 left"
    );
    let second = b
        .poll(t(0))
        .expect("a request of 1,000 bytes fills a batch");
    assert_eq!(second.reason, FlushReason::Bytes);
    assert_eq!(payloads(&second), [2], "alone");
    assert_eq!(b.poll(t(100)), None);
}

/// A request above the batch's bytes is refused at `push` and never queued; one that fills the batch exactly is accepted.
#[test]
fn s34a_05_a_request_above_the_batch_is_refused_and_never_queued() {
    let mut b: Batcher<u64> = Batcher::new(limits(2, 100, 1_000, 100, 1_000));
    assert_eq!(b.push(req(1, 1, 1_001, 1), t(0)), Err(Refused::TooBig));
    assert_eq!(b.queued(), 0);
    assert_eq!(b.next_deadline(), None);
    assert_eq!(b.stats().max_queued, 0);
    assert_eq!(b.push(req(1, 1, 1_000, 2), t(0)), Ok(()));
    assert_eq!(b.queued(), 1);
    // the refused request left no trace: the id it carried was free for the next one, and a duplicate that is also too
    // big is refused as too big (the order of the checks)
    assert_eq!(b.push(req(1, 1, 1_001, 3), t(0)), Err(Refused::TooBig));
}

/// A big request competing with a steady flow of small ones is not passed over for ever: it leaves in the batch after
/// the first one that skipped it, and it leaves first.
#[test]
fn s34a_05_a_big_request_among_a_steady_flow_leaves_in_the_second_batch() {
    let mut b: Batcher<u64> = Batcher::new(limits(2, 100, 1_000, 100, 1_000));
    b.push(req(1, 1, 300, 1), t(0)).unwrap();
    b.push(req(2, 1, 300, 2), t(0)).unwrap();
    b.push(req(3, 1, 800, 3), t(0)).unwrap(); // the big one, in the middle of the ring
    b.push(req(4, 1, 300, 4), t(0)).unwrap();
    let first = b
        .poll(t(0))
        .expect("1,700 bytes are over the batch's 1,000");
    assert_eq!(
        payloads(&first),
        [1, 2, 4],
        "the big one did not fit the 400 left when its turn came"
    );
    // the small ones come again, as they do
    b.push(req(1, 2, 300, 5), t(1)).unwrap();
    b.push(req(2, 2, 300, 6), t(1)).unwrap();
    b.push(req(4, 2, 300, 7), t(1)).unwrap();
    let second = b.poll(t(1)).expect("the queue is over the batch's bytes");
    assert_eq!(
        second.requests.first().map(|r| r.payload),
        Some(3),
        "the big one leads"
    );
    assert_eq!(
        payloads(&second),
        [3],
        "800 of 1,000 bytes: no small one fits the 200 left"
    );
    // and the small ones are not lost
    let mut rest: Vec<u64> = drain(&mut b, t(1_000)).iter().flat_map(payloads).collect();
    rest.sort_unstable();
    assert_eq!(rest, [5, 6, 7]);
}

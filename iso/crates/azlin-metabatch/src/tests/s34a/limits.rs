//! S34A-19: the limits are data, each with its section, and a zero limit is refused.

use azlin_proto::units::{ByteSize, Millis};

use super::support::{req, t};
use crate::batcher::{
    BatchLimits, Batcher, FlushReason, Limit, LimitsError, DEFAULT_MAX_BYTES,
    DEFAULT_MAX_QUEUED_PER_ACCOUNT, DEFAULT_MAX_QUEUED_TOTAL, DEFAULT_MAX_REQUESTS,
    DEFAULT_MAX_WAIT, INTERNAL_COST_MAX, INTERNAL_MAX,
};

/// `BatchLimits::default()` is exactly 2 ms and 1,000 requests (planning/architecture.md 2.4 "up to 2 ms or 1,000
/// requests"), a byte cap that every request `entry_fits` lets through fits, and the per-account and total caps of the
/// constants (1.4 rule 4), each constant carrying its section in its doc comment.
#[test]
fn s34a_19_limits_are_data() {
    let d = BatchLimits::default();
    assert_eq!(d.max_wait(), Millis::new(2));
    assert_eq!(d.max_requests(), 1_000);
    assert_eq!(d.max_bytes(), ByteSize::mib(4));
    assert_eq!(d.max_queued_per_account(), 1_000);
    assert_eq!(d.max_queued_total(), 10_000);
    // the constants are the defaults, and nothing else
    assert_eq!(
        d,
        BatchLimits::new(
            DEFAULT_MAX_WAIT,
            DEFAULT_MAX_REQUESTS,
            DEFAULT_MAX_BYTES,
            DEFAULT_MAX_QUEUED_PER_ACCOUNT,
            DEFAULT_MAX_QUEUED_TOTAL
        )
        .unwrap()
    );
    // `entry_fits` lets a request of up to 2,048 chunk refs through, about 1 MB encoded: it must fit an empty batch
    assert!(d.max_bytes() >= ByteSize::mib(1));
    // an account can fill a batch alone and not the whole queue; the queue is a second of the estimated capacity
    assert!(d.max_queued_per_account() <= d.max_queued_total());
    assert!(d.max_queued_total() >= d.max_requests());
    assert_eq!(INTERNAL_MAX, 8);
    assert_eq!(INTERNAL_COST_MAX, ByteSize::kib(64));
}

/// A limit of zero is refused by name; no value of the type holds one, so no divide by zero and no spin.
#[test]
fn s34a_19_a_zero_limit_is_refused() {
    let (wait, requests, bytes, per_account, total) = (
        Millis::new(2),
        1_000u32,
        ByteSize::mib(4),
        1_000u32,
        10_000u32,
    );
    assert!(BatchLimits::new(wait, requests, bytes, per_account, total).is_ok());
    assert_eq!(
        BatchLimits::new(Millis::ZERO, requests, bytes, per_account, total),
        Err(LimitsError::Zero(Limit::Wait))
    );
    assert_eq!(
        BatchLimits::new(wait, 0, bytes, per_account, total),
        Err(LimitsError::Zero(Limit::Requests))
    );
    assert_eq!(
        BatchLimits::new(wait, requests, ByteSize::ZERO, per_account, total),
        Err(LimitsError::Zero(Limit::Bytes))
    );
    assert_eq!(
        BatchLimits::new(wait, requests, bytes, 0, total),
        Err(LimitsError::Zero(Limit::PerAccount))
    );
    assert_eq!(
        BatchLimits::new(wait, requests, bytes, per_account, 0),
        Err(LimitsError::Zero(Limit::Total))
    );
    // the error names the limit as the node's configuration spells it
    let err = BatchLimits::new(wait, 0, bytes, per_account, total).unwrap_err();
    assert_eq!(err.to_string(), "the batch limit max_requests is zero");

    // the smallest limits there are work: one request, one byte, one millisecond, no spin
    let one = BatchLimits::new(Millis::new(1), 1, ByteSize::new(1), 1, 1).unwrap();
    let mut b: Batcher<u64> = Batcher::new(one);
    b.push(req(1, 1, 1, 1), t(0)).unwrap();
    let batch = b.poll(t(0)).expect("one request is a full batch of one");
    assert_eq!(batch.reason, FlushReason::Full);
    assert_eq!(batch.requests.len(), 1);
    assert_eq!(b.poll(t(0)), None);
    assert_eq!(b.next_deadline(), None);
}

//! Helpers of the s34a tests: a seeded generator, builders for requests, limits and times, and small readers of
//! batches.

use azlin_proto::units::{ByteSize, Millis};

use crate::batcher::{Batch, BatchLimits, Batcher};
use crate::queue::{AccountKey, Cost, MonoTime, Request, RequestId};

/// xorshift64 (Marsaglia 2003, shifts 13, 7 and 17): the one seeded generator of this lane, so that a failing seed
/// replays exactly. No `rand`.
pub(super) struct SeededRng(u64);

impl SeededRng {
    pub(super) fn new(seed: u64) -> SeededRng {
        // a different state for every seed, and never zero (xorshift has no way out of zero)
        let mut rng = SeededRng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        for _ in 0..4 {
            rng.next_u64();
        }
        rng
    }

    pub(super) fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// A number below `n` (`n` of at least 1).
    pub(super) fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n.max(1)
    }

    /// True with probability `per_mille` in a thousand.
    pub(super) fn chance(&mut self, per_mille: u64) -> bool {
        self.below(1_000) < per_mille
    }
}

/// The point `ms` milliseconds after the origin.
pub(super) fn t(ms: u64) -> MonoTime {
    MonoTime::from_millis(Millis::new(ms))
}

/// An account whose ring position is `n`: the keys order as the numbers do.
pub(super) fn acct(n: u8) -> AccountKey {
    let mut bytes = [0u8; 16];
    bytes[0] = n;
    AccountKey::from_bytes(bytes)
}

/// The number an account built by [`acct`] came from.
pub(super) fn acct_no(account: &AccountKey) -> u8 {
    account.as_bytes()[0]
}

pub(super) fn rid(n: u64) -> RequestId {
    let mut bytes = [0u8; 16];
    bytes[8..].copy_from_slice(&n.to_be_bytes());
    RequestId::from_bytes(bytes)
}

/// The number a request id built by [`rid`] came from.
pub(super) fn rid_no(id: &RequestId) -> u64 {
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&id.as_bytes()[8..]);
    u64::from_be_bytes(bytes)
}

/// A request of account `account` with id `id`, `cost` bytes and a payload that tells it apart.
pub(super) fn req(account: u8, id: u64, cost: u64, payload: u64) -> Request<u64> {
    Request {
        account: acct(account),
        id: rid(id),
        cost: Cost::of(ByteSize::new(cost)),
        payload,
    }
}

/// Limits with no zero among them, in the units the tests think in.
pub(super) fn limits(
    wait_ms: u64,
    max_requests: u32,
    max_bytes: u64,
    per_account: u32,
    total: u32,
) -> BatchLimits {
    BatchLimits::new(
        Millis::new(wait_ms),
        max_requests,
        ByteSize::new(max_bytes),
        per_account,
        total,
    )
    .expect("limits without a zero")
}

/// Every batch due at `now`, until the batcher answers `None`.
pub(super) fn drain(batcher: &mut Batcher<u64>, now: MonoTime) -> Vec<Batch<u64>> {
    let mut out = Vec::new();
    while let Some(batch) = batcher.poll(now) {
        out.push(batch);
    }
    out
}

/// How many requests of `account` a batch carries.
pub(super) fn count_of(batch: &Batch<u64>, account: u8) -> usize {
    batch
        .requests
        .iter()
        .filter(|r| r.account == acct(account))
        .count()
}

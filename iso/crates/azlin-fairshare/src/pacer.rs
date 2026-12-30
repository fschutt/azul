//! Keeps the accounts to the plan while they send and receive.
//!
//! The node asks before each write to a customer and before each read from him. An upload is slowed by reading later:
//! QUIC lets the other side send only as much as was read.

use std::collections::BTreeMap;

use azlin_proto::units::{ByteSize, Millis, Throughput};

use crate::plan::{Direction, Pace, Plan};

/// A slowed account goes on as soon as it may move what it would move in this time, or all that it wants if that is
/// less. Without it the node would send single bytes.
const PIECE: Millis = Millis::new(10);

/// What may happen now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum Admit {
    /// So many bytes, at most as many as were asked for.
    Go(ByteSize),
    /// None yet. Ask again after this time.
    Wait(Millis),
}

/// All amounts are thousandths of a byte, because a rate per second times a time in milliseconds is just that.
#[derive(Debug, Clone, Copy)]
struct Bucket {
    rate: Throughput,
    level: u128,
    at: Millis,
}

/// One bucket for each account and direction that the plan slows. It fills with the rate of the account and holds as
/// much as comes in one burst, so an account cannot save up for longer than that. There are never more buckets than
/// entries in the plan.
#[derive(Debug)]
pub struct Pacer<K: Ord> {
    burst: Millis,
    plan: Plan<K>,
    buckets: BTreeMap<(K, Direction), Bucket>,
}

impl<K: Ord + Copy> Pacer<K> {
    /// `burst`: usually one tick of the plan. Less than 10 ms counts as 10 ms.
    #[must_use]
    pub fn new(burst: Millis) -> Pacer<K> {
        Pacer {
            burst: burst.max(PIECE),
            plan: Plan::free(),
            buckets: BTreeMap::new(),
        }
    }

    /// The newest plan. Whoever is not slowed any more loses his bucket, and what was in it.
    pub fn follow(&mut self, plan: Plan<K>) {
        self.buckets
            .retain(|(account, direction), _| plan.pace(account, *direction) != Pace::Free);
        self.plan = plan;
    }

    /// How much of `want` may go now. All connections of an account ask with the same `account` and share one bucket.
    pub fn admit(
        &mut self,
        account: &K,
        direction: Direction,
        want: ByteSize,
        now: Millis,
    ) -> Admit {
        let rate = match self.plan.pace(account, direction) {
            Pace::Free => return Admit::Go(want),
            Pace::AtMost(rate) => rate,
        };
        let bucket = self.buckets.entry((*account, direction)).or_insert(Bucket {
            rate,
            level: 0,
            at: now,
        });
        bucket.fill(rate, self.burst, now);
        bucket.take(want)
    }
}

/// What a customer sends in one piece at `rate`, in whole bytes and at least one.
fn piece(rate: Throughput) -> u128 {
    (u128::from(rate.get()) * u128::from(PIECE.get()) / 1000).max(1)
}

impl Bucket {
    fn fill(&mut self, rate: Throughput, burst: Millis, now: Millis) {
        // the time until now still ran with the old rate; a clock that went back adds no time
        let elapsed = now.saturating_sub(self.at);
        self.level += u128::from(self.rate.get()) * u128::from(elapsed.get());
        self.at = self.at.max(now);
        self.rate = rate;
        let holds = (u128::from(rate.get()) * u128::from(burst.get())).max(piece(rate) * 1000);
        self.level = self.level.min(holds);
    }

    fn take(&mut self, want: ByteSize) -> Admit {
        let want = u128::from(want.get());
        let there = self.level / 1000;
        let enough = want.min(piece(self.rate));
        if there < enough {
            let missing = enough * 1000 - self.level;
            let wait = missing.div_ceil(u128::from(self.rate.get()));
            return Admit::Wait(Millis::new(u64::try_from(wait).unwrap_or(u64::MAX)));
        }
        let goes = want.min(there);
        self.level -= goes * 1000;
        // at most `want`, so it fits
        Admit::Go(ByteSize::new(u64::try_from(goes).unwrap_or(u64::MAX)))
    }
}

#[cfg(test)]
#[path = "pacer_test.rs"]
mod tests;

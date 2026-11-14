//! S34A-18: the contract with S9i and S40a: the requests that leave in batches are exactly the requests that were
//! pushed and not refused or cancelled, each once, in an order that keeps every account's own.
//!
//! An oracle written in the test follows every operation of a seeded stream (pushes, cancels, internal entries, polls at
//! advancing times) and checks each answer, each batch and the deadline against what it knows.

use std::collections::{BTreeMap, BTreeSet};

use azlin_proto::units::ByteSize;

use super::support::{acct, acct_no, drain, limits, req, rid, rid_no, t, SeededRng};
use crate::batcher::{Batch, Batcher, FlushReason, Refused, INTERNAL_COST_MAX, INTERNAL_MAX};
use crate::queue::Cost;

/// What the oracle knows of a queued request.
struct Known {
    payload: u64,
    cost: u64,
    arrived: u64,
}

struct Oracle {
    max_requests: u32,
    max_bytes: u64,
    wait: u64,
    per_account: u32,
    total: u32,
    queued: BTreeMap<(u8, u64), Known>,
    /// The leader's own entries waiting: (payload, arrival).
    internal: Vec<(u64, u64)>,
    /// The payloads that left, to catch a request that leaves twice.
    left: BTreeSet<u64>,
    batches: u64,
    left_requests: u64,
    /// The time of the last accepted push: where a full batch's deadline stands.
    last_arrival: u64,
}

impl Oracle {
    fn in_account(&self, account: u8) -> u32 {
        self.queued
            .range((account, 0)..=(account, u64::MAX))
            .count() as u32
    }

    fn queued_bytes(&self) -> u64 {
        self.queued.values().map(|k| k.cost).sum()
    }

    fn oldest(&self) -> Option<u64> {
        self.queued
            .values()
            .map(|k| k.arrived)
            .chain(self.internal.iter().map(|(_, arrived)| *arrived))
            .min()
    }

    fn size_due(&self) -> bool {
        self.queued.len() as u32 >= self.max_requests || self.queued_bytes() >= self.max_bytes
    }

    /// What `push` must answer, by the order of the checks: too big, duplicate, the account's queue, the group's queue.
    fn expect_push(&self, account: u8, id: u64, cost: u64) -> Result<(), Refused> {
        if cost > self.max_bytes {
            Err(Refused::TooBig)
        } else if self.queued.contains_key(&(account, id)) {
            Err(Refused::Duplicate)
        } else if self.in_account(account) >= self.per_account {
            Err(Refused::Overloaded {
                account_queue_full: true,
            })
        } else if self.queued.len() as u32 >= self.total {
            Err(Refused::Overloaded {
                account_queue_full: false,
            })
        } else {
            Ok(())
        }
    }

    /// Why a batch is due at `now`: the order is full, bytes, deadline.
    fn expect_reason(&self, now: u64) -> Option<FlushReason> {
        let oldest = self.oldest()?;
        if self.queued.len() as u32 >= self.max_requests {
            Some(FlushReason::Full)
        } else if self.queued_bytes() >= self.max_bytes {
            Some(FlushReason::Bytes)
        } else if now >= oldest + self.wait {
            Some(FlushReason::Deadline)
        } else {
            None
        }
    }

    /// What `next_deadline` must say.
    fn expect_deadline(&self) -> Option<u64> {
        let oldest = self.oldest()?;
        Some(if self.size_due() {
            self.last_arrival
        } else {
            oldest + self.wait
        })
    }

    /// A batch left: it is what the limits allow, every request in it was queued, each leaves once, an account's requests
    /// keep their order, and nothing that would still have fitted was left behind.
    fn check_batch(&mut self, batch: &Batch<u64>, seed: u64) {
        assert_eq!(
            batch.internal,
            self.internal.iter().map(|(p, _)| *p).collect::<Vec<u64>>(),
            "seed {seed}: every waiting internal entry, in order"
        );
        self.internal.clear();
        assert!(
            batch.requests.len() as u32 <= self.max_requests,
            "seed {seed}: too many requests"
        );
        assert!(
            batch.request_bytes().get() <= self.max_bytes,
            "seed {seed}: too many bytes"
        );

        let mut by_account: BTreeMap<u8, Vec<u64>> = BTreeMap::new();
        for r in &batch.requests {
            let (account, id) = (acct_no(&r.account), rid_no(&r.id));
            let known = self.queued.remove(&(account, id)).unwrap_or_else(|| {
                panic!("seed {seed}: ({account}, {id}) left but was not queued")
            });
            assert_eq!(r.payload, known.payload, "seed {seed}");
            assert_eq!(r.cost.bytes.get(), known.cost, "seed {seed}");
            assert!(
                self.left.insert(r.payload),
                "seed {seed}: payload {} left twice",
                r.payload
            );
            by_account.entry(account).or_default().push(r.payload);
        }
        // an account's requests keep their order, and the batch took the oldest ones
        for (account, payloads) in &by_account {
            assert!(
                payloads.windows(2).all(|w| w[0] < w[1]),
                "seed {seed}: account {account} out of order"
            );
            let newest_taken = payloads.last().copied().unwrap_or(0);
            let oldest_left = self
                .queued
                .range((*account, 0)..=(*account, u64::MAX))
                .map(|(_, k)| k.payload)
                .min();
            if let Some(left_behind) = oldest_left {
                assert!(
                    newest_taken < left_behind,
                    "seed {seed}: account {account} left {left_behind} behind and took {newest_taken}"
                );
            }
        }
        // a batch that is not full stopped because nothing that is left fits what it has room for
        if (batch.requests.len() as u32) < self.max_requests {
            let room = self.max_bytes - batch.request_bytes().get();
            for account in 0..8u8 {
                let front = self
                    .queued
                    .range((account, 0)..=(account, u64::MAX))
                    .map(|(_, k)| k)
                    .min_by_key(|k| k.payload);
                if let Some(front) = front {
                    assert!(
                        front.cost > room,
                        "seed {seed}: a request of {} bytes was left behind with {room} bytes of room",
                        front.cost
                    );
                }
            }
        }
        self.batches += 1;
        self.left_requests += batch.requests.len() as u64;
    }
}

fn run(seed: u64) {
    let mut rng = SeededRng::new(seed);
    let max_requests = 1 + rng.below(8) as u32;
    let max_bytes = 200 + rng.below(800);
    let per_account = 1 + rng.below(6) as u32;
    let total = per_account + rng.below(20) as u32;
    let wait = 1 + rng.below(5);
    let mut b: Batcher<u64> =
        Batcher::new(limits(wait, max_requests, max_bytes, per_account, total));
    let mut o = Oracle {
        max_requests,
        max_bytes,
        wait,
        per_account,
        total,
        queued: BTreeMap::new(),
        internal: Vec::new(),
        left: BTreeSet::new(),
        batches: 0,
        left_requests: 0,
        last_arrival: 0,
    };
    let mut now = 0u64;
    let mut payload = 0u64;

    for _ in 0..300 {
        now += rng.below(3);
        match rng.below(12) {
            0..=5 => {
                let account = rng.below(5) as u8;
                let id = rng.below(10);
                let cost = rng.below(max_bytes + 300);
                payload += 1;
                let expected = o.expect_push(account, id, cost);
                let got = b.push(req(account, id, cost, payload), t(now));
                assert_eq!(
                    got, expected,
                    "seed {seed}: push ({account}, {id}) of {cost} bytes at {now}"
                );
                if got.is_ok() {
                    o.queued.insert(
                        (account, id),
                        Known {
                            payload,
                            cost,
                            arrived: now,
                        },
                    );
                    o.last_arrival = now;
                }
            }
            6 => {
                let (account, id) = (rng.below(5) as u8, rng.below(10));
                let expected = o.queued.remove(&(account, id)).is_some();
                assert_eq!(
                    b.cancel(&acct(account), &rid(id)),
                    expected,
                    "seed {seed}: cancel ({account}, {id})"
                );
            }
            7 => {
                let cost = rng.below(INTERNAL_COST_MAX.get() + 5_000);
                payload += 1;
                let expected = if cost > INTERNAL_COST_MAX.get() {
                    Err(Refused::TooBig)
                } else if o.internal.len() as u32 >= INTERNAL_MAX {
                    Err(Refused::Overloaded {
                        account_queue_full: false,
                    })
                } else {
                    Ok(())
                };
                let got = b.push_internal(payload, Cost::of(ByteSize::new(cost)), t(now));
                assert_eq!(got, expected, "seed {seed}: internal entry of {cost} bytes");
                if got.is_ok() {
                    o.internal.push((payload, now));
                    o.last_arrival = now;
                }
            }
            _ => {
                let deadline = b.next_deadline().map(|d| d.since_origin().get());
                assert_eq!(
                    deadline,
                    o.expect_deadline(),
                    "seed {seed}: next_deadline at {now}"
                );
                let expected = o.expect_reason(now);
                let got = b.poll(t(now));
                assert_eq!(
                    got.as_ref().map(|batch| batch.reason),
                    expected,
                    "seed {seed}: poll at {now}"
                );
                if let Some(batch) = got {
                    o.check_batch(&batch, seed);
                }
            }
        }
        b.check().expect("the batcher's structures agree");
        assert_eq!(b.queued() as usize, o.queued.len(), "seed {seed}");
        assert_eq!(
            b.pending_internal() as usize,
            o.internal.len(),
            "seed {seed}"
        );
    }

    // everything still queued leaves once the deadline has passed, and nothing else
    now += 100;
    while let Some(batch) = b.poll(t(now)) {
        o.check_batch(&batch, seed);
    }
    assert!(
        o.queued.is_empty(),
        "seed {seed}: {} requests never left",
        o.queued.len()
    );
    assert!(o.internal.is_empty(), "seed {seed}");
    assert_eq!(b.queued(), 0);
    assert_eq!(b.pending_internal(), 0);
    assert_eq!(b.next_deadline(), None);
    assert_eq!(b.stats().batches, o.batches, "seed {seed}");
    assert_eq!(b.stats().requests, o.left_requests, "seed {seed}");
    assert_eq!(b.stats().waits.total(), o.left_requests, "seed {seed}");
}

/// 1,000 seeded streams: the batches are exactly the pushes minus the refused and the cancelled.
#[test]
fn s34a_18_property_the_batch_equals_the_sequence_of_pushes() {
    for seed in 0..1_000 {
        run(seed);
    }
}

/// The same property on a stream that never cancels and polls only at the end: the whole queue leaves, each request once.
#[test]
fn s34a_18_a_drained_queue_holds_each_request_exactly_once() {
    let mut b: Batcher<u64> = Batcher::new(limits(2, 7, 1 << 20, 400, 5_000));
    let mut pushed = BTreeSet::new();
    let mut rng = SeededRng::new(18);
    for payload in 0..3_000u64 {
        let account = rng.below(12) as u8;
        if b.push(req(account, payload, 10, payload), t(0)).is_ok() {
            pushed.insert(payload);
        }
    }
    let mut left = BTreeSet::new();
    for batch in drain(&mut b, t(100)) {
        for r in batch.requests {
            assert!(left.insert(r.payload), "a request left twice");
        }
    }
    assert_eq!(left, pushed);
    assert_eq!(pushed.len(), 3_000);
}

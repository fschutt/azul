//! S34A-02, S34A-03 and S34A-04: the round robin over accounts, its cursor and each account's own order.

use std::collections::BTreeSet;

use super::support::{acct, count_of, limits, req, t, SeededRng};
use crate::batcher::{Batcher, FlushReason};

/// planning/architecture.md 2.4 "so one account's 20,000-file commit does not delay another's refresh": account A has
/// 20,000 requests queued, accounts B to F one each, and the first batch carries all five of theirs and
/// `max_requests - 5` of A's, wherever A stands in the ring.
#[test]
fn s34a_02_fairness_round_robin_over_accounts() {
    let others = [10u8, 20, 30, 40, 50];
    for a in [5u8, 25, 99] {
        let mut b: Batcher<u64> = Batcher::new(limits(2, 1_000, 4 << 20, 25_000, 30_000));
        for i in 0..20_000u64 {
            b.push(req(a, i, 100, i), t(0)).unwrap();
        }
        for (n, key) in others.iter().enumerate() {
            b.push(req(*key, 0, 100, 100_000 + n as u64), t(0)).unwrap();
        }
        let first = b.poll(t(0)).expect("20,005 requests are a full batch");
        assert_eq!(first.reason, FlushReason::Full);
        assert_eq!(first.requests.len(), 1_000);
        for key in others {
            assert_eq!(
                count_of(&first, key),
                1,
                "A = {a}: account {key} is in the first batch"
            );
        }
        assert_eq!(count_of(&first, a), 995, "A = {a}");
        // the rest of the commit follows (full batches, then what is left at the deadline), B to F no longer waiting
        let mut rest = 0;
        while let Some(batch) = b.poll(t(2)) {
            assert_eq!(count_of(&batch, a), batch.requests.len());
            rest += batch.requests.len();
        }
        assert_eq!(rest, 20_000 - 995);
    }
}

/// With every account backlogged the service is round robin across batches too: after every batch the totals of any two
/// accounts differ by at most one (a ring that restarted at the lowest key each batch would give the first accounts two
/// more than the last), and the first account of a batch is not always the lowest key.
#[test]
fn s34a_02_the_ring_continues_where_the_last_batch_stopped() {
    let keys = [1u8, 2, 3, 4, 5];
    let mut b: Batcher<u64> = Batcher::new(limits(2, 7, 1 << 20, 1_000, 10_000));
    for key in keys {
        for i in 0..400u64 {
            b.push(req(key, i, 10, i), t(0)).unwrap();
        }
    }
    let mut served = [0usize; 5];
    let mut first_accounts = BTreeSet::new();
    while b.queued() >= 7 {
        let batch = b.poll(t(0)).expect("a full batch");
        assert_eq!(batch.reason, FlushReason::Full);
        assert_eq!(batch.requests.len(), 7);
        first_accounts.insert(batch.requests.first().map(|r| r.account));
        for (total, key) in served.iter_mut().zip(keys) {
            *total += count_of(&batch, key);
        }
        let (low, high) = (served.iter().min(), served.iter().max());
        assert!(
            high.zip(low).is_some_and(|(h, l)| h - l <= 1),
            "totals {served:?} differ by more than one"
        );
    }
    assert!(
        first_accounts.len() > 1,
        "the lowest key is not always first"
    );
}

/// One pass of the property: any two accounts that are both still backlogged after a batch differ by at most one request
/// in that batch (equal costs).
fn balanced_stream(seed: u64) {
    let mut rng = SeededRng::new(seed);
    let accounts = 2 + rng.below(8) as u8;
    let k = 1 + rng.below(6) as u32;
    let mut b: Batcher<u64> = Batcher::new(limits(2, k, 1 << 20, 5_000, 50_000));
    let mut now = 0u64;
    let mut id = 0u64;
    for _step in 0..40 {
        for a in 0..accounts {
            let n = if rng.chance(300) { 0 } else { rng.below(9) };
            for _ in 0..n {
                id += 1;
                b.push(req(a, id, 10, id), t(now)).unwrap();
            }
        }
        now += 2;
        for _ in 0..1 + rng.below(4) {
            let Some(batch) = b.poll(t(now)) else {
                break;
            };
            let rows: Vec<(usize, bool)> = (0..accounts)
                .map(|a| (count_of(&batch, a), b.queued_for(&acct(a)) > 0))
                .collect();
            for (i, (ci, still_i)) in rows.iter().enumerate() {
                for (cj, still_j) in rows.iter().skip(i + 1) {
                    if *still_i && *still_j {
                        assert!(
                            ci.abs_diff(*cj) <= 1,
                            "seed {seed}: two backlogged accounts got {ci} and {cj} requests in one batch of {k}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn s34a_02_property_backlogged_accounts_differ_by_at_most_one_per_batch() {
    for seed in 0..500 {
        balanced_stream(seed);
    }
}

/// An account with a queued request is served within `ceil(accounts / requests per batch)` batches whatever the others
/// do, one of them flooding.
fn no_starvation_stream(seed: u64) {
    let mut rng = SeededRng::new(seed);
    let accounts = 3 + rng.below(8) as u8;
    let k = 1 + rng.below(5) as u32;
    let bound = u32::from(accounts).div_ceil(k);
    let mut b: Batcher<u64> = Batcher::new(limits(2, k, 1 << 20, 100_000, 200_000));
    // batches polled since the account became backlogged; none while it has nothing queued
    let mut waiting: Vec<Option<u32>> = vec![None; usize::from(accounts)];
    let mut now = 0u64;
    let mut id = 0u64;
    for _step in 0..30 {
        for a in 0..accounts {
            let n = if a == 0 {
                20 + rng.below(40)
            } else if rng.chance(400) {
                1 + rng.below(3)
            } else {
                0
            };
            for _ in 0..n {
                id += 1;
                b.push(req(a, id, 10, id), t(now)).unwrap();
            }
            if let Some(w) = waiting.get_mut(usize::from(a)) {
                if n > 0 && w.is_none() {
                    *w = Some(0);
                }
            }
        }
        now += 2;
        while let Some(batch) = b.poll(t(now)) {
            for (a, w) in (0..accounts).zip(waiting.iter_mut()) {
                let Some(before) = *w else {
                    continue;
                };
                let age = before + 1;
                if count_of(&batch, a) > 0 {
                    assert!(
                        age <= bound,
                        "seed {seed}: account {a} waited {age} batches, bound {bound}"
                    );
                    *w = if b.queued_for(&acct(a)) > 0 {
                        Some(0)
                    } else {
                        None
                    };
                } else {
                    assert!(
                        age < bound,
                        "seed {seed}: account {a} was passed over {age} times, bound {bound} (k = {k}, accounts = {accounts})"
                    );
                    *w = Some(age);
                }
            }
        }
    }
}

#[test]
fn s34a_03_no_account_starves() {
    for seed in 0..500 {
        no_starvation_stream(seed);
    }
}

/// An account's requests leave in the order they arrived, across batches, whatever the other accounts do and whether or
/// not a big request was skipped on the way (costs run up to the batch's byte cap, so requests do not fit and are left
/// behind): a refresh then a removal of one account never swap.
fn order_stream(seed: u64) {
    let mut rng = SeededRng::new(seed);
    let k = 1 + rng.below(8) as u32;
    let max_bytes = 100 + rng.below(500);
    let mut b: Batcher<u64> = Batcher::new(limits(2, k, max_bytes, 1_000, 10_000));
    let mut last_left: [u64; 8] = [0; 8];
    let mut now = 0u64;
    let mut payload = 0u64;
    let mut pushed = 0usize;
    let mut left = 0usize;
    for _ in 0..200 {
        now += rng.below(3);
        if rng.chance(700) {
            payload += 1;
            let account = rng.below(6) as u8;
            let cost = 1 + rng.below(max_bytes);
            b.push(req(account, payload, cost, payload), t(now))
                .unwrap();
            pushed += 1;
        } else if let Some(batch) = b.poll(t(now)) {
            for r in &batch.requests {
                let slot = &mut last_left[usize::from(super::support::acct_no(&r.account))];
                assert!(
                    r.payload > *slot,
                    "seed {seed}: an account's requests left out of order"
                );
                *slot = r.payload;
                left += 1;
            }
        }
    }
    now += 1_000;
    while let Some(batch) = b.poll(t(now)) {
        for r in &batch.requests {
            let slot = &mut last_left[usize::from(super::support::acct_no(&r.account))];
            assert!(
                r.payload > *slot,
                "seed {seed}: an account's requests left out of order"
            );
            *slot = r.payload;
            left += 1;
        }
    }
    assert_eq!(left, pushed, "seed {seed}: every request left once");
}

#[test]
fn s34a_04_one_account_keeps_its_order() {
    for seed in 0..500 {
        order_stream(seed);
    }
    // the plan's own example: a refresh then a removal of the same account, with other accounts' requests between
    let mut b: Batcher<u64> = Batcher::new(limits(2, 2, 1 << 20, 100, 1_000));
    b.push(req(7, 1, 10, 1), t(0)).unwrap(); // the refresh
    b.push(req(3, 1, 10, 2), t(0)).unwrap();
    b.push(req(9, 1, 10, 3), t(0)).unwrap();
    b.push(req(7, 2, 10, 4), t(0)).unwrap(); // the removal
    let mut order = Vec::new();
    for batch in super::support::drain(&mut b, t(2)) {
        for r in batch.requests {
            if r.account == acct(7) {
                order.push(r.payload);
            }
        }
    }
    assert_eq!(order, [1, 4]);
}

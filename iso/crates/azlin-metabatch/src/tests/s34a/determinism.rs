//! S34A-09: the same pushes, polls and times give byte-identical batches, whatever order the accounts reached the map in.

use super::support::{limits, req, t, SeededRng};
use crate::batcher::Batcher;

/// One push: the account, the request id and the cost in bytes.
type Push = (u8, u64, u64);

/// What happens in one millisecond-slot: the pushes (account, id, cost) and then one poll.
struct Slot {
    pushes: Vec<Push>,
}

fn script(seed: u64) -> Vec<Slot> {
    let mut rng = SeededRng::new(seed);
    let mut id = 0u64;
    (0..60)
        .map(|_| Slot {
            pushes: (0..rng.below(8))
                .map(|_| {
                    id += 1;
                    (rng.below(9) as u8, id, 1 + rng.below(300))
                })
                .collect(),
        })
        .collect()
}

/// The same pushes of one slot, interleaved differently across accounts: every account's own pushes keep their order.
fn interleave(slot: &Slot, rng: &mut SeededRng) -> Vec<Push> {
    let mut lines: Vec<Vec<Push>> = Vec::new();
    for push in &slot.pushes {
        match lines.iter_mut().find(|line| line[0].0 == push.0) {
            Some(line) => line.push(*push),
            None => lines.push(vec![*push]),
        }
    }
    let mut out = Vec::new();
    while !lines.is_empty() {
        let pick = rng.below(lines.len() as u64) as usize;
        let line = &mut lines[pick];
        out.push(line.remove(0));
        if line.is_empty() {
            lines.remove(pick);
        }
    }
    out
}

/// Runs a script and returns every batch as its `Debug` text, and the statistics at the end.
fn run(script: &[Vec<Push>], k: u32, max_bytes: u64) -> (Vec<String>, String) {
    let mut b: Batcher<u64> = Batcher::new(limits(2, k, max_bytes, 1_000, 10_000));
    let mut out = Vec::new();
    for (ms, pushes) in script.iter().enumerate() {
        let now = 2 * ms as u64;
        for (account, id, cost) in pushes {
            b.push(
                req(*account, *id, *cost, u64::from(*account) * 1_000_000 + *id),
                t(now),
            )
            .unwrap();
        }
        while let Some(batch) = b.poll(t(now)) {
            out.push(format!("{batch:?}"));
        }
    }
    while let Some(batch) = b.poll(t(10_000)) {
        out.push(format!("{batch:?}"));
    }
    (out, format!("{:?}", b.stats()))
}

#[test]
fn s34a_09_determinism() {
    for seed in 0..100 {
        let slots = script(seed);
        let mut rng = SeededRng::new(seed ^ 0xABCD);
        let k = 1 + (seed % 7) as u32;
        let max_bytes = 400 + (seed % 5) * 100;

        // the same sequence twice
        let plain: Vec<Vec<Push>> = slots.iter().map(|s| s.pushes.clone()).collect();
        let (first, first_stats) = run(&plain, k, max_bytes);
        let (second, second_stats) = run(&plain, k, max_bytes);
        assert_eq!(first, second, "seed {seed}");
        assert_eq!(first_stats, second_stats);

        // the same requests reaching the leader in another interleaving across accounts, at the same times: the ring is
        // by account key, not by the order the accounts were first seen, so the batches are the same
        let shuffled: Vec<Vec<Push>> = slots.iter().map(|s| interleave(s, &mut rng)).collect();
        let (other, other_stats) = run(&shuffled, k, max_bytes);
        assert_eq!(
            first, other,
            "seed {seed}: the interleaving across accounts changed the batches"
        );
        assert_eq!(first_stats, other_stats);
    }
}

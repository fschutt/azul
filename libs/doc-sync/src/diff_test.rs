//! The comparison of two lists.

use super::*;
use crate::sim::Rng;

#[test]
fn pairs_are_equal_and_ascend_and_few_are_missed() {
    for seed in 0..500 {
        let mut rng = Rng(seed);
        let a: Vec<u64> = (0..rng.below(30)).map(|_| rng.below(6)).collect();
        let mut b = a.clone();
        let mut edits = 0;
        for _ in 0..rng.below(6) {
            let at = rng.below(b.len() as u64 + 1) as usize;
            if rng.one_in(2) && at < b.len() {
                b.remove(at);
            } else {
                b.insert(at, rng.below(6));
            }
            edits += 1;
        }
        let pairs = matches(&a, &b, |x, y| x == y);
        assert!(pairs.iter().all(|(i, j)| a[*i] == b[*j]));
        assert!(pairs.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 < w[1].1));
        assert!(a.len() + b.len() - 2 * pairs.len() <= edits, "seed {seed}: {a:?} {b:?} {pairs:?}");
        // The gaps and the pairs are everything, once.
        let inside: usize = gaps(&pairs, a.len(), b.len()).iter().map(|((i, j), (k, l))| j - i + l - k).sum();
        assert_eq!(inside + 2 * pairs.len(), a.len() + b.len());
    }
}

#[test]
fn lists_with_nothing_in_common_end_soon() {
    let (a, b): (Vec<u32>, Vec<u32>) = ((0..200_000).collect(), (300_000..500_000).collect());
    assert!(matches(&a, &b, |x, y| x == y).is_empty());
}

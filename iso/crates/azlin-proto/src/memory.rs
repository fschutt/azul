//! Rollback memory (RF20, class K23): a node refuses a replay because it remembers the highest
//! thing it saw (the sticky versions of the control rows, the master generations, the cluster
//! map's epoch, the map keys, the release floor). Such a memory only grows: it is carried to a new
//! home or merged with the memory the other home holds, and it is reset only by an authenticated
//! event. Which copy a node keeps when its state home moves was decided per file by hand, and the
//! hand that forgot lost three of four memory files on a flip-back (REVIEW28 B1-1).
//!
//! A memory is a join-semilattice ([`Monotone`]): merging two copies in any order, in any
//! grouping, any number of times, gives one answer, and no fact either copy held is lost.
//! [`laws`] checks the three laws on samples, so a registered memory file's merge is tested by the
//! same function whatever its format. The state registry of the node (`s3d/state.rs`) takes a
//! `Join` carry that must name such a merge (B30-N-META).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;

/// A value that two copies of a memory merge into: `join` is commutative, associative and
/// idempotent, and its result holds every fact either side held.
pub trait Monotone: Sized {
    /// The least value that is at least `self` and at least `other`.
    #[must_use]
    fn join(self, other: Self) -> Self;
}

/// Whether `a` is at most `b`: joining `b` into `a` changes nothing of `b`.
pub fn at_most<M: Monotone + Clone + PartialEq>(a: &M, b: &M) -> bool {
    a.clone().join(b.clone()) == *b
}

/// The three laws of [`Monotone`] on every pair and triple of `samples` (which should include the
/// empty value, ties, and values a torn file reads as): commutative, associative, idempotent, and
/// the join holds each side. A merge that is "the newer file wins" fails the first.
///
/// # Errors
///
/// A sentence naming the law and the samples it failed on, the first time one did.
pub fn laws<M: Monotone + Clone + PartialEq + Debug>(samples: &[M]) -> Result<(), String> {
    for a in samples {
        if a.clone().join(a.clone()) != *a {
            return Err(format!(
                "not idempotent: {a:?} joined with itself is not itself"
            ));
        }
        for b in samples {
            let ab = a.clone().join(b.clone());
            let ba = b.clone().join(a.clone());
            if ab != ba {
                return Err(format!(
                    "not commutative: {a:?} and {b:?} join to {ab:?} and {ba:?}"
                ));
            }
            if !at_most(a, &ab) || !at_most(b, &ab) {
                return Err(format!(
                    "the join of {a:?} and {b:?} ({ab:?}) loses a fact one side held"
                ));
            }
            for c in samples {
                let left = ab.clone().join(c.clone());
                let right = a.clone().join(b.clone().join(c.clone()));
                if left != right {
                    return Err(format!(
                        "not associative: ({a:?} + {b:?}) + {c:?} = {left:?} but {a:?} + ({b:?} + {c:?}) = {right:?}"
                    ));
                }
            }
        }
    }
    Ok(())
}

/// The highest value seen: a version, a generation, an epoch, a counter. Absent is the bottom
/// (`Option`'s join takes the one that exists).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Highest<T: Ord>(pub T);

impl<T: Ord> Monotone for Highest<T> {
    fn join(self, other: Self) -> Self {
        std::cmp::max(self, other)
    }
}

impl<M: Monotone> Monotone for Option<M> {
    fn join(self, other: Self) -> Self {
        match (self, other) {
            (Some(a), Some(b)) => Some(a.join(b)),
            (a, None) => a,
            (None, b) => b,
        }
    }
}

/// A set of facts that only grow (the files a disk has been seen to fail, the keys a generation
/// vouched for): the union.
impl<T: Ord> Monotone for BTreeSet<T> {
    fn join(mut self, other: Self) -> Self {
        self.extend(other);
        self
    }
}

/// A map of memories, key by key: a key one copy lacks is taken from the other, a key both hold
/// is joined.
impl<K: Ord, V: Monotone> Monotone for BTreeMap<K, V> {
    fn join(mut self, other: Self) -> Self {
        for (k, v) in other {
            let joined = match self.remove(&k) {
                Some(mine) => mine.join(v),
                None => v,
            };
            self.insert(k, joined);
        }
        self
    }
}

/// Bits that only turn on (`smart_seen`: a SMART counter ever reported): the OR.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Seen(pub u64);

impl Monotone for Seen {
    fn join(self, other: Self) -> Self {
        Seen(self.0 | other.0)
    }
}

#[cfg(test)]
#[path = "tests/monotone_laws_tests.rs"]
mod tests;

//! RF20: the laws of a rollback memory, and a harness that can fail them.

use std::collections::{BTreeMap, BTreeSet};

use crate::memory::{at_most, laws, Highest, Monotone, Seen};

#[test]
fn the_highest_value_seen_is_a_memory() {
    let s = [
        Highest(0u64),
        Highest(1),
        Highest(1),
        Highest(7),
        Highest(u64::MAX),
    ];
    assert_eq!(laws(&s), Ok(()));
    assert_eq!(Highest(3u64).join(Highest(9)), Highest(9));
    assert!(at_most(&Highest(3u64), &Highest(9)) && !at_most(&Highest(9u64), &Highest(3)));
    // a tuple orders by its first part and breaks the tie by the second: the marker counter with a
    // deterministic tie-break (B1-13), not the wall clock
    let marks = [
        Highest((0u64, "a")),
        Highest((2, "a")),
        Highest((2, "b")),
        Highest((1, "z")),
    ];
    assert_eq!(laws(&marks), Ok(()));
    assert_eq!(
        Highest((2u64, "a")).join(Highest((2, "b"))),
        Highest((2, "b"))
    );
}

#[test]
fn absent_empty_and_torn_inputs_are_memories_too() {
    let opts = [
        None,
        Some(Highest(0u64)),
        Some(Highest(5)),
        Some(Highest(5)),
    ];
    assert_eq!(laws(&opts), Ok(()));
    assert_eq!(None.join(Some(Highest(2u64))), Some(Highest(2)));
    let sets: Vec<BTreeSet<u64>> = vec![
        BTreeSet::new(),
        [1u64].into(),
        [1u64, 2].into(),
        [3u64].into(),
    ];
    assert_eq!(laws(&sets), Ok(()));
    let joined = sets[1].clone().join(sets[3].clone());
    let want: BTreeSet<u64> = [1u64, 3].into();
    assert_eq!(joined, want);
    let seen = [Seen(0), Seen(0b0101), Seen(0b0011), Seen(u64::MAX)];
    assert_eq!(laws(&seen), Ok(()));
    assert_eq!(Seen(0b0101).join(Seen(0b0011)), Seen(0b0111));
}

#[test]
fn a_map_of_memories_joins_key_by_key_and_loses_no_key() {
    type M = BTreeMap<&'static str, Highest<u64>>;
    let a: M = [("floor", Highest(3)), ("gen", Highest(7))].into();
    let b: M = [("gen", Highest(5)), ("map", Highest(2))].into();
    let both = a.clone().join(b.clone());
    let want: M = [
        ("floor", Highest(3)),
        ("gen", Highest(7)),
        ("map", Highest(2)),
    ]
    .into();
    assert_eq!(both, want);
    let samples = [BTreeMap::new(), a.clone(), b.clone(), both.clone()];
    assert_eq!(laws(&samples), Ok(()));
    assert!(at_most(&a, &both) && at_most(&b, &both) && !at_most(&both, &a));
}

/// "The newer file wins" is not a memory: it is not commutative, and a flip-back that replaces one
/// home's memory with the other's forgets the higher fact (B1-1). The harness says so.
#[test]
fn the_harness_refuses_a_merge_that_is_not_a_join() {
    #[derive(Debug, Clone, PartialEq)]
    struct Newer(u64, &'static str);
    impl Monotone for Newer {
        fn join(self, other: Self) -> Self {
            // the other copy replaces this one when it is newer or equal (ties go to `other`)
            if other.0 >= self.0 {
                other
            } else {
                self
            }
        }
    }
    let samples = [Newer(1, "home-a"), Newer(1, "home-b"), Newer(2, "home-a")];
    let why = laws(&samples).unwrap_err();
    assert!(why.contains("not commutative"), "{why}");

    // commutative and idempotent, but not associative: the average of the two copies
    #[derive(Debug, Clone, PartialEq)]
    struct Mean(u64);
    impl Monotone for Mean {
        fn join(self, other: Self) -> Self {
            Mean((self.0 + other.0).div_ceil(2))
        }
    }
    let why = laws(&[Mean(0), Mean(4), Mean(9)]).unwrap_err();
    assert!(
        why.contains("not associative") || why.contains("loses a fact"),
        "{why}"
    );

    // not idempotent: counting how many copies were merged
    #[derive(Debug, Clone, PartialEq)]
    struct Sum(u64);
    impl Monotone for Sum {
        fn join(self, other: Self) -> Self {
            Sum(self.0 + other.0)
        }
    }
    let why = laws(&[Sum(1)]).unwrap_err();
    assert!(why.contains("not idempotent"), "{why}");
}

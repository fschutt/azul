use azlin_proto::units::ByteSize;

use super::support::{Draw, A};
use crate::headroom::{advice, meta_db_estimate, Advice, Capacity, GroupLoad, PerSecond};

fn load(peak: u64, capacity: u64) -> Advice {
    advice(&GroupLoad {
        group: A,
        peak: PerSecond::new(peak),
        capacity: Capacity::Measured(PerSecond::new(capacity)),
    })
}

/// A group that was measured at 9,000 a second is full at a third of it, and not one request earlier.
#[test]
fn a_third_of_what_was_measured_is_the_line() {
    assert_eq!(load(3_000, 9_000), Advice::Watch);
    assert_eq!(load(3_001, 9_000), Advice::AddGroup);
    assert_eq!(load(1_800, 9_000), Advice::Fine);
    assert_eq!(load(1_801, 9_000), Advice::Watch);
    // no rounding: a third of 10,000 is between two numbers
    assert_eq!(load(3_333, 10_000), Advice::Watch);
    assert_eq!(load(3_334, 10_000), Advice::AddGroup);
    assert_eq!(load(0, 0), Advice::Fine);
    assert_eq!(load(1, 0), Advice::AddGroup);
    assert_eq!(load(u64::MAX, u64::MAX), Advice::AddGroup);
}

/// Nobody is told that all is well because of an estimate.
#[test]
fn a_group_that_was_not_measured_gets_no_advice() {
    for peak in [0, 1, u64::MAX] {
        let load = GroupLoad {
            group: A,
            peak: PerSecond::new(peak),
            capacity: Capacity::NotMeasured,
        };
        assert_eq!(advice(&load), Advice::Unknown);
    }
}

#[test]
fn more_load_never_gives_calmer_advice() {
    let rank = |a: Advice| match a {
        Advice::Fine => 0,
        Advice::Watch => 1,
        Advice::AddGroup => 2,
        Advice::Unknown => panic!("measured"),
    };
    let mut draw = Draw::new(5);
    for _ in 0..500 {
        let capacity = draw.below(100_000);
        let (one, two) = (draw.below(100_000), draw.below(100_000));
        let (low, high) = (one.min(two), one.max(two));
        assert!(
            rank(load(low, capacity)) <= rank(load(high, capacity)),
            "{low} and {high} of {capacity}"
        );
    }
}

/// A petabyte in packs of 4 MiB is about 250 million packs, and 50 GB of rows.
#[test]
fn a_petabyte_has_fifty_gigabytes_of_rows() {
    let packs = 250_000_000;
    let alone = meta_db_estimate(packs, 0, ByteSize::ZERO);
    assert_eq!(alone, ByteSize::gb(50));
    let with = meta_db_estimate(packs, 1_000, ByteSize::mb(3));
    assert_eq!(
        with,
        alone
            .saturating_add(ByteSize::kb(200))
            .saturating_add(ByteSize::mb(3))
    );
    assert_eq!(
        meta_db_estimate(u64::MAX, u64::MAX, ByteSize::mb(1)),
        ByteSize::new(u64::MAX)
    );
}

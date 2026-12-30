use azlin_proto::units::ByteSize;

use super::{water_fill, Demand};
use crate::test_rng::Rng;
use crate::weight::Weight;

fn demand(want: u64, weight: u32) -> Demand {
    Demand {
        want: ByteSize::new(want),
        weight: Weight::new(weight).unwrap(),
    }
}

fn fill(capacity: u64, demands: &[Demand]) -> Vec<u64> {
    water_fill(ByteSize::new(capacity), demands)
        .iter()
        .map(|got| got.get())
        .collect()
}

fn sum(numbers: &[u64]) -> u128 {
    numbers.iter().map(|n| u128::from(*n)).sum()
}

/// A slow way without sorting: in each round everybody who wants no more than his part gets it, until nobody does.
fn slow(capacity: u64, demands: &[Demand]) -> Vec<u64> {
    let mut gets = vec![None; demands.len()];
    let mut left = u128::from(capacity);
    loop {
        let open: Vec<usize> = (0..demands.len()).filter(|i| gets[*i].is_none()).collect();
        let weights: u128 = open
            .iter()
            .map(|i| u128::from(demands[*i].weight.get()))
            .sum();
        let part = |i: usize| u128::from(demands[i].weight.get()) * left;
        let small: Vec<usize> = open
            .iter()
            .copied()
            .filter(|i| u128::from(demands[*i].want.get()) * weights <= part(*i))
            .collect();
        if small.is_empty() {
            let mut over = left - open.iter().map(|i| part(*i) / weights).sum::<u128>();
            for i in open {
                let more = u128::from(over > 0);
                over -= more;
                gets[i] = Some((part(i) / weights + more) as u64);
            }
            return gets.into_iter().map(Option::unwrap).collect();
        }
        for i in small {
            let want = demands[i].want.get();
            gets[i] = Some(want);
            left -= u128::from(want);
        }
    }
}

fn random(rng: &mut Rng) -> (u64, Vec<Demand>) {
    let accounts = 1 + rng.below(300);
    let most = 1 + rng.next() % [100, 1_000_000, u64::MAX / 4][rng.below(3) as usize];
    let demands = (0..accounts)
        .map(|_| demand(rng.below(most), 1 + rng.below(1000) as u32))
        .collect::<Vec<_>>();
    let times = 1 + rng.below(accounts);
    let capacity = rng.below(most.saturating_mul(times));
    (capacity, demands)
}

#[test]
fn f1_whoever_is_alone_gets_everything() {
    assert_eq!(fill(1000, &[demand(5000, 1)]), [1000]);
    assert_eq!(fill(1000, &[demand(400, 1)]), [400]);
    assert_eq!(fill(1000, &[]), [0; 0]);
}

#[test]
fn f4_the_heavy_one_gives_only_what_the_others_need() {
    let mut demands = vec![demand(u64::MAX, 1000)];
    demands.extend((1..=100).map(|n| demand(n, 1000)));
    let gets = fill(1_000_000, &demands);
    assert_eq!(gets[0], 1_000_000 - 5050);
    assert!(gets[1..].iter().copied().eq(1..=100));
}

#[test]
fn f5_it_is_the_same_as_the_slow_way() {
    for seed in 0..2000 {
        let (capacity, demands) = random(&mut Rng(seed));
        let gets = fill(capacity, &demands);
        assert_eq!(gets, slow(capacity, &demands), "seed {seed}");
        let wants: u128 = demands.iter().map(|d| u128::from(d.want.get())).sum();
        assert_eq!(sum(&gets), wants.min(u128::from(capacity)), "seed {seed}");
    }
}

/// The rule itself, without a second way to compute it: whoever has less than he wants has as much for each unit of
/// weight as everybody else, apart from one byte.
#[test]
fn f5_nobody_has_more_while_somebody_wants_it() {
    for seed in 0..500 {
        let (capacity, demands) = random(&mut Rng(seed));
        let gets = fill(capacity, &demands);
        for (i, poor) in demands.iter().enumerate() {
            assert!(gets[i] <= poor.want.get());
            if gets[i] == poor.want.get() {
                continue;
            }
            for (j, rich) in demands.iter().enumerate() {
                let his = u128::from(gets[j].saturating_sub(1)) * u128::from(poor.weight.get());
                let mine = (u128::from(gets[i]) + 1) * u128::from(rich.weight.get());
                assert!(his < mine, "seed {seed}: {j} has more than {i}");
            }
        }
    }
}

#[test]
fn f6_three_times_the_weight_is_three_times_the_part() {
    assert_eq!(
        fill(4000, &[demand(9000, 1), demand(9000, 3)]),
        [1000, 3000]
    );
    assert_eq!(
        fill(4001, &[demand(9000, 1), demand(9000, 3)]),
        [1001, 3000]
    );
}

#[test]
fn f7_equal_wants_get_equal_parts() {
    let demands = vec![demand(100, 1000); 7];
    assert_eq!(fill(350, &demands), [50; 7]);
    assert_eq!(fill(353, &demands), [51, 51, 51, 50, 50, 50, 50]);
}

/// Whoever wants more never loses by it and never gives to another. More room never takes away from anybody. Each
/// time apart from one byte of rounding.
#[test]
fn f8_wanting_more_and_having_more_room_go_one_way() {
    for seed in 0..500 {
        let mut rng = Rng(seed);
        let (capacity, mut demands) = random(&mut rng);
        let before = fill(capacity, &demands);
        for (small, big) in before
            .iter()
            .zip(fill(capacity.saturating_mul(2), &demands))
        {
            assert!(big + 1 >= *small, "seed {seed}");
        }
        let who = rng.below(demands.len() as u64) as usize;
        demands[who].want = demands[who].want.saturating_mul(3);
        for (i, after) in fill(capacity, &demands).into_iter().enumerate() {
            if i == who {
                assert!(after + 1 >= before[i], "seed {seed}");
            } else {
                assert!(after <= before[i] + 1, "seed {seed}");
            }
        }
    }
}

#[test]
fn f12_the_highest_numbers_do_not_wrap() {
    let mut demands = vec![demand(u64::MAX, Weight::MOST); 65_536];
    let gets = fill(u64::MAX, &demands);
    assert_eq!(sum(&gets), u128::from(u64::MAX));
    assert!(gets.iter().all(|got| got.abs_diff(u64::MAX / 65_536) <= 1));

    demands[7] = demand(3, 1);
    let gets = fill(u64::MAX, &demands);
    assert_eq!(gets[7], 3);
    assert_eq!(sum(&gets), u128::from(u64::MAX));
}

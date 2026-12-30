//! Who gets how much of something that is too small for all.
//!
//! The picture is water that is poured into glasses of different height, all standing in one basin: the level rises for
//! all of them, a small glass is full first, and what is left goes on to the bigger ones. So whoever wants less than
//! his part gets all that he wants, and the others share the rest.

use azlin_proto::units::ByteSize;

use crate::weight::Weight;

/// What one account would like to have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Demand {
    pub want: ByteSize,
    pub weight: Weight,
}

/// Shares `capacity` among `demands` and answers in their order.
///
/// - Nobody gets more than he wants.
/// - Whoever gets less than he wants has at least as much for each unit of his weight as everybody else (apart from
///   one byte).
/// - The sum is exactly the smaller one of `capacity` and all wants together, so not a byte is left lying while
///   somebody wants it.
///
/// Example, with equal weights: 100 for the wants 10, 200 and 50 gives 10, 45 and 45.
#[must_use]
pub fn water_fill(capacity: ByteSize, demands: &[Demand]) -> Vec<ByteSize> {
    // the smallest glass first: want / weight, compared without a division
    let mut order: Vec<(usize, &Demand)> = demands.iter().enumerate().collect();
    order.sort_by(|(at, a), (bt, b)| {
        let left = u128::from(a.want.get()) * u128::from(b.weight.get());
        let right = u128::from(b.want.get()) * u128::from(a.weight.get());
        left.cmp(&right).then(at.cmp(bt))
    });
    let mut weights: u128 = demands.iter().map(|d| u128::from(d.weight.get())).sum();
    let mut left = u128::from(capacity.get());

    // Everybody who wants no more than his part of what is left gets it. After him the parts of the others are bigger
    // or the same, so nobody has to be asked twice.
    let mut full = 0;
    let mut gets = vec![ByteSize::ZERO; demands.len()];
    for (at, demand) in &order {
        let want = u128::from(demand.want.get());
        let weight = u128::from(demand.weight.get());
        if want * weights > weight * left {
            break;
        }
        if let Some(slot) = gets.get_mut(*at) {
            *slot = demand.want;
        }
        left -= want;
        weights -= weight;
        full += 1;
    }

    // The others share what is left by their weights. Each part is rounded down, and the bytes that are over, fewer
    // than there are accounts, go one by one to those who came first in `demands`.
    let mut rest: Vec<(usize, &Demand)> = order.split_off(full);
    rest.sort_by_key(|(at, _)| *at);
    let mut over = left;
    for (at, demand) in &rest {
        let part = u128::from(demand.weight.get()) * left / weights.max(1);
        over -= part;
        if let Some(slot) = gets.get_mut(*at) {
            // a part of `capacity`, so it fits
            *slot = ByteSize::new(u64::try_from(part).unwrap_or(u64::MAX));
        }
    }
    for (at, _) in &rest {
        if over == 0 {
            break;
        }
        if let Some(slot) = gets.get_mut(*at) {
            *slot = slot.saturating_add(ByteSize::new(1));
            over -= 1;
        }
    }
    gets
}

#[cfg(test)]
#[path = "waterfill_test.rs"]
mod tests;

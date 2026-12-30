//! How big the part of an account is, compared with the others.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

/// Two accounts with the weights 1000 and 3000 share a full line one to three.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Weight(NonZeroU32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a weight is a number from 1 to {most}, not {asked}", most = Weight::MOST)]
pub struct WeightError {
    pub asked: u32,
}

impl Weight {
    /// What everybody has, as long as his plan says no other number.
    pub const EQUAL: Weight = Weight(match NonZeroU32::new(1000) {
        Some(n) => n,
        None => NonZeroU32::MIN,
    });
    pub const MOST: u32 = 1_000_000;

    pub const fn new(asked: u32) -> Result<Weight, WeightError> {
        match NonZeroU32::new(asked) {
            Some(n) if asked <= Weight::MOST => Ok(Weight(n)),
            Some(_) | None => Err(WeightError { asked }),
        }
    }

    #[must_use]
    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

/// So many of 1000.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Permille(u16);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a share is 0 to 1000 of 1000, not {asked}")]
pub struct PermilleError {
    pub asked: u16,
}

impl Permille {
    pub const fn new(asked: u16) -> Result<Permille, PermilleError> {
        if asked > 1000 {
            return Err(PermilleError { asked });
        }
        Ok(Permille(asked))
    }

    /// For the numbers that stand in the code. More than 1000 count as 1000.
    pub(crate) const fn fixed(n: u16) -> Permille {
        Permille(if n > 1000 { 1000 } else { n })
    }

    #[must_use]
    pub const fn get(self) -> u16 {
        self.0
    }

    pub(crate) fn of(self, n: u64) -> u64 {
        // at most `n`, so it fits
        u64::try_from(u128::from(n) * u128::from(self.0) / 1000).unwrap_or(n)
    }
}

/// Where the weight of an account comes from.
pub trait WeightOf<K> {
    fn weight(&self, account: &K) -> Weight;
}

impl<K, F: Fn(&K) -> Weight> WeightOf<K> for F {
    fn weight(&self, account: &K) -> Weight {
        self(account)
    }
}

/// The weights of the plans that are sold. A plan that is not in the table has the weight that everybody has, never
/// more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanWeights<P: Ord>(BTreeMap<P, Weight>);

impl<P: Ord> PlanWeights<P> {
    #[must_use]
    pub fn new(plans: BTreeMap<P, Weight>) -> PlanWeights<P> {
        PlanWeights(plans)
    }

    #[must_use]
    pub fn of(&self, plan: &P) -> Weight {
        match self.0.get(plan) {
            Some(weight) => *weight,
            None => Weight::EQUAL,
        }
    }
}

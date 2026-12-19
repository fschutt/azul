//! Amounts in millionths of the account's currency.

use std::fmt;

/// Millionths of one unit of the account's currency (1.00 USD = 1_000_000).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Micros(pub u64);

/// Which way a text of an amount rounds when it shows fewer decimals than six.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Round {
    /// Charges and costs: the text is at least the amount.
    Up,
    /// Balances: the text is at most the amount.
    Down,
}

/// Micro-units in one unit.
pub const PER_UNIT: u64 = 1_000_000;

impl Micros {
    pub const ZERO: Micros = Micros(0);

    /// Whole units (5 -> 5.00).
    #[must_use]
    pub fn units(units: u64) -> Option<Micros> {
        units.checked_mul(PER_UNIT).map(Micros)
    }

    #[must_use]
    pub fn checked_add(self, other: Micros) -> Option<Micros> {
        self.0.checked_add(other.0).map(Micros)
    }

    #[must_use]
    pub fn checked_sub(self, other: Micros) -> Option<Micros> {
        self.0.checked_sub(other.0).map(Micros)
    }

    #[must_use]
    pub fn saturating_sub(self, other: Micros) -> Micros {
        Micros(self.0.saturating_sub(other.0))
    }

    /// An amount in the currency's smallest unit (cents for USD, `digits` = 2) as micro-units;
    /// `None` above six digits or on overflow.
    #[must_use]
    pub fn from_minor(amount: u64, digits: u32) -> Option<Micros> {
        let scale = 10u64.checked_pow(6u32.checked_sub(digits)?)?;
        amount.checked_mul(scale).map(Micros)
    }

    /// The amount in the currency's smallest unit, rounded as `round` says.
    #[must_use]
    pub fn to_minor(self, digits: u32, round: Round) -> u64 {
        let scale = 10u64.pow(6u32.saturating_sub(digits.min(6)));
        match round {
            Round::Down => self.0 / scale,
            Round::Up => self.0.div_ceil(scale),
        }
    }

    /// The amount with `decimals` digits after the point (at most six), rounded as `round` says:
    /// `Micros(12_300).text(4, Round::Up)` is `0.0123`.
    #[must_use]
    pub fn text(self, decimals: u32, round: Round) -> String {
        let decimals = decimals.min(6);
        let minor = self.to_minor(decimals, round);
        if decimals == 0 {
            return minor.to_string();
        }
        let scale = 10u64.pow(decimals);
        format!("{}.{:0width$}", minor / scale, minor % scale, width = decimals as usize)
    }

    /// Two decimals when they show the amount whole, else four (a run's cost of 0.0123).
    #[must_use]
    pub fn short(self, round: Round) -> String {
        if self.0 % 10_000 == 0 || self.0 >= 100 * PER_UNIT {
            self.text(2, round)
        } else {
            self.text(4, round)
        }
    }
}

impl fmt::Display for Micros {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text(6, Round::Down))
    }
}

#[cfg(test)]
#[path = "amount_test.rs"]
mod tests;

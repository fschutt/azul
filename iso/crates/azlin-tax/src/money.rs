//! Cents, the VAT inside a gross price, and the number formats the returns and DATEV want
//! (TAX-PLAN.md §5).

use serde::{Deserialize, Serialize};

/// Euro cents. Negative for reversals. The books are kept in euros (§ 22 UStG), so every amount
/// of this crate is one; an amount in another currency is a [`Money`].
pub type Cents = i64;

/// An amount in the minor unit of a named currency (ARCH27 RF8, K8-13): the currency travels with
/// the amount, so amounts in two currencies are never added, and one is never printed in another
/// currency's name (`payments` showed every amount as euros, a PLN refund too).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Money {
    /// In the currency's minor unit (cents, grosze; yen have none). Negative for reversals.
    pub minor: i64,
    /// The ISO 4217 code, upper case.
    pub currency: String,
}

impl Money {
    /// `minor` units of `currency` (any case; an empty one is the euro, as old rows without a
    /// currency are).
    pub fn new(minor: i64, currency: &str) -> Money {
        let c = currency.trim().to_ascii_uppercase();
        Money {
            minor,
            currency: if c.is_empty() { "EUR".into() } else { c },
        }
    }

    /// Euro cents.
    pub fn eur(cents: Cents) -> Money {
        Money::new(cents, "EUR")
    }

    /// The sum of two amounts of one currency; none when the currencies differ or it overflows.
    #[must_use]
    pub fn checked_add(&self, other: &Money) -> Option<Money> {
        if self.currency != other.currency {
            return None;
        }
        Some(Money {
            minor: self.minor.checked_add(other.minor)?,
            currency: self.currency.clone(),
        })
    }

    /// `EUR 4.99`, `PLN -21.50`, `JPY 1000`: the code and the amount in its own decimals.
    #[must_use]
    pub fn text(&self) -> String {
        format!(
            "{} {}",
            self.currency,
            azul_pay_methods::currency::decimal_text(self.minor, &self.currency)
        )
    }
}

/// The amounts of `items` summed per currency, the currencies in order; a sum past i64 stays at
/// its end.
pub fn totals<I: IntoIterator<Item = Money>>(items: I) -> Vec<Money> {
    let mut by: std::collections::BTreeMap<String, i64> = std::collections::BTreeMap::new();
    for m in items {
        let t = by.entry(m.currency).or_insert(0);
        *t = t.saturating_add(m.minor);
    }
    by.into_iter()
        .map(|(currency, minor)| Money { minor, currency })
        .collect()
}

/// A tax rate in parts per million of the price (ARCH27 RF8, K8-10): 7.25 % is 72,500, 6.625 %
/// is 66,250, 9.975 % is 99,750. A rate per mille holds one decimal of a percent, so 7.25 % was
/// 7.3 % and 9.975 % was 10 %; the EU's VAT rates all are whole per mille, which the books keep.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Rate(u32);

impl Rate {
    /// `n` parts per million.
    #[must_use]
    pub const fn ppm(n: u32) -> Rate {
        Rate(n)
    }

    /// `n` per mille.
    #[must_use]
    pub const fn per_mille(n: u32) -> Rate {
        Rate(n.saturating_mul(1000))
    }

    /// A rate written in percent (`7.25`), to the nearest part per million; none for one that is
    /// not a number from 0 to 100.
    #[must_use]
    pub fn from_percent(percent: f64) -> Option<Rate> {
        if !percent.is_finite() || !(0.0..=100.0).contains(&percent) {
            return None;
        }
        Some(Rate((percent * 10_000.0).round() as u32))
    }

    #[must_use]
    pub const fn get_ppm(self) -> u32 {
        self.0
    }

    /// The rate per mille when it is a whole number of per mille (what the books and the checkout
    /// charge in); none for one that is not (7.25 %), never a rounded one.
    #[must_use]
    pub const fn as_per_mille(self) -> Option<u32> {
        if self.0.is_multiple_of(1000) {
            Some(self.0 / 1000)
        } else {
            None
        }
    }

    /// `7.25`, `20`, `9.975`: the rate in percent, no trailing zeros.
    #[must_use]
    pub fn percent_text(self) -> String {
        let whole = self.0 / 10_000;
        let frac = self.0 % 10_000;
        if frac == 0 {
            return whole.to_string();
        }
        let digits = format!("{frac:04}");
        format!("{whole}.{}", digits.trim_end_matches('0'))
    }
}

/// A gross amount split into its net and its VAT (`gross = net + vat`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Split {
    pub gross: Cents,
    pub net: Cents,
    pub vat: Cents,
}

/// `num / den` rounded half away from zero (commercial rounding, symmetric for negatives).
#[must_use]
pub fn div_round(num: i128, den: i128) -> i128 {
    if den == 0 {
        return 0;
    }
    let (num, den) = if den < 0 { (-num, -den) } else { (num, den) };
    let r = (num.abs() * 2 + den) / (2 * den);
    if num < 0 {
        -r
    } else {
        r
    }
}

/// The VAT inside `gross` at `permille`: `gross x rate / (1000 + rate)`, rounded to the cent.
#[must_use]
pub fn vat_in_gross(gross: Cents, permille: u32) -> Cents {
    let rate = i128::from(permille);
    div_round(i128::from(gross) * rate, 1000 + rate) as Cents
}

/// `gross` split at `permille` (TAX-PLAN.md §5): the VAT rounded, the net the rest.
#[must_use]
pub fn split_gross(gross: Cents, permille: u32) -> Split {
    let vat = vat_in_gross(gross, permille);
    Split {
        gross,
        net: gross - vat,
        vat,
    }
}

/// `49.90`, `-0.83`: a point and two decimals (the BZSt's OSS CSV, the JSON documents).
#[must_use]
pub fn euros(c: Cents) -> String {
    let sign = if c < 0 { "-" } else { "" };
    let a = c.unsigned_abs();
    format!("{sign}{}.{:02}", a / 100, a % 100)
}

/// `49,90`: the decimal comma of the DATEV format, unsigned (DATEV carries the sign as S / H).
#[must_use]
pub fn euros_comma(c: Cents) -> String {
    let a = c.unsigned_abs();
    format!("{},{:02}", a / 100, a % 100)
}

/// Whole euros, the cents dropped (the UStVA's taxable amounts are "volle Euro").
#[must_use]
pub fn whole_euros(c: Cents) -> i64 {
    c / 100
}

/// A rate with two decimals and a point: 255 per mille is `25.50` (the OSS CSV).
#[must_use]
pub fn rate_text(permille: u32) -> String {
    format!("{}.{}0", permille / 10, permille % 10)
}

/// A rate with two decimals and a comma: `20,00` (DATEV's "EU-Steuersatz").
#[must_use]
pub fn rate_text_comma(permille: u32) -> String {
    rate_text(permille).replace('.', ",")
}

#[cfg(test)]
#[path = "tests/money_tests.rs"]
mod tests;

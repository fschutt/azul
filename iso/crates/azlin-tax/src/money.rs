//! Cents, the VAT inside a gross price, and the number formats the returns and DATEV want
//! (TAX-PLAN.md §5).

use serde::{Deserialize, Serialize};

/// Euro cents. Negative for reversals.
pub type Cents = i64;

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

//! The returns, from the journal (TAX-PLAN.md §9): the UStVA's Kennzahlen, the OSS return and its
//! BZSt CSV, the ZM lines, the totals the thresholds count, and a summary by month and country.
//!
//! A return's VAT is computed from the period's summed gross per country and rate (the gross
//! method, § 63 (3) Nr. 1 UStDV; TAX-PLAN.md §5), not from the sum of the single splits; each line
//! also carries the booked VAT so the difference is visible.

use serde::Serialize;

use crate::booking;
use crate::country::{self, Country};
use crate::day::{Day, Month, Period, Quarter};
use crate::journal::{Entry, Kind, Scheme};
use crate::money::{self, Cents};
use crate::threshold::YearTotals;

/// The UStVA of a period (the 2026 form, BMF letter of 2025-12-29).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Ustva {
    pub period: Period,
    /// Kz 81: sales at 19 %, the net in whole euros.
    pub kz81_euros: i64,
    /// The tax the form computes on Kz 81.
    pub kz81_tax_cents: Cents,
    /// German sales at another rate (none today): `(rate, net cents, tax cents)`, for the advisor.
    pub other_rates: Vec<(u32, Cents, Cents)>,
    /// Kz 45: not taxable here - OSS sales (their net) and sales outside the EU.
    pub kz45_euros: i64,
    /// Kz 21: services to EU businesses by reverse charge.
    pub kz21_euros: i64,
    /// Kz 66: input VAT (given; from the cost invoices).
    pub kz66_cents: Cents,
    /// Kz 39: the special prepayment credited (given; in the year's last return).
    pub kz39_cents: Cents,
    /// Kz 83: what remains to pay (negative: a refund).
    pub kz83_cents: Cents,
    /// The VAT the journal booked on the German sales, to compare with the form's.
    pub booked_vat_cents: Cents,
    pub entries: usize,
}

/// The UStVA of `period` from `entries`; `input_vat` (Kz 66) and `special_prepayment` (Kz 39) come
/// from the bookkeeping.
#[must_use]
pub fn ustva(
    entries: &[Entry],
    period: Period,
    input_vat: Cents,
    special_prepayment: Cents,
) -> Ustva {
    let _ = (entries, money::whole_euros(0));
    Ustva {
        period,
        kz81_euros: 0,
        kz81_tax_cents: 0,
        other_rates: Vec::new(),
        kz45_euros: 0,
        kz21_euros: 0,
        kz66_cents: input_vat,
        kz39_cents: special_prepayment,
        kz83_cents: 0,
        booked_vat_cents: 0,
        entries: 0,
    }
}

/// One line of the OSS return's Part 2: a member state and a rate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OssLine {
    pub country: Country,
    pub rate_permille: u32,
    pub gross_cents: Cents,
    pub net_cents: Cents,
    pub vat_cents: Cents,
    /// The sum of the entries' own VAT (the gross method's difference to it is rounding).
    pub booked_vat_cents: Cents,
    pub entries: usize,
}

/// A correction of an earlier quarter (Part 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OssCorrection {
    pub country: Country,
    pub period: Quarter,
    /// The change of that quarter's VAT for that member state (negative for reversals).
    pub delta_vat_cents: Cents,
    /// What was declared for it so far (the CSV needs it); `None` when unknown.
    pub declared_before_cents: Option<Cents>,
    pub corrected_cents: Option<Cents>,
}

/// A member state's balance (Part 4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OssBalance {
    pub country: Country,
    pub vat_cents: Cents,
}

/// The OSS return of a quarter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OssReturn {
    pub quarter: Quarter,
    pub lines: Vec<OssLine>,
    pub corrections: Vec<OssCorrection>,
    pub balances: Vec<OssBalance>,
    /// Part 5: the sum of the positive balances, the amount to pay.
    pub total_vat_cents: Cents,
    /// Nothing sold and nothing corrected: a nil return is still due.
    pub nil: bool,
}

/// The VAT declared for a member state and quarter so far: the filed return's line plus every
/// correction filed for it since (`tax_filings`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Declared {
    pub country: Country,
    pub quarter: Quarter,
    pub vat_cents: Cents,
}

/// The OSS return of `quarter` from `entries` and what was declared before.
#[must_use]
pub fn oss(entries: &[Entry], quarter: Quarter, declared: &[Declared]) -> OssReturn {
    let _ = (entries, declared);
    OssReturn {
        quarter,
        lines: Vec::new(),
        corrections: Vec::new(),
        balances: Vec::new(),
        total_vat_cents: 0,
        nil: true,
    }
}

/// The BZSt portal's import file (CSV `#v2.0`, TAX-PLAN.md §9): `1,<country>` and its `2,...`
/// lines, then the `6,...` corrections. An error says why it can't be written (a correction
/// without the figures filed before, a negative line).
pub fn oss_csv(r: &OssReturn) -> Result<String, String> {
    let _ = (r, country::oss_code(Country::DE));
    Ok(String::new())
}

/// A ZM line: an EU business's VAT ID and our net services to it in the quarter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ZmLine {
    pub vat_id: String,
    pub net_cents: Cents,
    pub entries: usize,
}

/// The ZM lines of `quarter`: reverse-charge entries by VAT ID.
#[must_use]
pub fn zm(entries: &[Entry], quarter: Quarter) -> Vec<ZmLine> {
    let _ = (entries, quarter);
    Vec::new()
}

/// The cross-border EU B2C totals of `year` and the year before (the thresholds' count,
/// [`booking::cross_border_net`]).
#[must_use]
pub fn threshold_totals(entries: &[Entry], year: i64) -> YearTotals {
    let _ = (entries, year, booking::cross_border_net);
    YearTotals::default()
}

/// The net sales per country outside the EU VAT area between `from` and `to` (for the non-EU
/// thresholds, [`crate::foreign`]), by country.
#[must_use]
pub fn non_eu_sales(entries: &[Entry], from: Day, to: Day) -> Vec<(Country, Cents)> {
    let _ = (entries, from, to);
    Vec::new()
}

/// Every booked net between `from` and `to` (Switzerland's worldwide turnover).
#[must_use]
pub fn turnover(entries: &[Entry], from: Day, to: Day) -> Cents {
    let _ = (entries, from, to);
    0
}

/// Sums by month.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MonthSum {
    pub month: Month,
    pub gross_cents: Cents,
    pub net_cents: Cents,
    pub vat_cents: Cents,
    pub sales: usize,
    pub reversals: usize,
}

/// Sums by country and scheme.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CountrySum {
    pub country: Country,
    pub scheme: Scheme,
    pub gross_cents: Cents,
    pub net_cents: Cents,
    pub vat_cents: Cents,
    pub sales: usize,
    pub reversals: usize,
}

/// A period's bookings at a glance (`finance summary`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub from: Day,
    pub to: Day,
    pub months: Vec<MonthSum>,
    pub countries: Vec<CountrySum>,
    pub gross_cents: Cents,
    pub net_cents: Cents,
    pub vat_cents: Cents,
    pub sales: usize,
    pub reversals: usize,
    /// Entries whose evidence resolution needs the advisor's look (TAX-PLAN.md §3).
    pub review: usize,
    /// Entries with an item naming another country.
    pub conflicts: usize,
}

/// The bookings between `from` and `to`, by month and by country (the entries' own amounts).
#[must_use]
pub fn summary(entries: &[Entry], from: Day, to: Day) -> Summary {
    let _ = (entries, Kind::Sale);
    Summary {
        from,
        to,
        months: Vec::new(),
        countries: Vec::new(),
        gross_cents: 0,
        net_cents: 0,
        vat_cents: 0,
        sales: 0,
        reversals: 0,
        review: 0,
        conflicts: 0,
    }
}

#[cfg(test)]
#[path = "tests/returns_tests.rs"]
mod tests;

//! The filing calendar (TAX-PLAN.md §9): the UStVA on the 10th after its period (a month later
//! with the Dauerfristverlängerung), moved to the next working day (§ 108 (3) AO); the OSS return
//! and its payment at the end of the month after the quarter, never moved; the ZM on the 25th day
//! after the quarter; the annual VAT return on 31 July of the following year.

use serde::Serialize;

use crate::day::{self, Day, Month, Period, Quarter};

/// A return.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Filing {
    Ustva,
    Oss,
    Zm,
    AnnualVat,
}

/// One deadline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Deadline {
    pub filing: Filing,
    pub period: Period,
    pub due: Day,
    /// The legal date fell on a weekend or holiday and moved to the next working day.
    pub moved: bool,
    /// What the operator does (for the GUI and the text).
    pub note: &'static str,
}

/// Which returns are due, and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct FilingSettings {
    /// Monthly UStVA (else quarterly).
    pub ustva_monthly: bool,
    /// The one-month extension (Dauerfristverlängerung).
    pub extension: bool,
    /// Registered for the OSS.
    pub oss: bool,
    /// Reverse-charge sales to EU businesses happen (the ZM).
    pub zm: bool,
}

/// The UStVA of `period` (a month or a quarter): `(due, moved)`.
#[must_use]
pub fn ustva_due(period: Period, extension: bool) -> (Day, bool) {
    let _ = (period, extension, Month::new(1970, 1));
    (Day(0), false)
}

/// The OSS return and payment of `q`: the last day of the following month, never moved.
#[must_use]
pub fn oss_due(q: Quarter) -> Day {
    let _ = q;
    Day(0)
}

/// The ZM of `q`: the 25th day after the quarter, `(due, moved)`.
#[must_use]
pub fn zm_due(q: Quarter) -> (Day, bool) {
    let _ = q;
    (Day(0), false)
}

/// The annual VAT return of `year` when the business files it itself: 31 July of the following
/// year, `(due, moved)`.
#[must_use]
pub fn annual_vat_due(year: i64) -> (Day, bool) {
    let _ = (year, day::next_working_day(Day(0)));
    (Day(0), false)
}

/// Every deadline due from `today` on within about 13 months, earliest first.
#[must_use]
pub fn upcoming(today: Day, s: &FilingSettings) -> Vec<Deadline> {
    let _ = (today, s);
    Vec::new()
}

#[cfg(test)]
#[path = "tests/deadlines_tests.rs"]
mod tests;

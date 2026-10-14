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
    let mut m: Month = period.last_day().month().next();
    if extension {
        m = m.next();
    }
    moved(Day::from_ymd(m.year, m.month, 10))
}

/// The legal day, or the next working day after it (§ 108 (3) AO), and whether it moved.
fn moved(legal: Day) -> (Day, bool) {
    let due = day::next_working_day(legal);
    (due, due != legal)
}

/// The OSS return and payment of `q`: the last day of the following month, never moved.
#[must_use]
pub fn oss_due(q: Quarter) -> Day {
    q.last_day().month().next().last_day()
}

/// The ZM of `q`: the 25th day after the quarter, `(due, moved)`.
#[must_use]
pub fn zm_due(q: Quarter) -> (Day, bool) {
    moved(q.last_day().plus(25))
}

/// The annual VAT return of `year` when the business files it itself: 31 July of the following
/// year, `(due, moved)`.
#[must_use]
pub fn annual_vat_due(year: i64) -> (Day, bool) {
    moved(Day::from_ymd(year + 1, 7, 31))
}

/// Every deadline due from `today` on within about 13 months, earliest first.
#[must_use]
pub fn upcoming(today: Day, s: &FilingSettings) -> Vec<Deadline> {
    let horizon = today.plus(400);
    let mut out = Vec::new();
    let mut add =
        |filing: Filing, period: Period, (due, moved): (Day, bool), note: &'static str| {
            if today <= due && due <= horizon {
                out.push(Deadline {
                    filing,
                    period,
                    due,
                    moved,
                    note,
                });
            }
        };
    let mut quarters = Vec::new();
    let mut q = Quarter::new(today.year() - 1, today.quarter().q);
    for _ in 0..9 {
        quarters.push(q);
        q = q.next();
    }
    if s.ustva_monthly {
        let mut m = Month::new(today.year() - 1, today.month().month);
        for _ in 0..26 {
            let p = Period::Month(m);
            add(Filing::Ustva, p, ustva_due(p, s.extension), NOTE_USTVA);
            m = m.next();
        }
    } else {
        for &q in &quarters {
            let p = Period::Quarter(q);
            add(Filing::Ustva, p, ustva_due(p, s.extension), NOTE_USTVA);
        }
    }
    for &q in &quarters {
        let p = Period::Quarter(q);
        if s.oss {
            add(Filing::Oss, p, (oss_due(q), false), NOTE_OSS);
        }
        if s.zm {
            add(Filing::Zm, p, zm_due(q), NOTE_ZM);
        }
    }
    for year in today.year() - 1..=today.year() + 1 {
        let p = Period::Year(year);
        add(Filing::AnnualVat, p, annual_vat_due(year), NOTE_ANNUAL);
    }
    out.sort_by_key(|d| (d.due, d.filing));
    out
}

const NOTE_USTVA: &str =
    "Mein ELSTER, Umsatzsteuer-Voranmeldung: type the Kennzahlen azctl shows, then pay Kz 83";
const NOTE_OSS: &str =
    "BZSt online portal: upload the OSS CSV and submit; transfer the total with \
                        the return's reference number so that it arrives by this day";
const NOTE_ZM: &str = "BZSt online portal: the Zusammenfassende Meldung with the ZM lines";
const NOTE_ANNUAL: &str = "the annual VAT return: the tax advisor, or Mein ELSTER";

#[cfg(test)]
#[path = "tests/deadlines_tests.rs"]
mod tests;

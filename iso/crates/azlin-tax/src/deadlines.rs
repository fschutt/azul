//! The filing calendar (TAX-PLAN.md §9): the UStVA on the 10th after its period (a month later
//! with the Dauerfristverlängerung), moved to the next working day (§ 108 (3) AO); the OSS return
//! and its payment at the end of the month after the quarter, never moved; the ZM on the 25th day
//! after the quarter; the annual VAT return on 31 July of the following year. For a company also
//! the year's statements: drawn up within six months (§ 264 (1) Satz 4 HGB, a small company),
//! adopted by the shareholders within eleven (§ 42a (2) GmbHG), deposited within twelve (§ 325
//! (1a) HGB), the corporate and trade tax returns with the E-Bilanz by 31 July (§ 149 (2) AO, when
//! filed without an advisor), and once, right after founding, the Transparenzregister entry (§ 20
//! GwG).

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
    /// The corporate tax return (KSt 1) with the E-Bilanz.
    CorporateTax,
    /// The trade tax return (GewSt 1 A).
    TradeTax,
    /// Drawing up the annual statements.
    AnnualStatements,
    /// The shareholders adopt them (Feststellung).
    Adoption,
    /// Depositing them with the Unternehmensregister (Hinterlegung).
    Deposit,
    /// The one-time entry of the beneficial owners in the Transparenzregister.
    Transparency,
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
    /// A company (UG, GmbH): the annual statements, their deposit, the corporate and trade tax.
    pub company: bool,
    /// The day the company was registered: the Transparenzregister entry follows at once.
    pub founded: Option<Day>,
}

/// How soon a deadline is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Urgency {
    /// More than two weeks away.
    Upcoming,
    /// Within two weeks, or today.
    Soon,
    /// Past.
    Overdue,
}

/// The days before a deadline its reminder turns urgent.
pub const SOON_DAYS: azlin_proto::units::Days = azlin_proto::units::Days::new(14);

/// How urgent a deadline on `due` is on `today`.
#[must_use]
pub fn urgency(today: Day, due: Day) -> Urgency {
    let left = due.0 - today.0;
    if left < 0 {
        Urgency::Overdue
    } else if left <= SOON_DAYS.to_i64() {
        Urgency::Soon
    } else {
        Urgency::Upcoming
    }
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
        // a company's years start with its founding
        let existed = s.founded.is_none_or(|f| year >= f.year());
        if s.company && existed {
            let returns = annual_vat_due(year);
            add(Filing::CorporateTax, p, returns, NOTE_CORPORATE);
            add(Filing::TradeTax, p, returns, NOTE_TRADE);
            let fixed = |m: u32, d: u32| (Day::from_ymd(year + 1, m, d), false);
            add(Filing::AnnualStatements, p, fixed(6, 30), NOTE_STATEMENTS);
            add(Filing::Adoption, p, fixed(11, 30), NOTE_ADOPTION);
            add(Filing::Deposit, p, fixed(12, 31), NOTE_DEPOSIT);
        }
    }
    // the entry stays on the list, overdue or not, until it is recorded as done
    if let Some(founded) = s.founded.filter(|_| s.company) {
        out.push(Deadline {
            filing: Filing::Transparency,
            period: Period::Year(founded.year()),
            due: founded.plus(14),
            moved: false,
            note: NOTE_TRANSPARENCY,
        });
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
const NOTE_ANNUAL: &str =
    "the annual VAT return: azctl prepares the figures, Mein ELSTER or ERiC sends them";
const NOTE_CORPORATE: &str =
    "the corporate tax return (KSt 1) and the E-Bilanz: azctl prepares both; ERiC or Mein ELSTER";
const NOTE_TRADE: &str = "the trade tax return (GewSt 1 A): azctl prepares the figures";
const NOTE_STATEMENTS: &str =
    "draw up the annual statements: `azctl finance yearend --post` closes the books";
const NOTE_ADOPTION: &str =
    "the shareholders adopt the statements (a dated resolution) and decide the use of the result";
const NOTE_DEPOSIT: &str =
    "deposit the balance sheet with the Unternehmensregister (`azctl finance deposit`)";
const NOTE_TRANSPARENCY: &str =
    "enter the beneficial owners in the Transparenzregister (transparenzregister.de), then \
     record it as done";

#[cfg(test)]
#[path = "tests/deadlines_tests.rs"]
mod tests;

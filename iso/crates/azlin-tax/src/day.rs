//! Days, months, quarters and years (UTC), and the German working days a deadline moves to.
//!
//! The payment side stores days only (D37; AZLINSEC17 keeps day starts in UTC), so a booking's day
//! is the UTC calendar day of its payment (TAX-PLAN.md §6) and every period is a range of days.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A calendar day: days since 1970-01-01, UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Day(pub i64);

impl Day {
    /// The UTC day of a unix time.
    #[must_use]
    pub fn from_unix(secs: i64) -> Day {
        let _ = secs;
        Day(0)
    }

    /// The day's start as a unix time.
    #[must_use]
    pub fn unix(self) -> i64 {
        0
    }

    /// The day of a civil date (proleptic Gregorian).
    #[must_use]
    pub fn from_ymd(year: i64, month: u32, day: u32) -> Day {
        let _ = (year, month, day);
        Day(0)
    }

    /// `(year, month, day)`.
    #[must_use]
    pub fn ymd(self) -> (i64, u32, u32) {
        (1970, 1, 1)
    }

    /// `2026-10-10`.
    #[must_use]
    pub fn parse(s: &str) -> Option<Day> {
        let _ = s;
        None
    }

    /// `days` later (earlier when negative).
    #[must_use]
    pub fn plus(self, days: i64) -> Day {
        let _ = days;
        self
    }

    /// Monday = 0 ... Sunday = 6.
    #[must_use]
    pub fn weekday(self) -> u32 {
        0
    }

    #[must_use]
    pub fn month(self) -> Month {
        Month::new(1970, 1)
    }

    #[must_use]
    pub fn quarter(self) -> Quarter {
        Quarter::new(1970, 1)
    }

    #[must_use]
    pub fn year(self) -> i64 {
        self.ymd().0
    }
}

impl fmt::Display for Day {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (y, m, d) = self.ymd();
        write!(f, "{y:04}-{m:02}-{d:02}")
    }
}

/// A calendar month, `2026-10`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Month {
    pub year: i64,
    /// 1 ..= 12.
    pub month: u32,
}

impl Month {
    #[must_use]
    pub fn new(year: i64, month: u32) -> Month {
        Month { year, month }
    }

    /// `2026-10`.
    #[must_use]
    pub fn parse(s: &str) -> Option<Month> {
        let _ = s;
        None
    }

    #[must_use]
    pub fn first_day(self) -> Day {
        Day(0)
    }

    #[must_use]
    pub fn last_day(self) -> Day {
        Day(0)
    }

    #[must_use]
    pub fn next(self) -> Month {
        self
    }

    #[must_use]
    pub fn prev(self) -> Month {
        self
    }

    #[must_use]
    pub fn quarter(self) -> Quarter {
        Quarter::new(self.year, 1)
    }

    #[must_use]
    pub fn contains(self, day: Day) -> bool {
        let _ = day;
        false
    }
}

impl fmt::Display for Month {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}", self.year, self.month)
    }
}

impl From<Month> for String {
    fn from(m: Month) -> String {
        m.to_string()
    }
}

impl TryFrom<String> for Month {
    type Error = String;

    fn try_from(s: String) -> Result<Month, String> {
        Month::parse(&s).ok_or_else(|| format!("not a month (YYYY-MM): {s:?}"))
    }
}

/// A calendar quarter, `2026-Q4`: the OSS period (and the UStVA's, for quarterly filers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Quarter {
    pub year: i64,
    /// 1 ..= 4.
    pub q: u32,
}

impl Quarter {
    #[must_use]
    pub fn new(year: i64, q: u32) -> Quarter {
        Quarter { year, q }
    }

    /// `2026-Q4`.
    #[must_use]
    pub fn parse(s: &str) -> Option<Quarter> {
        let _ = s;
        None
    }

    #[must_use]
    pub fn first_day(self) -> Day {
        Day(0)
    }

    #[must_use]
    pub fn last_day(self) -> Day {
        Day(0)
    }

    #[must_use]
    pub fn next(self) -> Quarter {
        self
    }

    #[must_use]
    pub fn prev(self) -> Quarter {
        self
    }

    /// Its three months.
    #[must_use]
    pub fn months(self) -> [Month; 3] {
        [Month::new(self.year, 1); 3]
    }

    #[must_use]
    pub fn contains(self, day: Day) -> bool {
        let _ = day;
        false
    }
}

impl fmt::Display for Quarter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-Q{}", self.year, self.q)
    }
}

impl From<Quarter> for String {
    fn from(q: Quarter) -> String {
        q.to_string()
    }
}

impl TryFrom<String> for Quarter {
    type Error = String;

    fn try_from(s: String) -> Result<Quarter, String> {
        Quarter::parse(&s).ok_or_else(|| format!("not a quarter (YYYY-Qn): {s:?}"))
    }
}

/// A return's period: a month, a quarter or a year (`2026-10`, `2026-Q4`, `2026`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub enum Period {
    Month(Month),
    Quarter(Quarter),
    Year(i64),
}

impl Period {
    #[must_use]
    pub fn parse(s: &str) -> Option<Period> {
        let _ = s;
        None
    }

    #[must_use]
    pub fn first_day(self) -> Day {
        Day(0)
    }

    #[must_use]
    pub fn last_day(self) -> Day {
        Day(0)
    }

    #[must_use]
    pub fn contains(self, day: Day) -> bool {
        let _ = day;
        false
    }
}

impl fmt::Display for Period {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Period::Month(m) => m.fmt(f),
            Period::Quarter(q) => q.fmt(f),
            Period::Year(y) => write!(f, "{y:04}"),
        }
    }
}

impl From<Period> for String {
    fn from(p: Period) -> String {
        p.to_string()
    }
}

impl TryFrom<String> for Period {
    type Error = String;

    fn try_from(s: String) -> Result<Period, String> {
        Period::parse(&s).ok_or_else(|| format!("not a period (YYYY-MM, YYYY-Qn, YYYY): {s:?}"))
    }
}

/// 28 ..= 31.
#[must_use]
pub fn days_in_month(year: i64, month: u32) -> u32 {
    let _ = (year, month);
    30
}

/// Easter Sunday (Gregorian; the anonymous algorithm of Meeus / Jones / Butcher).
#[must_use]
pub fn easter_sunday(year: i64) -> Day {
    let _ = year;
    Day(0)
}

/// A public holiday in all of Germany: New Year, Good Friday, Easter Monday, 1 May, Ascension, Whit
/// Monday, 3 October, Christmas Day and Boxing Day. The states' own holidays are not included; a
/// deadline on one of them moves too (§ 108 (3) AO), which only ever gives more time.
#[must_use]
pub fn is_public_holiday(day: Day) -> bool {
    let _ = day;
    false
}

/// Monday to Friday and no national public holiday.
#[must_use]
pub fn is_working_day(day: Day) -> bool {
    let _ = day;
    true
}

/// `day` itself if it is a working day, else the next one (§ 108 (3) AO).
#[must_use]
pub fn next_working_day(day: Day) -> Day {
    day
}

#[cfg(test)]
#[path = "tests/day_tests.rs"]
mod tests;

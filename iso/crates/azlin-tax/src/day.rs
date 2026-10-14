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
        Day(secs.div_euclid(86_400))
    }

    /// The day's start as a unix time.
    #[must_use]
    pub fn unix(self) -> i64 {
        self.0 * 86_400
    }

    /// The day of a civil date (proleptic Gregorian).
    #[must_use]
    pub fn from_ymd(year: i64, month: u32, day: u32) -> Day {
        Day(days_from_civil(year, month, day))
    }

    /// `(year, month, day)`.
    #[must_use]
    pub fn ymd(self) -> (i64, u32, u32) {
        civil_from_days(self.0)
    }

    /// `2026-10-10`.
    #[must_use]
    pub fn parse(s: &str) -> Option<Day> {
        let s = s.trim();
        let b = s.as_bytes();
        if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
            return None;
        }
        let year = number(s.get(0..4)?)?;
        let month = u32::try_from(number(s.get(5..7)?)?).ok()?;
        let day = u32::try_from(number(s.get(8..10)?)?).ok()?;
        if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
            return None;
        }
        Some(Day::from_ymd(year, month, day))
    }

    /// `days` later (earlier when negative).
    #[must_use]
    pub fn plus(self, days: i64) -> Day {
        Day(self.0 + days)
    }

    /// Monday = 0 ... Sunday = 6.
    #[must_use]
    pub fn weekday(self) -> u32 {
        // 1970-01-01 was a Thursday
        (self.0 + 3).rem_euclid(7) as u32
    }

    #[must_use]
    pub fn month(self) -> Month {
        let (y, m, _) = self.ymd();
        Month::new(y, m)
    }

    #[must_use]
    pub fn quarter(self) -> Quarter {
        self.month().quarter()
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
        let s = s.trim();
        let b = s.as_bytes();
        if b.len() != 7 || b[4] != b'-' {
            return None;
        }
        let year = number(s.get(0..4)?)?;
        let month = u32::try_from(number(s.get(5..7)?)?).ok()?;
        if !(1..=12).contains(&month) {
            return None;
        }
        Some(Month::new(year, month))
    }

    #[must_use]
    pub fn first_day(self) -> Day {
        Day::from_ymd(self.year, self.month, 1)
    }

    #[must_use]
    pub fn last_day(self) -> Day {
        Day::from_ymd(self.year, self.month, days_in_month(self.year, self.month))
    }

    #[must_use]
    pub fn next(self) -> Month {
        if self.month >= 12 {
            Month::new(self.year + 1, 1)
        } else {
            Month::new(self.year, self.month + 1)
        }
    }

    #[must_use]
    pub fn prev(self) -> Month {
        if self.month <= 1 {
            Month::new(self.year - 1, 12)
        } else {
            Month::new(self.year, self.month - 1)
        }
    }

    #[must_use]
    pub fn quarter(self) -> Quarter {
        Quarter::new(self.year, (self.month.clamp(1, 12) - 1) / 3 + 1)
    }

    #[must_use]
    pub fn contains(self, day: Day) -> bool {
        self.first_day() <= day && day <= self.last_day()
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
        let s = s.trim();
        let b = s.as_bytes();
        if b.len() != 7 || b[4] != b'-' || !matches!(b[5], b'Q' | b'q') {
            return None;
        }
        let year = number(s.get(0..4)?)?;
        let q = u32::try_from(number(s.get(6..7)?)?).ok()?;
        if !(1..=4).contains(&q) {
            return None;
        }
        Some(Quarter::new(year, q))
    }

    #[must_use]
    pub fn first_day(self) -> Day {
        self.months()[0].first_day()
    }

    #[must_use]
    pub fn last_day(self) -> Day {
        self.months()[2].last_day()
    }

    #[must_use]
    pub fn next(self) -> Quarter {
        if self.q >= 4 {
            Quarter::new(self.year + 1, 1)
        } else {
            Quarter::new(self.year, self.q + 1)
        }
    }

    #[must_use]
    pub fn prev(self) -> Quarter {
        if self.q <= 1 {
            Quarter::new(self.year - 1, 4)
        } else {
            Quarter::new(self.year, self.q - 1)
        }
    }

    /// Its three months.
    #[must_use]
    pub fn months(self) -> [Month; 3] {
        let first = (self.q.clamp(1, 4) - 1) * 3 + 1;
        [
            Month::new(self.year, first),
            Month::new(self.year, first + 1),
            Month::new(self.year, first + 2),
        ]
    }

    #[must_use]
    pub fn contains(self, day: Day) -> bool {
        self.first_day() <= day && day <= self.last_day()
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
        let s = s.trim();
        if s.len() == 4 {
            return number(s).map(Period::Year);
        }
        Quarter::parse(s)
            .map(Period::Quarter)
            .or_else(|| Month::parse(s).map(Period::Month))
    }

    #[must_use]
    pub fn first_day(self) -> Day {
        match self {
            Period::Month(m) => m.first_day(),
            Period::Quarter(q) => q.first_day(),
            Period::Year(y) => Day::from_ymd(y, 1, 1),
        }
    }

    #[must_use]
    pub fn last_day(self) -> Day {
        match self {
            Period::Month(m) => m.last_day(),
            Period::Quarter(q) => q.last_day(),
            Period::Year(y) => Day::from_ymd(y, 12, 31),
        }
    }

    #[must_use]
    pub fn contains(self, day: Day) -> bool {
        self.first_day() <= day && day <= self.last_day()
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
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// A Gregorian leap year.
#[must_use]
pub fn is_leap_year(year: i64) -> bool {
    (year.rem_euclid(4) == 0 && year.rem_euclid(100) != 0) || year.rem_euclid(400) == 0
}

/// Easter Sunday (Gregorian; the anonymous algorithm of Meeus / Jones / Butcher).
#[must_use]
pub fn easter_sunday(year: i64) -> Day {
    let a = year.rem_euclid(19);
    let b = year.div_euclid(100);
    let c = year.rem_euclid(100);
    let d = b / 4;
    let e = b % 4;
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let i = c / 4;
    let k = c % 4;
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let n = h + l - 7 * m + 114;
    Day::from_ymd(year, (n / 31) as u32, (n % 31 + 1) as u32)
}

/// A public holiday in all of Germany: New Year, Good Friday, Easter Monday, 1 May, Ascension, Whit
/// Monday, 3 October, Christmas Day and Boxing Day. The states' own holidays are not included; a
/// deadline on one of them moves too (§ 108 (3) AO), which only ever gives more time.
#[must_use]
pub fn is_public_holiday(day: Day) -> bool {
    let (year, month, d) = day.ymd();
    if matches!((month, d), (1, 1) | (5, 1) | (10, 3) | (12, 25) | (12, 26)) {
        return true;
    }
    // Good Friday, Easter Monday, Ascension, Whit Monday
    let easter = easter_sunday(year).0;
    [-2, 1, 39, 50]
        .iter()
        .any(|offset| day.0 == easter + offset)
}

/// Monday to Friday and no national public holiday.
#[must_use]
pub fn is_working_day(day: Day) -> bool {
    day.weekday() < 5 && !is_public_holiday(day)
}

/// `day` itself if it is a working day, else the next one (§ 108 (3) AO).
#[must_use]
pub fn next_working_day(day: Day) -> Day {
    let mut d = day;
    while !is_working_day(d) {
        d = d.plus(1);
    }
    d
}

/// A number of ASCII digits only (no sign, no spaces).
fn number(s: &str) -> Option<i64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// Civil date from days since 1970-01-01 (Howard Hinnant's algorithm, as in azlin-proto's time).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Days since 1970-01-01 from a civil date.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let mp = if m > 2 { m - 3 } else { m + 9 } as u64;
    let doy = (153 * mp + 2) / 5 + d as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

#[cfg(test)]
#[path = "tests/day_tests.rs"]
mod tests;

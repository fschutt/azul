//! Repeat rules: the part of iCalendar's RRULE (RFC 5545, 3.3.10) that AzCalendar writes and
//! reads, and the dates a rule makes. Moved here from AzCalendar's `rrule.rs`;
//! a to-do's repeat ([`crate::repeat`]) turns into one.
//!
//! An event file keeps its rule as RRULE text (`"repeat": "FREQ=WEEKLY;BYDAY=WE"`), so the file,
//! an .ics export and an .ics import all say the same thing. The subset:
//!
//! - `FREQ` = `DAILY`, `WEEKLY`, `MONTHLY` or `YEARLY`. There is no `SECONDLY` / `MINUTELY` /
//!   `HOURLY`: an event is on a day, at its times.
//! - `INTERVAL`, and `COUNT` or `UNTIL` (a date, or a date-time whose date is taken).
//! - `BYDAY`: weekdays (`MO,WE`) for any rule, or nth weekdays (`2TU`, `-1FR`) in a month
//!   (`MONTHLY`, or `YEARLY` with `BYMONTH`) or in a year (`YEARLY` alone).
//! - `BYMONTHDAY` (1 to 31, or -1 to -31 from the end), `BYMONTH` (1 to 12), `WKST`.
//!
//! Anything else (`BYSETPOS`, `BYWEEKNO`, `BYYEARDAY`, `BYHOUR`, ...) is [`RuleError::Unsupported`]:
//! an import keeps the event's first date and says why.
//!
//! The first date is the event's own day (`DTSTART`), always; the rule makes the ones after it.
//! `COUNT` counts that first date too. Exceptions (`EXDATE`) are taken out afterwards and do not
//! give a date back (RFC 5545, 3.8.5.1). A day a rule names that does not exist (the 31st in a
//! 30-day month, 29 February in a common year) is skipped, not moved.

use std::{
    collections::{HashMap, HashSet},
    hash::Hash,
};

use chrono::{Datelike, Duration, NaiveDate, Weekday};

use crate::{
    dates::{
        days_in_month, month_message_id, shift_month, start_of_week, weekday_code,
        weekday_from_code, weekday_message_id,
    },
    said::{Said, SaidArg},
};

/// How often a rule repeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

/// A weekday in `BYDAY`: every such weekday (`nth == 0`), or the nth one (`2TU`, `-1FR`) of the
/// month or the year.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ByDay {
    pub nth: i8,
    pub weekday: Weekday,
}

impl ByDay {
    /// Every `weekday`.
    #[must_use]
    pub const fn every(weekday: Weekday) -> ByDay {
        ByDay { nth: 0, weekday }
    }

    /// The `nth` `weekday` (negative: from the end).
    #[must_use]
    pub const fn nth(nth: i8, weekday: Weekday) -> ByDay {
        ByDay { nth, weekday }
    }
}

/// When a rule stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RepeatEnd {
    Never,
    /// After this many dates, the first one included.
    Count(u32),
    /// On or before this day.
    Until(NaiveDate),
}

/// A repeat rule.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Rule {
    pub freq: Freq,
    /// Every `interval` days / weeks / months / years (at least 1).
    pub interval: u32,
    pub end: RepeatEnd,
    pub by_day: Vec<ByDay>,
    pub by_month_day: Vec<i8>,
    pub by_month: Vec<u32>,
    /// The day a week starts on, for `WEEKLY` with an interval (`WKST`, Monday by default).
    pub week_start: Weekday,
}

/// Why a rule's text is not a rule this AzCalendar keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleError {
    /// There is no `FREQ`.
    NoFreq,
    /// A part that does not parse: `INTERVAL=0`, `BYDAY=XX`, `COUNT=many`.
    BadPart(String),
    /// A part this subset does not have: `FREQ=HOURLY`, `BYSETPOS=-1`.
    Unsupported(String),
}

impl std::fmt::Display for RuleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RuleError::NoFreq => write!(f, "the repeat rule has no FREQ"),
            RuleError::BadPart(part) => write!(f, "the repeat rule's {part:?} does not parse"),
            RuleError::Unsupported(part) => {
                write!(f, "the repeat rule's {part:?} is not supported")
            }
        }
    }
}

/// No rule looks further than this many of its periods (a daily rule from the year 1 asked
/// about the year 9999), so a nonsense rule cannot hang the view.
const MAX_PERIODS: i64 = 200_000;

/// The most periods of a rule with a `COUNT` whose dates have to be counted one by one from the first: fifty years of every day.
const COUNTED_PERIODS_MAX: i64 = 20_000;

/// The most characters of a rule's part that an error repeats: it is said in the window.
const PART_SAID_MAX: usize = 80;

/// The entries of a list of a rule (`MO,WE`), each once, in their order; `None` when one of them is not read. An entry that stands
/// there twice says nothing new, and a list with two million times the first of the month would be gone through for each day that a
/// calendar shows.
fn each_once<T: Copy + Eq + Hash>(list: &str, read: impl Fn(&str) -> Option<T>) -> Option<Vec<T>> {
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    for entry in list.split(',') {
        let entry = read(entry)?;
        if seen.insert(entry) {
            entries.push(entry);
        }
    }
    Some(entries)
}

/// `2TU`, `-1FR`, `MO`.
fn parse_by_day(text: &str) -> Option<ByDay> {
    let text = text.trim();
    let split = text.len().checked_sub(2)?;
    if !text.is_char_boundary(split) {
        return None;
    }
    let (number, code) = text.split_at(split);
    let weekday = weekday_from_code(code)?;
    let nth = if number.is_empty() {
        0
    } else {
        let n: i8 = number.trim_start_matches('+').parse().ok()?;
        if n == 0 || !(-53..=53).contains(&n) {
            return None;
        }
        n
    };
    Some(ByDay { nth, weekday })
}

/// `20261231`, or the date of `20261231T235959` / `20261231T235959Z`.
pub fn parse_basic_date(text: &str) -> Option<NaiveDate> {
    let digits = text.get(..8)?;
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let rest = &text[8..];
    if !(rest.is_empty() || rest.starts_with('T')) {
        return None;
    }
    NaiveDate::parse_from_str(digits, "%Y%m%d").ok()
}

/// The days of `weekday` from `from` to `to` (inclusive), in order.
fn weekdays_between(from: NaiveDate, to: NaiveDate, weekday: Weekday) -> Vec<NaiveDate> {
    let mut day = from + Duration::days(i64::from(weekday.days_since(from.weekday())));
    let mut out = Vec::new();
    while day <= to {
        out.push(day);
        day += Duration::days(7);
    }
    out
}

/// The `nth` of `days` (negative: from the end), as BYDAY counts.
fn pick_nth(days: &[NaiveDate], nth: i8) -> Option<NaiveDate> {
    if nth > 0 {
        days.get(usize::try_from(nth - 1).ok()?).copied()
    } else {
        let back = usize::try_from(-i16::from(nth)).ok()?;
        days.len()
            .checked_sub(back)
            .and_then(|i| days.get(i))
            .copied()
    }
}

impl Rule {
    /// A rule repeating every `freq` forever, from its event's own day.
    #[must_use]
    pub fn new(freq: Freq) -> Rule {
        Rule {
            freq,
            interval: 1,
            end: RepeatEnd::Never,
            by_day: Vec::new(),
            by_month_day: Vec::new(),
            by_month: Vec::new(),
            week_start: Weekday::Mon,
        }
    }

    /// Every `interval` periods.
    #[must_use]
    pub fn with_interval(mut self, interval: u32) -> Rule {
        self.interval = interval.max(1);
        self
    }

    #[must_use]
    pub fn with_end(mut self, end: RepeatEnd) -> Rule {
        self.end = end;
        self
    }

    #[must_use]
    pub fn with_by_day(mut self, by_day: Vec<ByDay>) -> Rule {
        self.by_day = by_day;
        self
    }

    #[must_use]
    pub fn with_by_month_day(mut self, days: Vec<i8>) -> Rule {
        self.by_month_day = days;
        self
    }

    #[must_use]
    pub fn with_by_month(mut self, months: Vec<u32>) -> Rule {
        self.by_month = months;
        self
    }

    /// Reads RRULE text (`FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE`), with or without a leading
    /// `RRULE:`; part names are read in any case and order.
    pub fn parse(text: &str) -> Result<Rule, RuleError> {
        let text = text.trim();
        let text = text
            .get(..6)
            .filter(|p| p.eq_ignore_ascii_case("RRULE:"))
            .map_or(text, |_| &text[6..]);
        let mut freq = None;
        let mut rule = Rule::new(Freq::Daily);
        let mut count = None;
        let mut until = None;
        for part in text.split(';').map(str::trim).filter(|p| !p.is_empty()) {
            let said = || part.chars().take(PART_SAID_MAX).collect::<String>();
            let bad = || RuleError::BadPart(said());
            let (name, value) = part.split_once('=').ok_or_else(bad)?;
            let value = value.trim();
            match name.trim().to_ascii_uppercase().as_str() {
                "FREQ" => {
                    freq = Some(match value.to_ascii_uppercase().as_str() {
                        "DAILY" => Freq::Daily,
                        "WEEKLY" => Freq::Weekly,
                        "MONTHLY" => Freq::Monthly,
                        "YEARLY" => Freq::Yearly,
                        "SECONDLY" | "MINUTELY" | "HOURLY" => {
                            return Err(RuleError::Unsupported(said()))
                        }
                        _ => return Err(bad()),
                    });
                }
                "INTERVAL" => {
                    rule.interval = value
                        .parse()
                        .ok()
                        .filter(|&n: &u32| n > 0)
                        .ok_or_else(bad)?;
                }
                "COUNT" => {
                    count = Some(
                        value
                            .parse()
                            .ok()
                            .filter(|&n: &u32| n > 0)
                            .ok_or_else(bad)?,
                    );
                }
                "UNTIL" => until = Some(parse_basic_date(value).ok_or_else(bad)?),
                "BYDAY" => rule.by_day = each_once(value, parse_by_day).ok_or_else(bad)?,
                "BYMONTHDAY" => {
                    rule.by_month_day = each_once(value, |d| {
                        d.trim()
                            .trim_start_matches('+')
                            .parse::<i8>()
                            .ok()
                            .filter(|d| *d != 0 && (-31..=31).contains(d))
                    })
                    .ok_or_else(bad)?;
                }
                "BYMONTH" => {
                    rule.by_month = each_once(value, |m| {
                        m.trim()
                            .parse::<u32>()
                            .ok()
                            .filter(|m| (1..=12).contains(m))
                    })
                    .ok_or_else(bad)?;
                }
                "WKST" => rule.week_start = weekday_from_code(value).ok_or_else(bad)?,
                _ => return Err(RuleError::Unsupported(said())),
            }
        }
        rule.freq = freq.ok_or(RuleError::NoFreq)?;
        rule.end = match (count, until) {
            (Some(_), Some(_)) => return Err(RuleError::BadPart(String::from("COUNT and UNTIL"))),
            (Some(n), None) => RepeatEnd::Count(n),
            (None, Some(d)) => RepeatEnd::Until(d),
            (None, None) => RepeatEnd::Never,
        };
        let has_nth = rule.by_day.iter().any(|d| d.nth != 0);
        if has_nth && matches!(rule.freq, Freq::Daily | Freq::Weekly) {
            return Err(RuleError::BadPart(String::from("BYDAY with a number")));
        }
        if !rule.by_month_day.is_empty() && rule.freq == Freq::Weekly {
            return Err(RuleError::BadPart(String::from(
                "BYMONTHDAY in a weekly rule",
            )));
        }
        Ok(rule)
    }

    /// The rule as RRULE text, its parts in one order: `FREQ`, `INTERVAL` (when not 1),
    /// `COUNT` / `UNTIL`, `BYMONTH`, `BYMONTHDAY`, `BYDAY`, `WKST` (when not Monday). `UNTIL` is
    /// a date for an all-day event and the end of that day (floating, as the event's own times
    /// are) for one with times, as RFC 5545 wants it to match `DTSTART`.
    #[must_use]
    pub fn to_rrule(&self, all_day: bool) -> String {
        let freq = match self.freq {
            Freq::Daily => "DAILY",
            Freq::Weekly => "WEEKLY",
            Freq::Monthly => "MONTHLY",
            Freq::Yearly => "YEARLY",
        };
        let mut parts = vec![format!("FREQ={freq}")];
        if self.interval > 1 {
            parts.push(format!("INTERVAL={}", self.interval));
        }
        match self.end {
            RepeatEnd::Never => {}
            RepeatEnd::Count(n) => parts.push(format!("COUNT={n}")),
            RepeatEnd::Until(d) if all_day => parts.push(format!("UNTIL={}", d.format("%Y%m%d"))),
            RepeatEnd::Until(d) => parts.push(format!("UNTIL={}T235959", d.format("%Y%m%d"))),
        }
        let list = |items: Vec<String>| items.join(",");
        if !self.by_month.is_empty() {
            parts.push(format!(
                "BYMONTH={}",
                list(self.by_month.iter().map(u32::to_string).collect())
            ));
        }
        if !self.by_month_day.is_empty() {
            parts.push(format!(
                "BYMONTHDAY={}",
                list(self.by_month_day.iter().map(i8::to_string).collect())
            ));
        }
        if !self.by_day.is_empty() {
            parts.push(format!(
                "BYDAY={}",
                list(
                    self.by_day
                        .iter()
                        .map(|d| match d.nth {
                            0 => weekday_code(d.weekday).to_string(),
                            n => format!("{n}{}", weekday_code(d.weekday)),
                        })
                        .collect()
                )
            ));
        }
        if self.week_start != Weekday::Mon {
            parts.push(format!("WKST={}", weekday_code(self.week_start)));
        }
        parts.join(";")
    }

    /// The first day of the `k`th period after the one `first` is in (each period `interval`
    /// days, weeks, months or years on); `None` past the calendar.
    fn period_start(&self, first: NaiveDate, k: i64) -> Option<NaiveDate> {
        let step = k.checked_mul(i64::from(self.interval.max(1)))?;
        match self.freq {
            Freq::Daily => first.checked_add_signed(Duration::try_days(step)?),
            Freq::Weekly => start_of_week(first, self.week_start)
                .checked_add_signed(Duration::try_days(step.checked_mul(7)?)?),
            Freq::Monthly => {
                let (y, m) = shift_month(first.year(), first.month(), step)?;
                NaiveDate::from_ymd_opt(y, m, 1)
            }
            Freq::Yearly => {
                let year = i32::try_from(i64::from(first.year()).checked_add(step)?).ok()?;
                (1..=9999)
                    .contains(&year)
                    .then(|| NaiveDate::from_ymd_opt(year, 1, 1))
                    .flatten()
            }
        }
    }

    /// How many whole periods can be stepped over before `from` without missing a date in it.
    fn periods_before(&self, first: NaiveDate, from: NaiveDate) -> i64 {
        if from <= first {
            return 0;
        }
        let interval = i64::from(self.interval.max(1));
        let units = match self.freq {
            Freq::Daily => (from - first).num_days(),
            Freq::Weekly => {
                (start_of_week(from, self.week_start) - start_of_week(first, self.week_start))
                    .num_days()
                    / 7
            }
            Freq::Monthly => {
                (i64::from(from.year()) * 12 + i64::from(from.month()))
                    - (i64::from(first.year()) * 12 + i64::from(first.month()))
            }
            Freq::Yearly => i64::from(from.year() - first.year()),
        };
        (units / interval - 1).max(0)
    }

    /// Whether `BYMONTHDAY` names the day of the month that `day` is, from the start (5) or from the end (-1).
    fn names_month_day(&self, day: NaiveDate) -> bool {
        let from_start = i64::from(day.day());
        let from_end = from_start - i64::from(days_in_month(day.year(), day.month())) - 1;
        self.by_month_day.iter().any(|named| i64::from(*named) == from_start || i64::from(*named) == from_end)
    }

    /// The days from `from` to `to` that `BYDAY` names, the period being the month or the year they stand for.
    fn weekdays_named(&self, from: NaiveDate, to: NaiveDate) -> Vec<NaiveDate> {
        // the Mondays of a year are looked for once, however many of them the rule names
        let mut found: HashMap<Weekday, Vec<NaiveDate>> = HashMap::new();
        let mut days = Vec::new();
        for named in &self.by_day {
            let all = found.entry(named.weekday).or_insert_with(|| weekdays_between(from, to, named.weekday));
            match named.nth {
                0 => days.extend_from_slice(all),
                n => days.extend(pick_nth(all, n)),
            }
        }
        days
    }

    /// The days of month `(year, month)` this rule names, in order.
    fn month_days(&self, first: NaiveDate, year: i32, month: u32) -> Vec<NaiveDate> {
        let dim = days_in_month(year, month);
        let mut days: Vec<NaiveDate> = if !self.by_month_day.is_empty() {
            self.by_month_day
                .iter()
                .filter_map(|&md| {
                    let day = if md > 0 {
                        u32::try_from(md).ok()?
                    } else {
                        dim.checked_add_signed(i32::from(md) + 1)?
                    };
                    if day == 0 || day > dim {
                        return None;
                    }
                    NaiveDate::from_ymd_opt(year, month, day)
                })
                .filter(|d| {
                    self.by_day.is_empty() || self.by_day.iter().any(|b| b.weekday == d.weekday())
                })
                .collect()
        } else if !self.by_day.is_empty() {
            let (Some(from), Some(to)) = (
                NaiveDate::from_ymd_opt(year, month, 1),
                NaiveDate::from_ymd_opt(year, month, dim),
            ) else {
                return Vec::new();
            };
            self.weekdays_named(from, to)
        } else {
            NaiveDate::from_ymd_opt(year, month, first.day())
                .into_iter()
                .collect()
        };
        days.sort();
        days.dedup();
        days
    }

    /// The days the `k`th period holds by this rule, in order.
    fn candidates(&self, first: NaiveDate, k: i64) -> Vec<NaiveDate> {
        let Some(start) = self.period_start(first, k) else {
            return Vec::new();
        };
        let in_months =
            |d: &NaiveDate| self.by_month.is_empty() || self.by_month.contains(&d.month());
        let mut days: Vec<NaiveDate> = match self.freq {
            Freq::Daily => {
                let day_ok = |d: &NaiveDate| {
                    (self.by_day.is_empty() || self.by_day.iter().any(|b| b.weekday == d.weekday()))
                        && (self.by_month_day.is_empty() || self.names_month_day(*d))
                };
                Some(start).into_iter().filter(day_ok).collect()
            }
            Freq::Weekly => {
                let weekdays: Vec<Weekday> = if self.by_day.is_empty() {
                    vec![first.weekday()]
                } else {
                    self.by_day.iter().map(|b| b.weekday).collect()
                };
                weekdays
                    .into_iter()
                    .map(|w| start + Duration::days(i64::from(w.days_since(self.week_start))))
                    .collect()
            }
            Freq::Monthly => self.month_days(first, start.year(), start.month()),
            Freq::Yearly => {
                let year = start.year();
                if self.by_month.is_empty()
                    && self.by_month_day.is_empty()
                    && !self.by_day.is_empty()
                {
                    // nth weekdays of the whole year
                    let (Some(from), Some(to)) = (
                        NaiveDate::from_ymd_opt(year, 1, 1),
                        NaiveDate::from_ymd_opt(year, 12, 31),
                    ) else {
                        return Vec::new();
                    };
                    self.weekdays_named(from, to)
                } else {
                    let months = if self.by_month.is_empty() {
                        vec![first.month()]
                    } else {
                        self.by_month.clone()
                    };
                    months
                        .into_iter()
                        .flat_map(|m| self.month_days(first, year, m))
                        .collect()
                }
            }
        };
        days.retain(in_months);
        days.sort();
        days.dedup();
        days
    }

    /// The dates of an event that starts on `first` and repeats by this rule, from `from` to
    /// `to` (both included), without the `except` days, in order. `first` is always the first
    /// date.
    #[must_use]
    pub fn dates(
        &self,
        first: NaiveDate,
        except: &[NaiveDate],
        from: NaiveDate,
        to: NaiveDate,
    ) -> Vec<NaiveDate> {
        let mut out = Vec::new();
        self.follow(first, from, to, |day| out.push(day));
        if !out.is_empty() && !except.is_empty() {
            let gone: HashSet<NaiveDate> = except.iter().copied().filter(|day| *day >= from && *day <= to).collect();
            out.retain(|day| !gone.contains(day));
        }
        out
    }

    /// Follows the rule of an event that starts on `first` and hands each date from `from` to `to` (both included) to `found`, in
    /// order. Returns how many of its periods it looked at.
    fn follow(&self, first: NaiveDate, from: NaiveDate, to: NaiveDate, mut found: impl FnMut(NaiveDate)) -> i64 {
        if to < from || to < first {
            return 0;
        }
        let mut keep = |day: NaiveDate| {
            if day >= from && day <= to {
                found(day);
            }
        };
        let (count, until) = match self.end {
            RepeatEnd::Never => (None, None),
            RepeatEnd::Count(n) => (Some(i64::from(n.max(1))), None),
            RepeatEnd::Until(d) => (None, Some(d)),
        };
        keep(first);
        let before = self.periods_before(first, from);
        // `made`: how many dates there are before the period that is looked at first, `first` among them
        let (skip, mut made, most) = match count {
            None => (before, 1, MAX_PERIODS),
            Some(_) => match self.dates_in(first, before) {
                Some(made) => (before, made, MAX_PERIODS),
                None => (0, 1, COUNTED_PERIODS_MAX),
            },
        };
        let mut looked = 0;
        while looked < most {
            let k = skip + looked;
            let Some(start) = self.period_start(first, k) else {
                break;
            };
            if start > to || until.is_some_and(|u| start > u) {
                break;
            }
            looked += 1;
            for day in self.candidates(first, k) {
                if day <= first {
                    continue;
                }
                if day > to || until.is_some_and(|u| day > u) || count.is_some_and(|n| made >= n) {
                    return looked;
                }
                made += 1;
                keep(day);
            }
        }
        looked
    }

    /// How many dates the rule makes in its first `periods` periods, `first` among them, when all of them after the first period
    /// have the same number: "every day" and "every week on Monday and Friday". `None` for a rule whose dates have to be counted one
    /// by one.
    fn dates_in(&self, first: NaiveDate, periods: i64) -> Option<i64> {
        if !self.by_month.is_empty() || !self.by_month_day.is_empty() {
            return None;
        }
        if periods <= 0 {
            return Some(1);
        }
        match self.freq {
            Freq::Daily if self.by_day.is_empty() => Some(periods),
            Freq::Weekly => {
                let first_week = 1 + self.candidates(first, 0).iter().filter(|day| **day > first).count();
                let a_week = i64::try_from(self.candidates(first, 1).len()).ok()?;
                Some(i64::try_from(first_week).ok()? + (periods - 1) * a_week)
            }
            _ => None,
        }
    }

    /// How much work it is to find the dates of this rule for six weeks of a calendar, for an event of `days` days (0: one day) that
    /// starts on `first`: 1 for each part of the rule in each period that is looked at, and 20 for each date. Taken at the first
    /// date and again in the year 2100, where a rule with a `COUNT` was counted all the way; the larger one of the two.
    ///
    /// Examples: every week on two days is about 300, every workday 1,000 times is about 9,000. A stranger can write one of a million.
    #[must_use]
    pub fn work(&self, first: NaiveDate, days: i64) -> u64 {
        let parts = 1 + self.by_day.len() + self.by_month_day.len() + self.by_month.len();
        let look = Duration::days(days.clamp(0, 1_000_000) + 42);
        let work_at = |from: NaiveDate| {
            let to = from.checked_add_signed(look).unwrap_or(from);
            let mut dates = 0_u64;
            let periods = self.follow(first, from, to, |_| dates += 1);
            u64::try_from(periods).unwrap_or(0) * parts as u64 + 20 * dates
        };
        let late = NaiveDate::from_ymd_opt(2100, 1, 1).map_or(first, |late| late.max(first));
        work_at(first).max(work_at(late))
    }

    /// Whether the rule makes any date after `first` at all (an `UNTIL` before the second date,
    /// or `COUNT=1`, makes none).
    #[must_use]
    pub fn repeats(&self, first: NaiveDate) -> bool {
        let horizon = match self.end {
            RepeatEnd::Until(d) => d,
            _ => first + Duration::days(366 * 4 + 1),
        };
        horizon > first && self.dates(first, &[], first, horizon).len() > 1
    }

    /// What the rule does, for people - "Weekly on Wednesday", "Every 2 weeks on Monday and
    /// Friday, 10 times", "Monthly on the last Friday, until 31 December 2026" - as messages of
    /// azlin-appkit's resources an app says in the window's language (`l10n::t_said`).
    #[must_use]
    pub fn description(&self, first: NaiveDate) -> Said {
        let n = i64::from(self.interval.max(1));
        let every = |id: &'static str| SaidArg::Said(Said::new(id).arg("n", SaidArg::Number(n)));
        let on = |every: SaidArg, on: SaidArg| {
            Said::new("kit-rule-on").arg("every", every).arg("on", on)
        };
        let weekday = |d: &ByDay| {
            let day = Said::new(weekday_message_id(d.weekday));
            match d.nth {
                0 => day,
                nth => Said::new("kit-rule-nth-weekday")
                    .arg("nth", SaidArg::Said(ordinal(i32::from(nth))))
                    .arg("day", SaidArg::Said(day)),
            }
        };
        let weekdays = |days: &[ByDay]| SaidArg::List(days.iter().map(weekday).collect());
        let month_day =
            |day: u32| Said::new("kit-rule-month-day").arg("day", SaidArg::Number(i64::from(day)));
        let rule = match self.freq {
            Freq::Daily | Freq::Weekly if is_weekdays(&self.by_day) && n == 1 => {
                Said::new("kit-rule-every-weekday")
            }
            Freq::Daily => Said::new("kit-rule-daily").arg("n", SaidArg::Number(n)),
            Freq::Weekly => {
                let days = if self.by_day.is_empty() {
                    SaidArg::List(vec![Said::new(weekday_message_id(first.weekday()))])
                } else {
                    weekdays(&self.by_day)
                };
                on(every("kit-rule-weekly"), days)
            }
            Freq::Monthly => {
                let days = if !self.by_month_day.is_empty() {
                    SaidArg::List(
                        self.by_month_day
                            .iter()
                            .map(|&d| match d {
                                -1 => Said::new("kit-rule-last-day"),
                                d if d < 0 => Said::new("kit-rule-day-from-end")
                                    .arg("nth", SaidArg::Said(ordinal(-i32::from(d)))),
                                d => month_day(u32::from(d.unsigned_abs())),
                            })
                            .collect(),
                    )
                } else if !self.by_day.is_empty() {
                    weekdays(&self.by_day)
                } else {
                    SaidArg::Said(month_day(first.day()))
                };
                on(every("kit-rule-monthly"), days)
            }
            Freq::Yearly => {
                let days = if self.by_month.is_empty() && self.by_day.is_empty() {
                    SaidArg::DayMonth(first)
                } else if !self.by_day.is_empty() && self.by_month.len() == 1 {
                    SaidArg::Said(
                        Said::new("kit-rule-days-of-month")
                            .arg("days", weekdays(&self.by_day))
                            .arg(
                                "month",
                                SaidArg::Said(Said::new(month_message_id(self.by_month[0]))),
                            ),
                    )
                } else {
                    let months = self
                        .by_month
                        .iter()
                        .map(|&m| Said::new(month_message_id(m)))
                        .collect();
                    SaidArg::Said(
                        Said::new("kit-rule-day-of-months")
                            .arg("day", SaidArg::Number(i64::from(first.day())))
                            .arg("months", SaidArg::List(months)),
                    )
                };
                on(every("kit-rule-yearly"), days)
            }
        };
        match self.end {
            RepeatEnd::Never => rule,
            RepeatEnd::Count(count) => Said::new("kit-rule-times")
                .arg("rule", SaidArg::Said(rule))
                .arg("count", SaidArg::Number(i64::from(count))),
            RepeatEnd::Until(day) => Said::new("kit-rule-until")
                .arg("rule", SaidArg::Said(rule))
                .arg("date", SaidArg::Date(day)),
        }
    }
}

/// "first", "second", ... (`n` > 0), "last", "second to last", ... (`n` < 0): the words of a
/// rule's nth weekday ("the last Friday").
fn ordinal(n: i32) -> Said {
    if n < 0 {
        Said::new("kit-rule-ordinal-last").arg("n", SaidArg::Number(i64::from(-n)))
    } else {
        Said::new("kit-rule-ordinal").arg("n", SaidArg::Number(i64::from(n)))
    }
}

/// Monday to Friday, each once, nothing else.
fn is_weekdays(days: &[ByDay]) -> bool {
    let mut weekdays: Vec<u32> = days
        .iter()
        .filter(|d| d.nth == 0)
        .map(|d| d.weekday.num_days_from_monday())
        .collect();
    weekdays.sort_unstable();
    days.len() == 5 && weekdays == [0, 1, 2, 3, 4]
}

#[cfg(test)]
#[path = "rrule_limits_test.rs"]
mod limits_test;

#[cfg(test)]
mod tests {
    use super::*;
    use Weekday::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn dates_in(rule: &str, first: NaiveDate, from: NaiveDate, to: NaiveDate) -> Vec<NaiveDate> {
        Rule::parse(rule).unwrap().dates(first, &[], from, to)
    }

    #[test]
    fn a_weekly_rule_repeats_on_the_events_weekday() {
        // Wednesday 30 September 2026
        let got = dates_in(
            "FREQ=WEEKLY",
            d(2026, 9, 30),
            d(2026, 9, 28),
            d(2026, 10, 25),
        );
        assert_eq!(
            got,
            vec![
                d(2026, 9, 30),
                d(2026, 10, 7),
                d(2026, 10, 14),
                d(2026, 10, 21)
            ]
        );
    }

    #[test]
    fn nothing_comes_before_the_first_date() {
        let got = dates_in("FREQ=DAILY", d(2026, 9, 30), d(2026, 9, 1), d(2026, 10, 2));
        assert_eq!(got, vec![d(2026, 9, 30), d(2026, 10, 1), d(2026, 10, 2)]);
        assert!(dates_in("FREQ=DAILY", d(2026, 9, 30), d(2026, 9, 1), d(2026, 9, 29)).is_empty());
    }

    #[test]
    fn a_weekly_rule_on_several_days_and_an_interval_skips_whole_weeks() {
        // every second week on Monday and Thursday, from Thursday 1 October 2026
        let got = dates_in(
            "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,TH",
            d(2026, 10, 1),
            d(2026, 9, 28),
            d(2026, 10, 31),
        );
        assert_eq!(
            got,
            vec![
                d(2026, 10, 1),
                d(2026, 10, 12),
                d(2026, 10, 15),
                d(2026, 10, 26),
                d(2026, 10, 29)
            ]
        );
    }

    #[test]
    fn every_weekday_skips_the_weekend() {
        let got = dates_in(
            "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR",
            d(2026, 10, 2),
            d(2026, 10, 1),
            d(2026, 10, 8),
        );
        assert_eq!(
            got,
            vec![
                d(2026, 10, 2),
                d(2026, 10, 5),
                d(2026, 10, 6),
                d(2026, 10, 7),
                d(2026, 10, 8)
            ]
        );
    }

    #[test]
    fn count_counts_the_first_date_and_until_includes_its_day() {
        let got = dates_in(
            "FREQ=DAILY;COUNT=3",
            d(2026, 9, 30),
            d(2026, 9, 1),
            d(2026, 12, 31),
        );
        assert_eq!(got, vec![d(2026, 9, 30), d(2026, 10, 1), d(2026, 10, 2)]);
        let got = dates_in(
            "FREQ=WEEKLY;UNTIL=20261014",
            d(2026, 9, 30),
            d(2026, 9, 1),
            d(2026, 12, 31),
        );
        assert_eq!(got, vec![d(2026, 9, 30), d(2026, 10, 7), d(2026, 10, 14)]);
        // a date-time UNTIL is read by its date
        let got = dates_in(
            "FREQ=WEEKLY;UNTIL=20261014T235959Z",
            d(2026, 9, 30),
            d(2026, 9, 1),
            d(2026, 12, 31),
        );
        assert_eq!(got.last(), Some(&d(2026, 10, 14)));
    }

    #[test]
    fn a_count_is_counted_from_the_first_date_even_when_the_view_starts_later() {
        // 5 dates: 30 Sep, 7, 14, 21, 28 Oct; a view of November shows none
        let rule = "FREQ=WEEKLY;COUNT=5";
        assert!(dates_in(rule, d(2026, 9, 30), d(2026, 11, 1), d(2026, 11, 30)).is_empty());
        assert_eq!(
            dates_in(rule, d(2026, 9, 30), d(2026, 10, 20), d(2026, 10, 31)),
            vec![d(2026, 10, 21), d(2026, 10, 28)]
        );
    }

    #[test]
    fn exceptions_are_taken_out_and_give_no_date_back() {
        let rule = Rule::parse("FREQ=WEEKLY;COUNT=3").unwrap();
        let got = rule.dates(
            d(2026, 9, 30),
            &[d(2026, 10, 7)],
            d(2026, 9, 1),
            d(2026, 12, 31),
        );
        assert_eq!(got, vec![d(2026, 9, 30), d(2026, 10, 14)]);
        // the first date can be an exception too
        let got = rule.dates(
            d(2026, 9, 30),
            &[d(2026, 9, 30)],
            d(2026, 9, 1),
            d(2026, 12, 31),
        );
        assert_eq!(got, vec![d(2026, 10, 7), d(2026, 10, 14)]);
    }

    #[test]
    fn a_monthly_rule_skips_months_without_the_day() {
        let got = dates_in(
            "FREQ=MONTHLY",
            d(2026, 1, 31),
            d(2026, 1, 1),
            d(2026, 6, 30),
        );
        assert_eq!(got, vec![d(2026, 1, 31), d(2026, 3, 31), d(2026, 5, 31)]);
    }

    #[test]
    fn a_monthly_rule_on_the_nth_or_last_weekday() {
        let got = dates_in(
            "FREQ=MONTHLY;BYDAY=2TU",
            d(2026, 10, 13),
            d(2026, 10, 1),
            d(2026, 12, 31),
        );
        assert_eq!(got, vec![d(2026, 10, 13), d(2026, 11, 10), d(2026, 12, 8)]);
        let got = dates_in(
            "FREQ=MONTHLY;BYDAY=-1FR",
            d(2026, 10, 30),
            d(2026, 10, 1),
            d(2027, 1, 31),
        );
        assert_eq!(
            got,
            vec![
                d(2026, 10, 30),
                d(2026, 11, 27),
                d(2026, 12, 25),
                d(2027, 1, 29)
            ]
        );
    }

    #[test]
    fn a_monthly_rule_on_month_days_counts_negative_days_from_the_end() {
        let got = dates_in(
            "FREQ=MONTHLY;BYMONTHDAY=1,-1",
            d(2026, 1, 1),
            d(2026, 1, 1),
            d(2026, 3, 1),
        );
        assert_eq!(
            got,
            vec![
                d(2026, 1, 1),
                d(2026, 1, 31),
                d(2026, 2, 1),
                d(2026, 2, 28),
                d(2026, 3, 1)
            ]
        );
    }

    #[test]
    fn a_yearly_rule_keeps_29_february_for_leap_years() {
        let got = dates_in(
            "FREQ=YEARLY",
            d(2024, 2, 29),
            d(2024, 1, 1),
            d(2032, 12, 31),
        );
        assert_eq!(got, vec![d(2024, 2, 29), d(2028, 2, 29), d(2032, 2, 29)]);
    }

    #[test]
    fn a_yearly_rule_by_month_and_nth_weekday_is_a_time_zone_change() {
        // the European summer time starts on the last Sunday of March
        let got = dates_in(
            "FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU",
            d(1996, 3, 31),
            d(2025, 1, 1),
            d(2027, 12, 31),
        );
        assert_eq!(got, vec![d(2025, 3, 30), d(2026, 3, 29), d(2027, 3, 28)]);
        // and the US one on the second Sunday of March
        let got = dates_in(
            "FREQ=YEARLY;BYMONTH=3;BYDAY=2SU",
            d(2007, 3, 11),
            d(2026, 1, 1),
            d(2026, 12, 31),
        );
        assert_eq!(got, vec![d(2026, 3, 8)]);
    }

    #[test]
    fn a_view_far_after_the_first_date_steps_over_the_periods_before_it() {
        let got = dates_in(
            "FREQ=DAILY;INTERVAL=3",
            d(2000, 1, 1),
            d(2026, 10, 1),
            d(2026, 10, 7),
        );
        // 2000-01-01 + 3k days: 9770 days to 2026-10-01 (9770 % 3 = 2), so 2 Oct and 5 Oct
        assert_eq!(got, vec![d(2026, 10, 2), d(2026, 10, 5)]);
        let got = dates_in(
            "FREQ=WEEKLY;INTERVAL=2",
            d(2026, 1, 7),
            d(2026, 9, 28),
            d(2026, 10, 11),
        );
        // every second Wednesday from 7 January: 30 Sep is week 38 (even), 14 Oct the next
        assert_eq!(got, vec![d(2026, 9, 30)]);
    }

    #[test]
    fn a_rule_reads_back_what_it_writes() {
        for text in [
            "FREQ=DAILY",
            "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,TH",
            "FREQ=WEEKLY;COUNT=10;BYDAY=MO,TU,WE,TH,FR",
            "FREQ=MONTHLY;BYMONTHDAY=1,-1",
            "FREQ=MONTHLY;BYDAY=-1FR",
            "FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU",
            "FREQ=WEEKLY;BYDAY=SU;WKST=SU",
        ] {
            let rule = Rule::parse(text).unwrap();
            assert_eq!(rule.to_rrule(false), text, "{text}");
            assert_eq!(Rule::parse(&rule.to_rrule(false)), Ok(rule));
        }
        let until = Rule::new(Freq::Weekly).with_end(RepeatEnd::Until(d(2026, 12, 31)));
        assert_eq!(until.to_rrule(true), "FREQ=WEEKLY;UNTIL=20261231");
        assert_eq!(until.to_rrule(false), "FREQ=WEEKLY;UNTIL=20261231T235959");
        assert_eq!(Rule::parse(&until.to_rrule(false)), Ok(until.clone()));
        assert_eq!(Rule::parse(&until.to_rrule(true)), Ok(until));
    }

    #[test]
    fn a_rule_is_read_in_any_case_and_order_with_or_without_its_name() {
        let rule = Rule::parse("RRULE:byday=we;freq=weekly;interval=1").unwrap();
        assert_eq!(
            rule,
            Rule::new(Freq::Weekly).with_by_day(vec![ByDay::every(Wed)])
        );
    }

    #[test]
    fn a_rule_outside_the_subset_says_which_part() {
        // A weekday code that is not two ASCII letters is a bad part, not a panic.
        assert!(matches!(
            Rule::parse("FREQ=WEEKLY;BYDAY=\u{d6}a"),
            Err(RuleError::BadPart(_))
        ));
        assert_eq!(
            Rule::parse("FREQ=HOURLY"),
            Err(RuleError::Unsupported(String::from("FREQ=HOURLY")))
        );
        assert_eq!(
            Rule::parse("FREQ=MONTHLY;BYDAY=MO;BYSETPOS=-1"),
            Err(RuleError::Unsupported(String::from("BYSETPOS=-1")))
        );
        assert_eq!(Rule::parse("INTERVAL=2"), Err(RuleError::NoFreq));
        assert!(matches!(
            Rule::parse("FREQ=WEEKLY;INTERVAL=0"),
            Err(RuleError::BadPart(_))
        ));
        assert!(matches!(
            Rule::parse("FREQ=WEEKLY;BYDAY=XX"),
            Err(RuleError::BadPart(_))
        ));
        assert!(matches!(
            Rule::parse("FREQ=WEEKLY;COUNT=2;UNTIL=20261231"),
            Err(RuleError::BadPart(_))
        ));
        assert!(matches!(
            Rule::parse("FREQ=WEEKLY;BYDAY=2MO"),
            Err(RuleError::BadPart(_))
        ));
    }

    /// What a rule does, as messages of azlin-appkit's resources an app says in the window's
    /// language (azlin-appkit's `l10n_switch_tests` say them in English and German).
    #[test]
    fn a_rule_says_what_it_does_as_messages() {
        use crate::said::{Said, SaidArg};
        let first = d(2026, 9, 30);
        let said = |text: &str| Rule::parse(text).unwrap().description(first);
        let every =
            |id: &'static str, n: i64| SaidArg::Said(Said::new(id).arg("n", SaidArg::Number(n)));
        let word = |id: &'static str| Said::new(id);
        let on = |every: SaidArg, on: SaidArg| {
            Said::new("kit-rule-on").arg("every", every).arg("on", on)
        };
        assert_eq!(
            said("FREQ=WEEKLY"),
            on(
                every("kit-rule-weekly", 1),
                SaidArg::List(vec![word("kit-weekday-wednesday")])
            )
        );
        assert_eq!(
            said("FREQ=DAILY;INTERVAL=3"),
            Said::new("kit-rule-daily").arg("n", SaidArg::Number(3))
        );
        assert_eq!(
            said("FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR"),
            word("kit-rule-every-weekday")
        );
        assert_eq!(
            said("FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,FR;COUNT=10"),
            Said::new("kit-rule-times")
                .arg(
                    "rule",
                    SaidArg::Said(on(
                        every("kit-rule-weekly", 2),
                        SaidArg::List(vec![word("kit-weekday-monday"), word("kit-weekday-friday")])
                    ))
                )
                .arg("count", SaidArg::Number(10))
        );
        assert_eq!(
            said("FREQ=MONTHLY"),
            on(
                every("kit-rule-monthly", 1),
                SaidArg::Said(Said::new("kit-rule-month-day").arg("day", SaidArg::Number(30)))
            )
        );
        let last_friday = Said::new("kit-rule-nth-weekday")
            .arg(
                "nth",
                SaidArg::Said(Said::new("kit-rule-ordinal-last").arg("n", SaidArg::Number(1))),
            )
            .arg("day", SaidArg::Said(word("kit-weekday-friday")));
        assert_eq!(
            said("FREQ=MONTHLY;BYDAY=-1FR;UNTIL=20261231"),
            Said::new("kit-rule-until")
                .arg(
                    "rule",
                    SaidArg::Said(on(
                        every("kit-rule-monthly", 1),
                        SaidArg::List(vec![last_friday])
                    ))
                )
                .arg("date", SaidArg::Date(d(2026, 12, 31)))
        );
        assert_eq!(
            said("FREQ=YEARLY"),
            on(every("kit-rule-yearly", 1), SaidArg::DayMonth(first))
        );
    }

    #[test]
    fn a_rule_repeats_unless_it_ends_at_its_first_date() {
        let first = d(2026, 9, 30);
        assert!(Rule::new(Freq::Weekly).repeats(first));
        assert!(!Rule::new(Freq::Weekly)
            .with_end(RepeatEnd::Count(1))
            .repeats(first));
        assert!(!Rule::new(Freq::Weekly)
            .with_end(RepeatEnd::Until(d(2026, 10, 6)))
            .repeats(first));
    }
}

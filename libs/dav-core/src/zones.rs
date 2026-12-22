//! Time zones of events: which moment "09:00 in Europe/Berlin" is.
//!
//! An event names its zone (`DTSTART;TZID=Europe/Berlin`) and its text should bring the zone's rules
//! (`VTIMEZONE`). A name of the IANA database is taken from the database: programs write old or shortened
//! rules. Any other name is read by the rules in the text, a Windows name without rules by the table here.
//! A zone nobody knows is said ([`Zone::Unknown`]) and its times are read as written.
//!
//! A new event is written in this device's zone, with its rules made here ([`vtimezone`]), so a series
//! stays at its hour when the clocks change.

use std::{collections::BTreeMap, sync::Arc};

use azul_pim::{
    content_line::ContentLine,
    dates::{nth_weekday_of_month, weekday_code},
    rrule::{Freq, Rule},
};
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Offset, TimeZone};
use chrono_tz::{OffsetComponents, OffsetName, Tz};

use crate::{doc::Component, limits::{RULE_MAX, ZONES_MAX, ZONE_CHANGES_MAX, ZONE_NAME_MAX}};

/// A zone of an event.
#[derive(Debug, Clone, PartialEq)]
pub enum Zone {
    Utc,
    Named(Tz),
    /// The rules of the text itself.
    Rules(Arc<Rules>),
    /// Wall-clock time wherever the reader is.
    Floating,
    /// A name with no rules anywhere: read as wall-clock time.
    Unknown(Arc<str>),
}

/// The rules of a `VTIMEZONE`, worked out once: every change of the clocks up to [`LAST_YEAR`], in order. Every date
/// of a series asks them, so they are shared and asked by a search.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rules {
    /// The wall-clock time (of the clock before it) of a change, and the offset from then on.
    local: Vec<(NaiveDateTime, i32)>,
    /// The same by the moment in UTC.
    utc: Vec<(NaiveDateTime, i32)>,
    /// The offset before the first change.
    before: i32,
}

/// The last year a zone's own rules are worked out for.
const LAST_YEAR: i32 = 2100;

/// One `STANDARD` or `DAYLIGHT` of a `VTIMEZONE`.
#[derive(Debug, Clone, PartialEq)]
struct Onset {
    first: NaiveDateTime,
    from: i32,
    to: i32,
    rule: Option<Rule>,
    more: Vec<NaiveDateTime>,
}

/// `+0200`, `-0530`, `+023000` as seconds east of UTC.
fn offset_of(text: &str) -> Option<i32> {
    let text = text.trim();
    let (sign, digits) = match text.as_bytes().first()? {
        b'+' => (1, &text[1..]),
        b'-' => (-1, &text[1..]),
        _ => (1, text),
    };
    if !matches!(digits.len(), 4 | 6) || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let two = |at: usize| digits.get(at..at + 2).and_then(|d| d.parse::<i32>().ok());
    let seconds = two(0)? * 3600 + two(2)? * 60 + two(4).unwrap_or(0);
    (seconds < 86_400).then_some(sign * seconds)
}

/// `20261221T090000`, with or without the seconds, without a zone.
#[must_use]
pub fn parse_local(text: &str) -> Option<NaiveDateTime> {
    let text = text.trim().trim_end_matches(['Z', 'z']);
    NaiveDateTime::parse_from_str(text, "%Y%m%dT%H%M%S")
        .or_else(|_| NaiveDateTime::parse_from_str(text, "%Y%m%dT%H%M"))
        .ok()
        .filter(|t| (1..=9998).contains(&t.year()))
}

impl Onset {
    fn read(component: &Component) -> Option<Onset> {
        let more = component
            .all("RDATE")
            .flat_map(|l| l.value.split(',').take(1_000).filter_map(parse_local).collect::<Vec<_>>())
            .collect();
        Some(Onset {
            first: parse_local(&component.first("DTSTART")?.value)?,
            from: offset_of(&component.first("TZOFFSETFROM")?.value)?,
            to: offset_of(&component.first("TZOFFSETTO")?.value)?,
            // clocks change by the year; a rule that names every day is none of a zone
            rule: component.first("RRULE").filter(|l| l.value.len() <= RULE_MAX).and_then(|l| Rule::parse(&l.value).ok()).filter(|r| r.freq == Freq::Yearly),
            more,
        })
    }

    /// Every time it begins, up to [`LAST_YEAR`].
    fn all(&self) -> Vec<NaiveDateTime> {
        let mut all = vec![self.first];
        if let (Some(rule), Some(last)) = (&self.rule, NaiveDate::from_ymd_opt(LAST_YEAR, 12, 31)) {
            all.extend(rule.dates(self.first.date(), &[], self.first.date(), last).into_iter().map(|day| day.and_time(self.first.time())));
        }
        all.extend(&self.more);
        all
    }
}

impl Rules {
    /// The rules `onsets` say; `None` when they are more than any zone has.
    fn of(onsets: &[Onset]) -> Option<Rules> {
        let mut out = Rules { before: onsets.iter().min_by_key(|o| o.first)?.from, ..Rules::default() };
        for onset in onsets {
            for when in onset.all() {
                out.local.push((when, onset.to));
                out.utc.push((shifted(when, -onset.from), onset.to));
            }
            if out.local.len() > ZONE_CHANGES_MAX {
                return None;
            }
        }
        out.local.sort_by_key(|(when, _)| *when);
        out.utc.sort_by_key(|(when, _)| *when);
        Some(out)
    }

    /// The offset in force after the last of `changes` that is not later than `at`.
    fn at(&self, changes: &[(NaiveDateTime, i32)], at: NaiveDateTime) -> i32 {
        let next = changes.partition_point(|(when, _)| *when <= at);
        next.checked_sub(1).and_then(|last| changes.get(last)).map_or(self.before, |(_, to)| *to)
    }
}

fn shifted(at: NaiveDateTime, seconds: i32) -> NaiveDateTime {
    at.checked_add_signed(Duration::seconds(i64::from(seconds))).unwrap_or(at)
}

/// The offset of `tz` at the moment `utc`.
fn offset_at(tz: Tz, utc: NaiveDateTime) -> i32 {
    tz.offset_from_utc_datetime(&utc).fix().local_minus_utc()
}

impl Zone {
    /// The moment (UTC) of the wall-clock time `at` here; `reader` is the zone of who reads, for times
    /// without a zone. In the hour that comes twice it is the first one; in the hour that is left out
    /// the time counts by the clock before it (RFC 5545, 3.3.5).
    #[must_use]
    pub fn to_utc(&self, at: NaiveDateTime, reader: Tz) -> NaiveDateTime {
        match self {
            Zone::Utc => at,
            Zone::Rules(rules) => shifted(at, -rules.at(&rules.local, at)),
            Zone::Named(tz) => named_to_utc(*tz, at),
            Zone::Floating | Zone::Unknown(_) => named_to_utc(reader, at),
        }
    }

    /// The wall-clock time here at the moment `utc`.
    #[must_use]
    pub fn at_utc(&self, utc: NaiveDateTime, reader: Tz) -> NaiveDateTime {
        match self {
            Zone::Utc => utc,
            Zone::Rules(rules) => shifted(utc, rules.at(&rules.utc, utc)),
            Zone::Named(tz) => shifted(utc, offset_at(*tz, utc)),
            Zone::Floating | Zone::Unknown(_) => shifted(utc, offset_at(reader, utc)),
        }
    }
}

fn named_to_utc(tz: Tz, at: NaiveDateTime) -> NaiveDateTime {
    match tz.offset_from_local_datetime(&at) {
        chrono::LocalResult::Single(offset) | chrono::LocalResult::Ambiguous(offset, _) => {
            shifted(at, -offset.fix().local_minus_utc())
        }
        chrono::LocalResult::None => shifted(at, -offset_at(tz, shifted(at, -offset_at(tz, at)) - Duration::hours(3))),
    }
}

/// The Windows zone names that come without rules, as the Unicode CLDR maps them.
static WINDOWS: [(&str, &str); 48] = [
    ("AUS Eastern Standard Time", "Australia/Sydney"),
    ("Alaskan Standard Time", "America/Anchorage"),
    ("Arab Standard Time", "Asia/Riyadh"),
    ("Arabian Standard Time", "Asia/Dubai"),
    ("Argentina Standard Time", "America/Buenos_Aires"),
    ("Atlantic Standard Time", "America/Halifax"),
    ("Canada Central Standard Time", "America/Regina"),
    ("Cen. Australia Standard Time", "Australia/Adelaide"),
    ("Central America Standard Time", "America/Guatemala"),
    ("Central Asia Standard Time", "Asia/Almaty"),
    ("Central Europe Standard Time", "Europe/Budapest"),
    ("Central European Standard Time", "Europe/Warsaw"),
    ("Central Standard Time", "America/Chicago"),
    ("Central Standard Time (Mexico)", "America/Mexico_City"),
    ("China Standard Time", "Asia/Shanghai"),
    ("E. Africa Standard Time", "Africa/Nairobi"),
    ("E. Australia Standard Time", "Australia/Brisbane"),
    ("E. Europe Standard Time", "Europe/Chisinau"),
    ("E. South America Standard Time", "America/Sao_Paulo"),
    ("Eastern Standard Time", "America/New_York"),
    ("Egypt Standard Time", "Africa/Cairo"),
    ("FLE Standard Time", "Europe/Kiev"),
    ("GMT Standard Time", "Europe/London"),
    ("GTB Standard Time", "Europe/Bucharest"),
    ("Greenwich Standard Time", "Atlantic/Reykjavik"),
    ("Hawaiian Standard Time", "Pacific/Honolulu"),
    ("India Standard Time", "Asia/Calcutta"),
    ("Iran Standard Time", "Asia/Tehran"),
    ("Israel Standard Time", "Asia/Jerusalem"),
    ("Korea Standard Time", "Asia/Seoul"),
    ("Morocco Standard Time", "Africa/Casablanca"),
    ("Mountain Standard Time", "America/Denver"),
    ("New Zealand Standard Time", "Pacific/Auckland"),
    ("Newfoundland Standard Time", "America/St_Johns"),
    ("Pacific SA Standard Time", "America/Santiago"),
    ("Pacific Standard Time", "America/Los_Angeles"),
    ("Pakistan Standard Time", "Asia/Karachi"),
    ("Romance Standard Time", "Europe/Paris"),
    ("Russian Standard Time", "Europe/Moscow"),
    ("SA Pacific Standard Time", "America/Bogota"),
    ("SE Asia Standard Time", "Asia/Bangkok"),
    ("Singapore Standard Time", "Asia/Singapore"),
    ("South Africa Standard Time", "Africa/Johannesburg"),
    ("Tokyo Standard Time", "Asia/Tokyo"),
    ("Turkey Standard Time", "Europe/Istanbul"),
    ("US Mountain Standard Time", "America/Phoenix"),
    ("W. Australia Standard Time", "Australia/Perth"),
    ("W. Europe Standard Time", "Europe/Berlin"),
];

/// The zone of the IANA database `tzid` names, also behind a prefix some programs write
/// (`/mozilla.org/20050126_1/Europe/Berlin`).
fn iana(tzid: &str) -> Option<Tz> {
    let mut rest = tzid.trim().trim_matches('"');
    loop {
        if let Ok(tz) = rest.trim_matches('/').parse::<Tz>() {
            return Some(tz);
        }
        rest = rest.trim_start_matches('/').split_once('/')?.1;
    }
}

/// The zones of one calendar text.
#[derive(Debug, Clone, Default)]
pub struct Zones {
    rules: BTreeMap<String, Arc<Rules>>,
}

impl Zones {
    /// The rules in `calendar` (a `VCALENDAR`).
    #[must_use]
    pub fn of(calendar: &Component) -> Zones {
        let rules = calendar
            .components()
            .filter(|c| c.name == "VTIMEZONE")
            .take(ZONES_MAX)
            .filter_map(|c| {
                let onsets: Vec<Onset> = c
                    .components()
                    .filter(|o| matches!(o.name.as_str(), "STANDARD" | "DAYLIGHT"))
                    .filter_map(Onset::read)
                    .collect();
                (!onsets.is_empty()).then(|| (c.first("TZID").map(|l| l.value.trim().to_string()), onsets))
            })
            .filter_map(|(tzid, onsets)| Some((tzid?, Arc::new(Rules::of(&onsets)?))))
            .collect();
        Zones { rules }
    }

    /// The zone called `tzid`.
    #[must_use]
    pub fn named(&self, tzid: &str) -> Zone {
        let tzid = tzid.trim();
        if matches!(tzid.to_ascii_uppercase().as_str(), "UTC" | "Z" | "GMT" | "ETC/UTC" | "ETC/GMT" | "ZULU") {
            return Zone::Utc;
        }
        if let Some(tz) = Some(tzid).filter(|name| name.len() <= ZONE_NAME_MAX).and_then(iana) {
            return Zone::Named(tz);
        }
        if let Some(rules) = self.rules.get(tzid) {
            return Zone::Rules(rules.clone());
        }
        WINDOWS
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(tzid))
            .and_then(|(_, tz)| tz.parse::<Tz>().ok())
            .map_or_else(|| Zone::Unknown(tzid.chars().take(ZONE_NAME_MAX).collect::<String>().into()), Zone::Named)
    }
}

/// This device's zone; `None` when the system names none the database has.
#[must_use]
pub fn device_zone() -> Option<Tz> {
    iana_time_zone::get_timezone().ok().and_then(|name| iana(&name))
}

/// One change of a zone's clocks.
struct Change {
    /// The wall-clock time before the change.
    local: NaiveDateTime,
    from: i32,
    to: i32,
    summer: bool,
    name: String,
}

/// The changes of `tz`'s clocks in `year`.
fn changes(tz: Tz, year: i32) -> Vec<Change> {
    let day = |y: i32| NaiveDate::from_ymd_opt(y, 1, 1).map(|d| d.and_time(NaiveTime::MIN));
    let (Some(mut at), Some(end)) = (day(year), day(year + 1)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    while at < end {
        let next = at + Duration::days(1);
        let (from, to) = (offset_at(tz, at), offset_at(tz, next));
        if from != to {
            let (mut low, mut high) = (at, next);
            while high - low > Duration::seconds(1) {
                let middle = low + (high - low) / 2;
                if offset_at(tz, middle) == from {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            let offset = tz.offset_from_utc_datetime(&high);
            out.push(Change {
                local: shifted(high, from),
                from,
                to,
                summer: !offset.dst_offset().is_zero(),
                name: offset.abbreviation().map(str::to_string).unwrap_or_default(),
            });
        }
        at = next;
    }
    out
}

fn offset_text(seconds: i32) -> String {
    let sign = if seconds < 0 { '-' } else { '+' };
    let s = seconds.abs();
    if s % 60 == 0 {
        format!("{sign}{:02}{:02}", s / 3600, s / 60 % 60)
    } else {
        format!("{sign}{:02}{:02}{:02}", s / 3600, s / 60 % 60, s % 60)
    }
}

fn observance(change: &Change, rule: Option<String>) -> Component {
    let mut c = Component::new(if change.summer { "DAYLIGHT" } else { "STANDARD" });
    c.push(ContentLine::new("DTSTART", &change.local.format("%Y%m%dT%H%M%S").to_string()));
    c.push(ContentLine::new("TZOFFSETFROM", &offset_text(change.from)));
    c.push(ContentLine::new("TZOFFSETTO", &offset_text(change.to)));
    if !change.name.is_empty() {
        c.push(ContentLine::text_value("TZNAME", &change.name));
    }
    if let Some(rule) = rule {
        c.push(ContentLine::new("RRULE", &rule));
    }
    c
}

/// The yearly rule all of `same` (one change, year after year) follow: the nth or the last weekday of a
/// month.
fn yearly(same: &[&Change]) -> Option<String> {
    let first = same.first()?;
    let place = |c: &Change| nth_weekday_of_month(c.local.date());
    let alike = same.iter().all(|c| {
        c.local.month() == first.local.month()
            && c.local.weekday() == first.local.weekday()
            && c.local.time() == first.local.time()
            && (c.from, c.to) == (first.from, first.to)
    });
    if !alike {
        return None;
    }
    let nth = if same.iter().all(|c| place(c).1) {
        -1
    } else if same.iter().all(|c| place(c).0 == place(first).0) {
        i32::from(place(first).0)
    } else {
        return None;
    };
    Some(format!(
        "FREQ=YEARLY;BYMONTH={};BYDAY={nth}{}",
        first.local.month(),
        weekday_code(first.local.weekday())
    ))
}

/// How many years ahead a zone without a yearly rule is written out.
const YEARS_WRITTEN: i32 = 12;

/// The `VTIMEZONE` of `tz` for an event that begins in `year`.
#[must_use]
pub fn vtimezone(tz: Tz, year: i32) -> Component {
    let mut zone = Component::new("VTIMEZONE");
    zone.push(ContentLine::new("TZID", tz.name()));
    let years: Vec<Vec<Change>> = (year - 1..=year + 6).map(|y| changes(tz, y)).collect();
    let mut parts: Vec<Component> = Vec::new();
    if years.iter().all(Vec::is_empty) {
        let at = NaiveDate::from_ymd_opt(1970, 1, 1).unwrap_or_default().and_time(NaiveTime::MIN);
        let now = NaiveDate::from_ymd_opt(year, 6, 1).unwrap_or_default().and_time(NaiveTime::MIN);
        let offset = tz.offset_from_utc_datetime(&now);
        let seconds = offset.fix().local_minus_utc();
        let name = offset.abbreviation().map(str::to_string).unwrap_or_default();
        parts.push(observance(&Change { local: at, from: seconds, to: seconds, summer: false, name }, None));
    } else {
        let count = years[0].len();
        let rules: Option<Vec<Component>> = if count > 0 && years.iter().all(|y| y.len() == count) {
            (0..count)
                .map(|i| {
                    let same: Vec<&Change> = years.iter().map(|y| &y[i]).collect();
                    yearly(&same).map(|rule| observance(same[0], Some(rule)))
                })
                .collect()
        } else {
            None
        };
        parts = rules.unwrap_or_else(|| {
            (year - 1..=year + YEARS_WRITTEN)
                .flat_map(|y| changes(tz, y))
                .map(|change| observance(&change, None))
                .collect()
        });
    }
    zone.nodes.extend(parts.into_iter().map(crate::doc::Node::Component));
    zone
}

#[cfg(test)]
#[path = "zones_test.rs"]
mod zones_test;

//! An event's text (iCalendar): what a calendar shows of it ([`view`]), and a change of it made in the text
//! itself ([`edit`], [`leave_out`], [`create`]).
//!
//! One text (one entry on the server) holds one event: the event itself, or a series and those of its dates
//! that were changed (`RECURRENCE-ID`). The calendar shows wall-clock times of the reader, a repeat rule and
//! the days left out; the text knows zones, seconds, rules the app has no word for. So:
//!
//! - [`view`] gives one [`Shown`] for the event or the series, and one for every date that is on its own: a
//!   changed one, one whose hour is another here because the two zones change their clocks on different days,
//!   and every date of a series whose rule the app cannot say.
//! - [`edit`] takes what was shown before and after the change and writes only the difference: a new title
//!   leaves the times alone, down to the second and the zone; a series that is moved takes its left-out and
//!   changed dates with it.
//! - An invitation belongs to who sent it: here only its reminder changes ([`EditError::NotTheOrganizer`]).
//!   Mail about invitations is the mail program's: people added here are marked `SCHEDULE-AGENT=CLIENT`,
//!   so the server sends nothing in their name.

use std::collections::BTreeSet;

use azul_pim::{
    content_line::{escape_text, unescape_text, ContentLine},
    mail_address::{is_email, parse_mailbox},
    rrule::Rule,
};
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use chrono_tz::Tz;

use crate::{
    doc::{Component, Doc, DocError, Node},
    limits::{OCCURRENCES_MAX, OTHER_EVENTS_MAX, OVERRIDES_MAX, RULE_MAX, SERIES_DAYS_MAX, SHOWN_BYTES_MAX},
    zones::{parse_local, vtimezone, Zone, Zones},
};

/// A time as an event writes it.
#[derive(Debug, Clone, PartialEq)]
pub enum Moment {
    /// A whole day.
    Day(NaiveDate),
    /// A wall-clock time in a zone.
    At(NaiveDateTime, Zone),
}

impl Moment {
    /// The day it is on, by its own zone.
    fn day(&self) -> NaiveDate {
        match self {
            Moment::Day(day) => *day,
            Moment::At(at, _) => at.date(),
        }
    }

    /// The same time of day on `day`.
    fn on(&self, day: NaiveDate) -> Moment {
        match self {
            Moment::Day(_) => Moment::Day(day),
            Moment::At(at, zone) => Moment::At(day.and_time(at.time()), zone.clone()),
        }
    }

    /// The wall-clock time of the reader (midnight for a day).
    fn read_in(&self, reader: Tz) -> NaiveDateTime {
        match self {
            Moment::Day(day) => day.and_time(NaiveTime::MIN),
            Moment::At(at, Zone::Floating | Zone::Unknown(_)) => *at,
            Moment::At(at, Zone::Named(tz)) if *tz == reader => *at,
            Moment::At(at, zone) => Zone::Named(reader).at_utc(zone.to_utc(*at, reader), reader),
        }
    }

    /// Whether the two are one moment: a day and a time match when the day is the same (some programs
    /// leave out whole days of a series with times).
    fn is(&self, other: &Moment, reader: Tz) -> bool {
        match (self, other) {
            (Moment::At(a, za), Moment::At(b, zb)) => (a == b && za == zb) || za.to_utc(*a, reader) == zb.to_utc(*b, reader),
            _ => self.day() == other.day(),
        }
    }

    /// This moment, `by` later on its own clock.
    fn later(&self, by: Duration) -> Moment {
        match self {
            Moment::Day(day) => Moment::Day(day.checked_add_signed(Duration::days(by.num_days())).unwrap_or(*day)),
            Moment::At(at, zone) => Moment::At(at.checked_add_signed(by).unwrap_or(*at), zone.clone()),
        }
    }

    /// `local`, the reader's wall-clock time, written the way this moment is (its zone, or as a day).
    fn written_like(&self, local: NaiveDateTime, reader: Tz) -> Moment {
        match self {
            Moment::Day(_) => Moment::Day(local.date()),
            Moment::At(_, zone @ (Zone::Floating | Zone::Unknown(_))) => Moment::At(local, zone.clone()),
            Moment::At(_, Zone::Named(tz)) if *tz == reader => Moment::At(local, Zone::Named(*tz)),
            Moment::At(_, zone) => Moment::At(zone.at_utc(Zone::Named(reader).to_utc(local, reader), reader), zone.clone()),
        }
    }

    /// The value as iCalendar writes it.
    fn value(&self) -> String {
        match self {
            Moment::Day(day) => day.format("%Y%m%d").to_string(),
            Moment::At(at, Zone::Utc) => at.format("%Y%m%dT%H%M%SZ").to_string(),
            Moment::At(at, _) => at.format("%Y%m%dT%H%M%S").to_string(),
        }
    }

    /// The line `name` with this moment; `like` is a line of the event with the same zone, whose way of
    /// naming the zone is kept.
    fn line(&self, name: &str, like: Option<&ContentLine>) -> ContentLine {
        let line = ContentLine::new(name, &self.value());
        match self {
            Moment::Day(_) => line.with_param("VALUE", &["DATE"]),
            Moment::At(_, Zone::Utc | Zone::Floating) => line,
            Moment::At(_, zone) => {
                let tzid = like.and_then(|l| l.param_value("TZID")).map(str::to_string).or_else(|| match zone {
                    Zone::Named(tz) => Some(tz.name().to_string()),
                    Zone::Unknown(name) => Some(name.to_string()),
                    _ => None,
                });
                match tzid {
                    Some(tzid) => line.with_param("TZID", &[&tzid]),
                    None => line,
                }
            }
        }
    }
}

/// The moments a line writes (`EXDATE` may hold several).
fn moments(line: &ContentLine, zones: &Zones) -> Vec<Moment> {
    let zone = zone_of(line, zones);
    line.value.split(',').take(OVERRIDES_MAX).filter_map(|v| moment_in(line, v, &zone)).collect()
}

/// The zone the times of `line` are in, when they do not say UTC.
fn zone_of(line: &ContentLine, zones: &Zones) -> Zone {
    line.param_value("TZID").map_or(Zone::Floating, |tzid| zones.named(tzid))
}

fn moment(line: &ContentLine, value: &str, zones: &Zones) -> Option<Moment> {
    moment_in(line, value, &zone_of(line, zones))
}

fn moment_in(line: &ContentLine, value: &str, zone: &Zone) -> Option<Moment> {
    // a period (`RDATE;VALUE=PERIOD:20260610T120000Z/PT1H`) begins there; its length is the event's own
    let value = value.split('/').next().unwrap_or_default().trim();
    let whole_day = line.param_value("VALUE").is_some_and(|v| v.eq_ignore_ascii_case("DATE"));
    if whole_day || (value.len() == 8 && value.bytes().all(|b| b.is_ascii_digit())) {
        let day = NaiveDate::parse_from_str(value.get(..8)?, "%Y%m%d").ok()?;
        return (1..=9998).contains(&day.year()).then_some(Moment::Day(day));
    }
    let at = parse_local(value)?;
    Some(Moment::At(at, if value.ends_with(['Z', 'z']) { Zone::Utc } else { zone.clone() }))
}

fn moment_of(component: &Component, name: &str, zones: &Zones) -> Option<Moment> {
    component.first(name).and_then(|l| moment(l, &l.value, zones))
}

/// The longest an event or a reminder's time before it may be, in seconds: ten thousand days.
const LENGTH_MAX: i64 = 10_000 * 86_400;

/// `PT15M`, `-P1D`, `P1W` in seconds; `None` for no length, or one beyond ten thousand days.
#[must_use]
pub fn parse_duration(text: &str) -> Option<i64> {
    let text = text.trim().to_ascii_uppercase();
    let (sign, rest) = match text.as_bytes().first()? {
        b'-' => (-1, &text[1..]),
        b'+' => (1, &text[1..]),
        _ => (1, text.as_str()),
    };
    let rest = rest.strip_prefix('P')?;
    let (mut total, mut number, mut in_time, mut any) = (0_i64, String::new(), false, false);
    for c in rest.chars() {
        match c {
            'T' => in_time = true,
            '0'..='9' if number.len() < 9 => number.push(c),
            unit => {
                let n: i64 = number.parse().ok()?;
                number.clear();
                any = true;
                let seconds = match (unit, in_time) {
                    ('W', false) => 604_800,
                    ('D', false) => 86_400,
                    ('H', true) => 3_600,
                    ('M', true) => 60,
                    ('S', true) => 1,
                    _ => return None,
                };
                // a text with thousands of parts must not count past the end
                total = total.checked_add(n.checked_mul(seconds)?).filter(|t| *t <= LENGTH_MAX)?;
            }
        }
    }
    (any && number.is_empty()).then_some(sign * total)
}

/// `-PT15M`, `-PT1H`, `-P1D`, `PT0S`.
fn trigger(minutes: u32) -> String {
    match minutes {
        0 => String::from("PT0S"),
        m if m % 1440 == 0 => format!("-P{}D", m / 1440),
        m if m % 60 == 0 => format!("-PT{}H", m / 60),
        m => format!("-PT{m}M"),
    }
}

/// Which part of an entry something shown is.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Which {
    /// The event, or the whole series.
    Whole,
    /// One date of the series, named by its `RECURRENCE-ID` value as this crate writes it.
    Date(String),
    /// Another event in the same entry: it is shown and not changed.
    Other(String),
}

/// An AzMeet link an event has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meeting {
    pub link: String,
    pub server: String,
    /// The room is not registered with the server yet.
    pub pending: bool,
}

/// An event as a calendar shows it, in the reader's zone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub which: Which,
    pub title: String,
    pub location: String,
    pub notes: String,
    pub all_day: bool,
    /// The first day (of the first date of a series).
    pub day: NaiveDate,
    /// The last day of an event of whole days; `day` for any other.
    pub last_day: NaiveDate,
    pub start: NaiveTime,
    pub end: NaiveTime,
    pub repeat: Option<Rule>,
    /// The days the rule makes that are not shown with the series.
    pub except: Vec<NaiveDate>,
    pub attendees: Vec<String>,
    /// Minutes before the start.
    pub reminder: Option<u32>,
    pub meeting: Option<Meeting>,
    /// The event goes on past what is shown of it (past midnight, over days): its end here is a cut.
    pub cut: bool,
}

/// Why an event is not changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditError {
    /// The text cannot be read, or holds no event.
    Unreadable(DocError),
    /// Somebody else's invitation: only the reminder changes here.
    NotTheOrganizer,
    /// The date is none of the series.
    NoSuchDate,
    /// The entry holds several events: only the first one is changed here.
    NotAlone,
}

impl From<DocError> for EditError {
    fn from(e: DocError) -> EditError {
        EditError::Unreadable(e)
    }
}

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EditError::Unreadable(e) => e.fmt(f),
            EditError::NotTheOrganizer => f.write_str("only the organizer can change this invitation"),
            EditError::NoSuchDate => f.write_str("the series has no such date"),
            EditError::NotAlone => f.write_str("the entry holds several events"),
        }
    }
}

impl std::error::Error for EditError {}

/// Who edits, where and when.
#[derive(Debug, Clone)]
pub struct Editor<'a> {
    /// The reader's zone.
    pub zone: Tz,
    /// Now, in UTC.
    pub now: NaiveDateTime,
    /// The mail addresses of the account.
    pub me: &'a [String],
}

impl Editor<'_> {
    fn is_me(&self, address: &str) -> bool {
        self.me.iter().any(|me| me.trim().eq_ignore_ascii_case(address.trim()))
    }
}

fn last_minute() -> NaiveTime {
    NaiveTime::from_hms_opt(23, 59, 0).unwrap_or(NaiveTime::MIN)
}

fn to_the_minute(at: NaiveTime) -> NaiveTime {
    NaiveTime::from_hms_opt(at.hour(), at.minute(), 0).unwrap_or(at)
}

fn is_event(c: &Component) -> bool {
    c.name == "VEVENT"
}

fn is_date(c: &Component) -> bool {
    is_event(c) && c.first("RECURRENCE-ID").is_some()
}

fn is_cancelled(c: &Component) -> bool {
    c.first("STATUS").is_some_and(|s| s.value.trim().eq_ignore_ascii_case("CANCELLED"))
}

fn text(c: &Component, name: &str) -> String {
    c.first(name).map(|l| unescape_text(&l.value).trim().to_string()).unwrap_or_default()
}

/// The end of an event that starts at `start`: `DTEND`, else the start and `DURATION`, else the end of
/// the day (whole days) or the start itself.
fn end_of(c: &Component, start: &Moment, zones: &Zones) -> Moment {
    if let Some(end) = moment_of(c, "DTEND", zones) {
        return end;
    }
    let seconds = c.first("DURATION").and_then(|l| parse_duration(&l.value)).filter(|s| *s >= 0);
    match (start, seconds) {
        (Moment::Day(_), seconds) => start.later(Duration::days(seconds.map_or(1, |s| (s / 86_400).max(1)))),
        (_, Some(seconds)) => start.later(Duration::seconds(seconds)),
        (_, None) => start.clone(),
    }
}

/// Whether an alarm is a reminder on the screen, that long before the start: in minutes.
fn reminder_of(alarm: &Component) -> Option<u32> {
    if alarm.name != "VALARM" {
        return None;
    }
    let action = alarm.first("ACTION").map(|l| l.value.trim().to_ascii_uppercase()).unwrap_or_default();
    if !matches!(action.as_str(), "" | "DISPLAY" | "AUDIO") {
        return None;
    }
    let line = alarm.first("TRIGGER")?;
    let is = |name: &str, value: &str| line.param_value(name).is_some_and(|v| v.eq_ignore_ascii_case(value));
    if is("RELATED", "END") || is("VALUE", "DATE-TIME") {
        return None;
    }
    let seconds = parse_duration(&line.value)?;
    (seconds <= 0).then(|| u32::try_from(-seconds / 60).unwrap_or(u32::MAX))
}

fn address_of(line: &ContentLine) -> String {
    let value = line.value.trim();
    let value = if value.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("mailto:")) { &value[7..] } else { value };
    parse_mailbox(value).address
}

/// The parts of the repeat rule `text`, and which of a period's days it picks (`BYSETPOS`).
struct Repeats {
    rule: Rule,
    /// `BYSETPOS`: the app has no word for it.
    picks: Vec<i32>,
}

/// Reads `RRULE` for an event that starts at `start`; `None` for a rule nobody here can follow.
fn repeats_of(text: &str, start: &Moment, reader: Tz) -> Option<Repeats> {
    if text.len() > RULE_MAX {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    let mut picks: Vec<i32> = Vec::new();
    for part in text.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let (name, value) = part.split_once('=')?;
        let value = value.trim();
        match name.trim().to_ascii_uppercase().as_str() {
            "BYSETPOS" => {
                for pick in value.split(',').take(366) {
                    picks.push(pick.trim().parse().ok().filter(|n| *n != 0 && (-366..=366).contains(n))?);
                }
            }
            // the time of day the event has anyway
            name @ ("BYHOUR" | "BYMINUTE" | "BYSECOND") => {
                let Moment::At(at, _) = start else { return None };
                let own = match name {
                    "BYHOUR" => at.hour(),
                    "BYMINUTE" => at.minute(),
                    _ => at.second(),
                };
                if value.parse::<u32>().ok() != Some(own) {
                    return None;
                }
            }
            // the last date as a day of the event's own clock
            "UNTIL" => {
                let day = match (start, parse_local(value)) {
                    (Moment::At(at, zone), Some(until)) => {
                        let until = if value.ends_with(['Z', 'z']) { zone.at_utc(until, reader) } else { until };
                        if until.time() < at.time() {
                            until.date().pred_opt()?
                        } else {
                            until.date()
                        }
                    }
                    _ => NaiveDate::parse_from_str(value.get(..8)?, "%Y%m%d").ok()?,
                };
                parts.push(format!("UNTIL={}", day.format("%Y%m%d")));
            }
            _ => parts.push(part.to_string()),
        }
    }
    let rule = Rule::parse(&parts.join(";")).ok()?;
    // a pick among days no other part names picks nothing anybody means
    if !picks.is_empty() && rule.by_day.is_empty() && rule.by_month_day.is_empty() {
        return None;
    }
    Some(Repeats { rule, picks })
}

impl Repeats {
    /// The days of the series that begins on `first`, from `from` to `to`.
    fn days(&self, first: NaiveDate, from: NaiveDate, to: NaiveDate) -> Vec<NaiveDate> {
        use azul_pim::rrule::{Freq, RepeatEnd};
        if self.picks.is_empty() {
            return self.rule.dates(first, &[], from, to);
        }
        let (count, until) = match self.rule.end {
            RepeatEnd::Never => (None, None),
            RepeatEnd::Count(n) => (usize::try_from(n.max(1)).ok(), None),
            RepeatEnd::Until(day) => (None, Some(day)),
        };
        let end = until.map_or(to, |until| until.min(to));
        let step = i32::try_from(self.rule.interval.clamp(1, 1_000)).unwrap_or(1);
        let one = Rule { interval: 1, end: RepeatEnd::Never, ..self.rule.clone() };
        let mut all: Vec<NaiveDate> = vec![first];
        let mut turn = 0;
        // the days of one period are the rule's own, asked from the day before it
        while turn < 20_000 && count.is_none_or(|n| all.len() < n) {
            let period = match self.rule.freq {
                Freq::Monthly => azul_pim::dates::shift_month(first.year(), first.month(), i64::from(turn * step))
                    .and_then(|(y, m)| Some((NaiveDate::from_ymd_opt(y, m, 1)?, NaiveDate::from_ymd_opt(y, m, azul_pim::dates::days_in_month(y, m))?))),
                Freq::Yearly => {
                    let y = first.year() + turn * step;
                    NaiveDate::from_ymd_opt(y, 1, 1).zip(NaiveDate::from_ymd_opt(y, 12, 31))
                }
                Freq::Weekly => azul_pim::dates::start_of_week(first, self.rule.week_start)
                    .checked_add_signed(Duration::days(7 * i64::from(turn * step)))
                    .and_then(|d| Some((d, d.checked_add_signed(Duration::days(6))?))),
                Freq::Daily => return self.rule.dates(first, &[], from, to),
            };
            turn += 1;
            let Some((begin, last)) = period.filter(|(begin, _)| *begin <= end) else { break };
            // the rule always names its first day, so it is asked from a day before the period
            let before = match self.rule.freq {
                Freq::Yearly => Some(azul_pim::dates::ymd_clamped(begin.year() - 1, first.month(), first.day())),
                _ => begin.pred_opt(),
            };
            let Some(before) = before else { break };
            let days = one.dates(before, &[], begin, last);
            let len = i32::try_from(days.len()).unwrap_or(0);
            let picked: BTreeSet<NaiveDate> = self
                .picks
                .iter()
                .filter_map(|p| usize::try_from(if *p > 0 { p - 1 } else { len + p }).ok())
                .filter_map(|i| days.get(i).copied())
                .filter(|d| *d > first)
                .collect();
            all.extend(picked);
        }
        if let Some(count) = count {
            all.truncate(count);
        }
        all.retain(|d| *d >= from && *d <= end);
        all
    }
}

/// One event component as it is shown, its first date at `start`.
fn shown(c: &Component, which: Which, start: &Moment, end: &Moment, reader: Tz) -> Shown {
    let (from, to) = (start.read_in(reader), end.read_in(reader));
    let whole = matches!(start, Moment::Day(_));
    let long = !whole && to - from >= Duration::days(1);
    let (all_day, last_day, first_time, end_time, cut) = if whole {
        let last = to.date().pred_opt().unwrap_or(from.date()).max(from.date());
        (true, last, NaiveTime::MIN, last_minute(), false)
    } else if long {
        // over days: shown as the days it touches
        let last = if to.time() == NaiveTime::MIN { to.date().pred_opt().unwrap_or(to.date()) } else { to.date() };
        (true, last.max(from.date()), NaiveTime::MIN, last_minute(), true)
    } else {
        let start = to_the_minute(from.time()).min(NaiveTime::from_hms_opt(23, 58, 0).unwrap_or(NaiveTime::MIN));
        let past = to.date() > from.date();
        let mut end = if past { last_minute() } else { to_the_minute(to.time()) };
        let mut cut = past;
        if end <= start {
            // an event without a length has a box all the same
            end = if start < NaiveTime::from_hms_opt(23, 30, 0).unwrap_or(NaiveTime::MIN) { start + Duration::minutes(30) } else { last_minute() };
            cut = true;
        }
        (false, from.date(), start, end, cut)
    };
    let mut attendees: Vec<String> = Vec::new();
    let mut known: BTreeSet<String> = BTreeSet::new();
    for line in c.all("ATTENDEE") {
        let address = address_of(line);
        if is_email(&address) && known.insert(address.to_ascii_lowercase()) {
            attendees.push(address);
        }
    }
    Shown {
        which,
        title: text(c, "SUMMARY"),
        location: text(c, "LOCATION"),
        notes: text(c, "DESCRIPTION"),
        all_day,
        day: from.date(),
        last_day,
        start: first_time,
        end: end_time,
        repeat: None,
        except: Vec::new(),
        attendees,
        reminder: c.components().find_map(reminder_of),
        meeting: c.first("X-AZCAL-MEETING").map(|l| Meeting {
            link: l.value.trim().to_string(),
            server: text(c, "X-AZCAL-MEETING-SERVER"),
            pending: c.first("X-AZCAL-MEETING-PENDING").is_some(),
        }),
        cut,
    }
}

/// An entry read: the event (or series), its changed dates and its zones.
struct Entry<'a> {
    whole: Option<&'a Component>,
    dates: Vec<(Moment, &'a Component)>,
    /// Events with another UID.
    others: Vec<&'a Component>,
    zones: Zones,
}

/// The UID of the first event of a calendar: the one the entry is about.
fn main_uid(calendar: &Component) -> Option<String> {
    calendar.components().find(|c| is_event(c)).map(|c| text(c, "UID"))
}

/// Whether `c` is a changed date of the event `main` (an entry may hold others).
fn is_date_of(c: &Component, main: Option<&String>) -> bool {
    is_date(c) && Some(&text(c, "UID")) == main
}

/// The event or series the entry is about.
fn whole_of(calendar: &Component) -> Option<&Component> {
    let main = main_uid(calendar);
    calendar.components().find(|c| is_event(c) && !is_date(c) && Some(text(c, "UID")) == main)
}

fn entry_of(calendar: &Component) -> Entry<'_> {
    let main = main_uid(calendar);
    let mut out = Entry { whole: None, dates: Vec::new(), others: Vec::new(), zones: Zones::of(calendar) };
    for c in calendar.components().filter(|c| is_event(c)).take(OVERRIDES_MAX) {
        let own = Some(text(c, "UID")) == main;
        match c.first("RECURRENCE-ID") {
            None if own && out.whole.is_none() => out.whole = Some(c),
            Some(line) if own => {
                if let Some(id) = moment(line, &line.value, &out.zones) {
                    out.dates.push((id, c));
                }
            }
            _ if out.others.len() < OTHER_EVENTS_MAX => out.others.push(c),
            _ => {}
        }
    }
    out
}

/// The end of the date that starts at `date`, of a series whose first date is from `start` to `end`.
fn end_of_date(date: &Moment, start: &Moment, end: &Moment, reader: Tz) -> Moment {
    match (date, start, end) {
        (Moment::Day(_), _, _) => date.later(Duration::days((end.day() - start.day()).num_days().max(1))),
        (Moment::At(at, zone), Moment::At(from, own), Moment::At(to, theirs)) => {
            let length = theirs.to_utc(*to, reader) - own.to_utc(*from, reader);
            Moment::At(zone.at_utc(zone.to_utc(*at, reader) + length, reader), zone.clone())
        }
        _ => date.clone(),
    }
}

/// The dates of the series `c`, from `from` to `to` by its own clock, the left-out ones too: those its rule makes,
/// those it names besides, and the rule.
fn series_dates(c: &Component, start: &Moment, zones: &Zones, reader: Tz, from: NaiveDate, to: NaiveDate) -> (Vec<Moment>, Vec<Moment>, Option<Repeats>) {
    let repeats = c.first("RRULE").and_then(|l| repeats_of(&l.value, start, reader));
    let dates: Vec<Moment> = match &repeats {
        Some(repeats) => repeats.days(start.day(), from, to).into_iter().map(|day| start.on(day)).collect(),
        None => vec![start.clone()],
    };
    let mut known = NotShown::default();
    for date in &dates {
        known.add(date, reader);
    }
    let mut extra = Vec::new();
    for date in c.all("RDATE").flat_map(|l| moments(l, zones)).take(OCCURRENCES_MAX) {
        if date.day() >= from && date.day() <= to && !known.has(&date, reader) {
            known.add(&date, reader);
            extra.push(date);
        }
    }
    (dates, extra, repeats)
}

/// The dates that are not shown with a series: left out, or changed and shown on their own.
#[derive(Default)]
struct NotShown {
    /// As moments in UTC.
    at: BTreeSet<NaiveDateTime>,
    /// As days: every time of that day.
    days: BTreeSet<NaiveDate>,
    /// The days of `at`, for a series of whole days.
    days_of_at: BTreeSet<NaiveDate>,
}

impl NotShown {
    fn add(&mut self, date: &Moment, reader: Tz) {
        match date {
            Moment::Day(day) => {
                self.days.insert(*day);
            }
            Moment::At(at, zone) => {
                self.at.insert(zone.to_utc(*at, reader));
                self.days_of_at.insert(at.date());
            }
        }
    }

    fn has(&self, date: &Moment, reader: Tz) -> bool {
        match date {
            Moment::Day(day) => self.days.contains(day) || self.days_of_at.contains(day),
            Moment::At(at, zone) => self.at.contains(&zone.to_utc(*at, reader)) || self.days.contains(&at.date()),
        }
    }
}

/// What may still be worked out for one entry, all its events together.
struct Room {
    /// Dates of its series.
    days: i64,
    /// Bytes of the words that are shown with each date.
    bytes: usize,
}

impl Room {
    /// How many dates with the words of `one` there is room for.
    fn dates_of(&self, one: &Shown) -> usize {
        (self.bytes / bytes_of(one)).clamp(1, OCCURRENCES_MAX)
    }

    fn take(&mut self, dates: usize, one: &Shown) {
        self.bytes = self.bytes.saturating_sub(dates.saturating_mul(bytes_of(one)));
    }
}

/// What a date with these words takes.
fn bytes_of(shown: &Shown) -> usize {
    200 + shown.title.len() + shown.location.len() + shown.notes.len() + shown.attendees.iter().map(|a| a.len() + 24).sum::<usize>()
}

/// The last `most` of `dates`, in order: of a series that is shown date by date the nearest ones are the ones a
/// person looks for.
fn latest(mut dates: Vec<Moment>, most: usize, reader: Tz) -> Vec<Moment> {
    dates.sort_by_key(|d| d.read_in(reader));
    let too_many = dates.len().saturating_sub(most);
    dates.drain(..too_many);
    dates
}

/// What the entry `raw` shows to a reader in `reader`. The dates of a series that have to be shown on their own
/// are shown from its beginning to the day `until`. Cancelled events are not shown.
///
/// # Errors
///
/// The text cannot be read, or holds no event.
pub fn view(raw: &str, reader: Tz, until: NaiveDate) -> Result<Vec<Shown>, DocError> {
    let doc = Doc::parse(raw)?;
    let calendar = doc.root("VCALENDAR").ok_or(DocError::Missing)?;
    let entry = entry_of(calendar);
    let mut out = Vec::new();
    let mut any = false;
    let mut room = Room { days: SERIES_DAYS_MAX, bytes: SHOWN_BYTES_MAX };
    for (id, c) in &entry.dates {
        let start = moment_of(c, "DTSTART", &entry.zones).unwrap_or_else(|| id.clone());
        any = true;
        if !is_cancelled(c) {
            out.push(shown(c, Which::Date(id.value()), &start, &end_of(c, &start, &entry.zones), reader));
        }
    }
    if let Some(c) = entry.whole {
        any |= whole_shown(c, &entry.dates, &entry.zones, reader, until, &mut room, &mut out);
    }
    // A second event in one entry is against the rules of CalDAV and there all the same: shown, not changed.
    for (n, c) in entry.others.iter().enumerate() {
        let mut more = Vec::new();
        let own = |d: &&&Component| c.first("RECURRENCE-ID").is_none() && is_date(d) && text(d, "UID") == text(c, "UID");
        let changed: Vec<(Moment, &Component)> =
            entry.others.iter().filter(own).filter_map(|d| Some((moment_of(d, "RECURRENCE-ID", &entry.zones)?, *d))).collect();
        any |= whole_shown(c, &changed, &entry.zones, reader, until, &mut room, &mut more);
        out.extend(more.into_iter().map(|shown| {
            let which = match &shown.which {
                Which::Date(date) => Which::Other(format!("{n} {date}")),
                _ => Which::Other(n.to_string()),
            };
            Shown { which, ..shown }
        }));
    }
    if any {
        Ok(out)
    } else {
        Err(DocError::Missing)
    }
}

/// Shows the event or series `c`, whose changed dates are `changed`; `false` when it has no start. `room` is what is
/// left for the entry.
fn whole_shown(c: &Component, changed: &[(Moment, &Component)], zones: &Zones, reader: Tz, until: NaiveDate, room: &mut Room, out: &mut Vec<Shown>) -> bool {
    let Some(start) = moment_of(c, "DTSTART", zones) else {
        return false;
    };
    if is_cancelled(c) {
        return true;
    }
    let end = end_of(c, &start, zones);
    let mut whole = shown(c, Which::Whole, &start, &end, reader);
    if c.first("RRULE").is_none() && c.first("RDATE").is_none() {
        out.push(whole);
        return true;
    }
    // The dates one by one, from the first: what the rule of the app says of them, and what it does not.
    let to = until.succ_opt().unwrap_or(until).max(start.day());
    let from = to.checked_sub_signed(Duration::days(room.days)).map_or(start.day(), |from| from.max(start.day()));
    let (by_rule, extra, repeats) = series_dates(c, &start, zones, reader, from, to);
    room.days = room.days.saturating_sub(i64::try_from(by_rule.len()).unwrap_or(i64::MAX)).max(0);
    let mut not_shown = NotShown::default();
    let left_out: Vec<Moment> = c.all("EXDATE").flat_map(|l| moments(l, zones)).chain(changed.iter().map(|(id, _)| id.clone())).collect();
    for date in &left_out {
        not_shown.add(date, reader);
    }
    let on_its_own = |date: &Moment| shown(c, Which::Date(date.value()), date, &end_of_date(date, &start, &end, reader), reader);
    let is_shown = |date: &&Moment| !not_shown.has(date, reader);
    let most = room.dates_of(&whole);
    // The rule names days of the event's own clock: it can only be said when they are the reader's days.
    let same_days = by_rule.iter().all(|d| d.read_in(reader).date() == d.day());
    match repeats.filter(|r| r.picks.is_empty() && same_days) {
        Some(repeats) => {
            let hour = start.read_in(reader).time();
            let other: Vec<Moment> = by_rule.iter().filter(is_shown).filter(|d| d.read_in(reader).time() != hour).cloned().collect();
            let other = latest(other, most, reader);
            let extra = latest(extra.iter().filter(is_shown).cloned().collect(), most, reader);
            room.take(other.len() + extra.len(), &whole);
            let mut except: BTreeSet<NaiveDate> = left_out.iter().map(|x| x.on_clock_of(&start, reader)).collect();
            except.extend(other.iter().map(Moment::day));
            out.extend(other.iter().map(on_its_own));
            out.extend(extra.iter().map(on_its_own));
            whole.repeat = Some(repeats.rule);
            whole.except = except.into_iter().collect();
            out.push(whole);
        }
        None => {
            let all: Vec<Moment> = by_rule.iter().chain(&extra).filter(is_shown).cloned().collect();
            let all = latest(all, most, reader);
            room.take(all.len(), &whole);
            out.extend(all.iter().map(on_its_own));
        }
    }
    true
}

// ---- changes ----

/// Sets the text property `name`, or takes it out when `value` is empty.
fn set_text(c: &mut Component, name: &str, value: &str) {
    if value.is_empty() {
        c.remove(name);
    } else {
        c.set(ContentLine::text_value(name, value));
    }
}

/// A reminder on the screen, `minutes` before the start.
fn alarm(minutes: u32, title: &str) -> Component {
    let mut alarm = Component::new("VALARM");
    alarm.push(ContentLine::new("ACTION", "DISPLAY"));
    alarm.push(ContentLine::text_value("DESCRIPTION", if title.is_empty() { "-" } else { title }));
    alarm.push(ContentLine::new("TRIGGER", &trigger(minutes)));
    alarm
}

/// The reminder changed: the alarm the old one came from gets the new time; none any more takes out every
/// reminder on the screen (another one would come up in its place) and leaves the mail alarms.
fn set_reminder(c: &mut Component, minutes: Option<u32>, title: &str) {
    let Some(minutes) = minutes else {
        c.retain_components(|a| reminder_of(a).is_none());
        return;
    };
    let found = c.components_mut().find(|a| reminder_of(a).is_some());
    match found {
        Some(a) => {
            a.set(ContentLine::new("TRIGGER", &trigger(minutes)));
            // shown already, at the old time
            a.remove("ACKNOWLEDGED");
        }
        None => c.nodes.push(Node::Component(alarm(minutes, title))),
    }
}

/// The people changed: who is off the list is taken out, who is new is added so that the server writes no
/// mail to them.
fn set_attendees(c: &mut Component, before: &[String], after: &[String], editor: &Editor<'_>) {
    let has = |list: &[String], who: &str| list.iter().any(|a| a.eq_ignore_ascii_case(who));
    c.retain_lines(|l| {
        l.name != "ATTENDEE" || {
            let who = address_of(l);
            !has(before, &who) || has(after, &who)
        }
    });
    for who in after.iter().filter(|who| !has(before, who)) {
        c.push(
            ContentLine::new("ATTENDEE", &format!("mailto:{who}"))
                .with_param("ROLE", &["REQ-PARTICIPANT"])
                .with_param("PARTSTAT", &["NEEDS-ACTION"])
                .with_param("RSVP", &["TRUE"])
                .with_param("SCHEDULE-AGENT", &["CLIENT"]),
        );
    }
    if c.first("ATTENDEE").is_some() && c.first("ORGANIZER").is_none() {
        if let Some(me) = editor.me.iter().find(|me| is_email(me)) {
            c.push(ContentLine::new("ORGANIZER", &format!("mailto:{}", me.trim())));
        }
    }
}

/// The fields without the times.
fn set_fields(c: &mut Component, before: &Shown, after: &Shown, editor: &Editor<'_>) {
    if before.title != after.title {
        set_text(c, "SUMMARY", &after.title);
    }
    if before.location != after.location {
        set_text(c, "LOCATION", &after.location);
        // the place on a map is the old one's
        c.remove("X-APPLE-STRUCTURED-LOCATION");
        c.remove("GEO");
    }
    if before.notes != after.notes {
        set_text(c, "DESCRIPTION", &after.notes);
        // the same words as HTML: other programs would show the old ones
        c.remove("X-ALT-DESC");
    }
    if before.reminder != after.reminder {
        set_reminder(c, after.reminder, &after.title);
    }
    if before.attendees != after.attendees {
        set_attendees(c, &before.attendees, &after.attendees, editor);
    }
    if before.meeting != after.meeting {
        c.remove("X-AZCAL-MEETING");
        c.remove("X-AZCAL-MEETING-SERVER");
        c.remove("X-AZCAL-MEETING-PENDING");
        if let Some(meeting) = &after.meeting {
            c.push(ContentLine::new("X-AZCAL-MEETING", &meeting.link));
            c.push(ContentLine::text_value("X-AZCAL-MEETING-SERVER", &meeting.server));
            if meeting.pending {
                c.push(ContentLine::new("X-AZCAL-MEETING-PENDING", "TRUE"));
            }
        }
    }
}

/// `c` was changed now; `moved` counts its version up.
fn stamp(c: &mut Component, editor: &Editor<'_>, moved: bool) {
    let now = editor.now.format("%Y%m%dT%H%M%SZ").to_string();
    c.set(ContentLine::new("DTSTAMP", &now));
    c.set(ContentLine::new("LAST-MODIFIED", &now));
    if moved {
        let old: u64 = c.first("SEQUENCE").and_then(|l| l.value.trim().parse().ok()).unwrap_or(0);
        c.set(ContentLine::new("SEQUENCE", &old.saturating_add(1).to_string()));
    }
}

/// The new start and end, when the change moved the event; what is not changed keeps its seconds, its
/// zone and what lies behind the cut.
fn new_times(start: &Moment, end: &Moment, before: &Shown, after: &Shown, reader: Tz) -> Option<(Moment, Moment)> {
    let place = |s: &Shown| (s.all_day, s.day, s.last_day, s.start, s.end);
    if place(before) == place(after) {
        return None;
    }
    let days = |from: NaiveDate, to: NaiveDate| Duration::days((to - from).num_days());
    if after.all_day {
        return Some(if before.all_day {
            (start.later(days(before.day, after.day)), end.later(days(before.last_day, after.last_day)))
        } else {
            (Moment::Day(after.day), Moment::Day(after.last_day.succ_opt().unwrap_or(after.last_day)))
        });
    }
    let from = after.day.and_time(after.start);
    let to = after.day.and_time(after.end);
    if before.all_day {
        // times for the first time: this device's zone, unless the event has one
        let like = match start {
            Moment::Day(_) => Moment::At(from, Zone::Named(reader)),
            at @ Moment::At(..) => at.clone(),
        };
        return Some((like.written_like(from, reader), like.written_like(to, reader)));
    }
    let old = before.day.and_time(before.start);
    let new_start = if from == old { start.clone() } else { start.written_like(from, reader) };
    // The end that is shown is a cut: moved along with the start, or left where it is, it says nothing new.
    // The form gives every event a quarter of an hour at least.
    let length = |s: &Shown| (s.end - s.start).max(Duration::minutes(15));
    let same_length = length(after) == length(before);
    let new_end = if before.cut && (after.end == before.end || same_length) {
        end.later(from - old)
    } else if to == before.day.and_time(before.end) {
        end.clone()
    } else {
        end.written_like(to, reader)
    };
    Some((new_start, new_end))
}

/// Writes the start and the end into `c`.
fn set_times(c: &mut Component, old: (&Moment, &Moment), new: (&Moment, &Moment), reader: Tz) {
    let like = c.first("DTSTART").cloned();
    c.set(new.0.line("DTSTART", like.as_ref()));
    let length = |of: (&Moment, &Moment)| of.1.read_in(reader) - of.0.read_in(reader);
    if c.first("DURATION").is_some() && length(old) == length(new) {
        return;
    }
    c.remove("DURATION");
    // The line whose zone the new end is in says how that zone is named.
    let zone = |m: &Moment| if let Moment::At(_, zone) = m { Some(zone.clone()) } else { None };
    let like = if zone(new.1) == zone(old.1) { c.first("DTEND").cloned().or(like) } else { like };
    c.set(new.1.line("DTEND", like.as_ref()));
}

/// The value of `UNTIL` for a series that starts at `start` and ends with the day `last` of its own clock.
fn until(start: &Moment, last: NaiveDate, reader: Tz) -> String {
    match start {
        Moment::Day(_) => last.format("%Y%m%d").to_string(),
        Moment::At(_, Zone::Floating | Zone::Unknown(_)) => format!("{}T235959", last.format("%Y%m%d")),
        // RFC 5545, 3.3.10: with a zone the end is a time in UTC
        Moment::At(at, zone) => zone.to_utc(last.and_time(at.time()), reader).format("%Y%m%dT%H%M%SZ").to_string(),
    }
}

/// The rule `text` with its end written for a series that starts at `start`.
fn rule_ending(text: &str, last: NaiveDate, start: &Moment, reader: Tz) -> String {
    text.split(';')
        .map(|part| match part.split_once('=') {
            Some((name, _)) if name.trim().eq_ignore_ascii_case("UNTIL") => format!("UNTIL={}", until(start, last, reader)),
            _ => part.to_string(),
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// A rule of the app as the text of an event that starts at `start`.
fn rule_text(rule: &Rule, start: &Moment, reader: Tz) -> String {
    let text = rule.to_rrule(matches!(start, Moment::Day(_)));
    match rule.end {
        azul_pim::rrule::RepeatEnd::Until(last) => rule_ending(&text, last, start, reader),
        _ => text,
    }
}

/// Brings the zone's rules into the calendar when a time of it names a zone it has not.
fn ensure_zone(calendar: &mut Component, moments: &[&Moment]) {
    for moment in moments {
        let Moment::At(at, Zone::Named(tz)) = moment else { continue };
        let named: BTreeSet<String> = calendar
            .components()
            .filter(|c| is_event(c))
            .flat_map(|c| c.lines().filter_map(|l| l.parsed.param_value("TZID").map(str::to_string)).collect::<Vec<_>>())
            .collect();
        let has = calendar
            .components()
            .any(|c| c.name == "VTIMEZONE" && c.first("TZID").is_some_and(|l| l.value.trim() == tz.name()));
        if named.contains(tz.name()) && !has {
            let zone = Node::Component(vtimezone(*tz, at.year()));
            let first = calendar.nodes.iter().position(|n| matches!(n, Node::Component(_))).unwrap_or(calendar.nodes.len());
            calendar.nodes.insert(first, zone);
        }
    }
}

/// Whether the event is an invitation of somebody else to the account's owner.
fn is_invitation(c: &Component, editor: &Editor<'_>) -> bool {
    let organizer = c.first("ORGANIZER").map(address_of).filter(|a| is_email(a));
    organizer.is_some_and(|who| !editor.is_me(&who)) && c.all("ATTENDEE").any(|l| editor.is_me(&address_of(l)))
}

/// `x`, a date left out of or changed in a series, after the series moved from `old` to `new`; `repeats` are
/// the series' new rules. A series moved to another weekday takes the date along; one whose rule still names
/// the old weekday does not.
fn moved_date(x: &Moment, old: &Moment, new: &Moment, repeats: Option<&Repeats>, reader: Tz) -> Moment {
    let own = x.on_clock_of(old, reader);
    let along = own.checked_add_signed(new.day() - old.day()).unwrap_or(own);
    let is_date = |day: NaiveDate| repeats.is_some_and(|r| r.days(new.day(), day, day).contains(&day));
    let day = if along == own || is_date(along) || !is_date(own) { along } else { own };
    match x {
        // left out as a whole day: it stays one
        Moment::Day(_) if matches!(new, Moment::At(..)) && matches!(old, Moment::At(..)) => Moment::Day(day),
        _ => new.on(day),
    }
}

/// Whether a part of a rule names the time of day (`BYHOUR=9`).
fn is_time_part(part: &str) -> bool {
    let name = part.split('=').next().unwrap_or_default().trim().to_ascii_uppercase();
    matches!(name.as_str(), "BYHOUR" | "BYMINUTE" | "BYSECOND")
}

/// Puts the difference between `before` and `after`, two views of one part of the entry `raw`, into its text.
///
/// # Errors
///
/// The text cannot be read, the date is none of the series, or the event is somebody else's invitation.
pub fn edit(raw: &str, before: &Shown, after: &Shown, editor: &Editor<'_>) -> Result<String, EditError> {
    if before == after {
        return Ok(raw.to_string());
    }
    let mut doc = Doc::parse(raw)?;
    let calendar = doc.root_mut("VCALENDAR").ok_or(DocError::Missing)?;
    match &before.which {
        Which::Whole => edit_whole(calendar, before, after, editor)?,
        Which::Date(id) => edit_date(calendar, id, before, after, editor)?,
        Which::Other(_) => return Err(EditError::NotAlone),
    }
    Ok(doc.to_text())
}

/// Whether more than the reminder differs.
fn more_than_the_reminder(before: &Shown, after: &Shown) -> bool {
    let without = |s: &Shown| Shown { reminder: None, ..s.clone() };
    without(before) != without(after)
}

fn edit_whole(calendar: &mut Component, before: &Shown, after: &Shown, editor: &Editor<'_>) -> Result<(), EditError> {
    let reader = editor.zone;
    let zones = Zones::of(calendar);
    // only the dates of this event: the entry may hold others
    let main = main_uid(calendar);
    let is_own_date = |c: &Component| is_date_of(c, main.as_ref());
    let c = calendar.components_mut().find(|c| is_event(c) && !is_date(c) && Some(text(c, "UID")) == main).ok_or(DocError::Missing)?;
    if more_than_the_reminder(before, after) && is_invitation(c, editor) {
        return Err(EditError::NotTheOrganizer);
    }
    set_fields(c, before, after, editor);
    let start = moment_of(c, "DTSTART", &zones).ok_or(DocError::Missing)?;
    let end = end_of(c, &start, &zones);
    let times = new_times(&start, &end, before, after, reader);
    let new_start = times.as_ref().map_or_else(|| start.clone(), |(s, _)| s.clone());
    let new_end = times.as_ref().map_or_else(|| end.clone(), |(_, e)| e.clone());
    let new_rule = before.repeat != after.repeat;
    let mut dropped_series = false;
    if new_rule {
        match &after.repeat {
            Some(rule) => c.set(ContentLine::new("RRULE", &rule_text(rule, &new_start, reader))),
            None => {
                for name in ["RRULE", "RDATE", "EXDATE", "EXRULE"] {
                    c.remove(name);
                }
                dropped_series = true;
            }
        }
    }
    let mut moves: Option<(Moment, Moment, Option<Repeats>)> = None;
    if times.is_some() {
        let last_day = c.first("RRULE").and_then(|l| repeats_of(&l.value, &start, reader)).map(|r| r.rule.end);
        set_times(c, (&start, &end), (&new_start, &new_end), reader);
        if let (Some(_), Some(line)) = (&last_day, c.first("RRULE").cloned()) {
            // The time of day the rule repeats is the start's: the old one would contradict it.
            let kept: Vec<&str> = line.value.split(';').filter(|p| !is_time_part(p)).collect();
            c.set(ContentLine::new("RRULE", &kept.join(";")));
        }
        if let (false, Some(azul_pim::rrule::RepeatEnd::Until(last)), Some(line)) = (new_rule, last_day, c.first("RRULE").cloned()) {
            c.set(ContentLine::new("RRULE", &rule_ending(&line.value, last, &new_start, reader)));
        }
        if new_start != start {
            let repeats = c.first("RRULE").and_then(|l| repeats_of(&l.value, &new_start, reader));
            let left_out: Vec<Moment> = c.all("EXDATE").flat_map(|l| moments(l, &zones)).collect();
            if !left_out.is_empty() {
                let like = c.first("DTSTART").cloned();
                c.remove("EXDATE");
                for x in &left_out {
                    c.push(moved_date(x, &start, &new_start, repeats.as_ref(), reader).line("EXDATE", like.as_ref()));
                }
            }
            moves = Some((start.clone(), new_start.clone(), repeats));
        }
    }
    let except_changed = before.except != after.except && !dropped_series;
    let mut taken: Vec<Moment> = Vec::new();
    if except_changed {
        let like = c.first("DTSTART").cloned();
        // the dates that are out of the list again
        let back: Vec<NaiveDate> = before.except.iter().filter(|d| !after.except.contains(d)).copied().collect();
        if !back.is_empty() {
            drop_left_out(c, &zones, |x| back.contains(&x.on_clock_of(&new_start, reader)));
        }
        for day in after.except.iter().filter(|d| !before.except.contains(d)) {
            let date = new_start.on(*day);
            if !c.all("EXDATE").flat_map(|l| moments(l, &zones)).any(|x| x.is(&date, reader)) {
                c.push(date.line("EXDATE", like.as_ref()));
            }
            taken.push(date);
        }
    }
    stamp(c, editor, times.is_some() || new_rule || except_changed);
    let like = whole_of(calendar).and_then(|c| c.first("DTSTART").cloned());
    if dropped_series {
        calendar.retain_components(|c| !is_own_date(c));
    }
    if let Some((old, new, repeats)) = &moves {
        for c in calendar.components_mut().filter(|c| is_own_date(c)) {
            if let Some(id) = moment_of(c, "RECURRENCE-ID", &zones) {
                c.set(moved_date(&id, old, new, repeats.as_ref(), reader).line("RECURRENCE-ID", like.as_ref()));
            }
        }
    }
    if !taken.is_empty() {
        calendar.retain_components(|c| {
            !is_own_date(c) || !moment_of(c, "RECURRENCE-ID", &zones).is_some_and(|id| taken.iter().any(|t| t.is(&id, reader)))
        });
    }
    if new_rule && !dropped_series {
        // A changed date of the old series that is none of the new one goes with it.
        let whole = whole_of(calendar);
        let rule = whole.and_then(|c| c.first("RRULE")).and_then(|l| repeats_of(&l.value, &new_start, reader));
        let extra: Vec<Moment> = whole.map(|c| c.all("RDATE").flat_map(|l| moments(l, &zones)).collect()).unwrap_or_default();
        if let Some(rule) = rule {
            calendar.retain_components(|c| {
                let Some(id) = moment_of(c, "RECURRENCE-ID", &zones).filter(|_| is_own_date(c)) else { return true };
                let day = id.on_clock_of(&new_start, reader);
                rule.days(new_start.day(), day, day).contains(&day) || extra.iter().any(|x| x.is(&id, reader))
            });
        }
    }
    if times.is_some() {
        ensure_zone(calendar, &[&new_start, &new_end]);
    }
    Ok(())
}

/// Takes the values `out` names out of the list of left-out dates; a line none of whose values goes stays as
/// it was written.
fn drop_left_out(c: &mut Component, zones: &Zones, out: impl Fn(&Moment) -> bool) {
    c.nodes.retain_mut(|node| {
        let Node::Line(line) = node else { return true };
        if line.name() != "EXDATE" {
            return true;
        }
        let parsed = line.parsed.clone();
        let all: Vec<&str> = parsed.value.split(',').collect();
        let kept: Vec<&str> = all.iter().copied().filter(|v| !moment(&parsed, v, zones).is_some_and(|m| out(&m))).collect();
        if kept.len() < all.len() && !kept.is_empty() {
            *line = crate::doc::Line::new(ContentLine { value: kept.join(","), ..parsed.clone() });
        }
        !kept.is_empty()
    });
}

impl Moment {
    /// The day it is on by the clock of `other`.
    fn on_clock_of(&self, other: &Moment, reader: Tz) -> NaiveDate {
        match (self, other) {
            (Moment::At(at, zone), Moment::At(_, own)) if zone != own => own.at_utc(zone.to_utc(*at, reader), reader).date(),
            _ => self.day(),
        }
    }
}

/// The date `id` of the series in `calendar`, when it is one.
fn date_of_series(calendar: &Component, id: &str, zones: &Zones, reader: Tz) -> Option<(Component, Moment, Moment)> {
    let whole = whole_of(calendar)?;
    let line = whole.first("DTSTART")?;
    let start = moment(line, &line.value, zones)?;
    let end = end_of(whole, &start, zones);
    let any = |line: &ContentLine| moment(line, id, zones);
    let date = any(line).into_iter().chain(whole.all("RDATE").filter_map(any)).find(|date| {
        let (dates, extra, _) = series_dates(whole, &start, zones, reader, date.day(), date.day());
        date.value() == id && dates.iter().chain(&extra).any(|d| d.is(date, reader))
    })?;
    let date_end = end_of_date(&date, &start, &end, reader);
    Some((whole.clone(), date, date_end))
}

fn edit_date(calendar: &mut Component, id: &str, before: &Shown, after: &Shown, editor: &Editor<'_>) -> Result<(), EditError> {
    let reader = editor.zone;
    let zones = Zones::of(calendar);
    let main = main_uid(calendar);
    let is_it = |c: &Component| is_date_of(c, main.as_ref()) && moment_of(c, "RECURRENCE-ID", &zones).is_some_and(|m| m.value() == id);
    if !calendar.components().any(is_it) {
        // the first change of this date: it becomes a part of its own
        let (whole, date, end) = date_of_series(calendar, id, &zones, reader).ok_or(EditError::NoSuchDate)?;
        let mut one = whole.clone();
        for name in ["RRULE", "RDATE", "EXDATE", "EXRULE"] {
            one.remove(name);
        }
        let like = whole.first("DTSTART");
        one.set(date.line("DTSTART", like));
        if one.first("DTEND").is_some() {
            let like = whole.first("DTEND");
            // the end keeps the zone it names
            let end = match (moment_of(&whole, "DTEND", &zones), &end) {
                (Some(Moment::At(_, zone)), Moment::At(at, own)) => Moment::At(zone.at_utc(own.to_utc(*at, reader), reader), zone),
                _ => end,
            };
            one.set(end.line("DTEND", like));
        }
        one.set(date.line("RECURRENCE-ID", like));
        let at = calendar.nodes.iter().rposition(|n| matches!(n, Node::Component(c) if is_event(c))).map_or(calendar.nodes.len(), |at| at + 1);
        calendar.nodes.insert(at, Node::Component(one));
    }
    let c = calendar.components_mut().find(|c| is_it(c)).ok_or(EditError::NoSuchDate)?;
    if more_than_the_reminder(before, after) && is_invitation(c, editor) {
        return Err(EditError::NotTheOrganizer);
    }
    set_fields(c, before, after, editor);
    let start = moment_of(c, "DTSTART", &zones).ok_or(DocError::Missing)?;
    let end = end_of(c, &start, &zones);
    let times = new_times(&start, &end, before, after, reader);
    if let Some((new_start, new_end)) = &times {
        set_times(c, (&start, &end), (new_start, new_end), reader);
    }
    stamp(c, editor, times.is_some());
    if let Some((new_start, new_end)) = &times {
        ensure_zone(calendar, &[new_start, new_end]);
    }
    Ok(())
}

/// The date of the series in `raw` that is shown with the series on `day` (a changed date is not: it is
/// shown on its own).
#[must_use]
pub fn date_on(raw: &str, day: NaiveDate, reader: Tz) -> Option<Which> {
    let doc = Doc::parse(raw).ok()?;
    let calendar = doc.root("VCALENDAR")?;
    let entry = entry_of(calendar);
    let c = entry.whole?;
    let start = moment_of(c, "DTSTART", &entry.zones)?;
    let (dates, extra, _) = series_dates(c, &start, &entry.zones, reader, day - Duration::days(1), day + Duration::days(1));
    let date = dates.into_iter().chain(extra).find(|d| d.read_in(reader).date() == day)?;
    Some(Which::Date(date.value()))
}

/// The date `which` of the series in `raw`, as it is shown when it is on its own.
#[must_use]
pub fn date_shown(raw: &str, which: &Which, reader: Tz) -> Option<Shown> {
    let Which::Date(id) = which else { return None };
    let doc = Doc::parse(raw).ok()?;
    let calendar = doc.root("VCALENDAR")?;
    let zones = Zones::of(calendar);
    let main = main_uid(calendar);
    let own = calendar.components().find(|c| is_date_of(c, main.as_ref()) && moment_of(c, "RECURRENCE-ID", &zones).is_some_and(|m| m.value() == *id));
    if let Some(c) = own {
        let start = moment_of(c, "DTSTART", &zones)?;
        return Some(shown(c, which.clone(), &start, &end_of(c, &start, &zones), reader));
    }
    let (whole, date, end) = date_of_series(calendar, id, &zones, reader)?;
    Some(shown(&whole, which.clone(), &date, &end, reader))
}

/// What an entry is after a date was taken out of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Left {
    /// The entry without the date.
    Text(String),
    /// Nothing is left: the entry is deleted.
    Nothing,
}

/// Takes the date `id` out of the entry `raw` (or the whole of it).
///
/// # Errors
///
/// The text cannot be read, or the date is none of the series.
pub fn leave_out(raw: &str, which: &Which, editor: &Editor<'_>) -> Result<Left, EditError> {
    let mut doc = Doc::parse(raw)?;
    let calendar = doc.root_mut("VCALENDAR").ok_or(DocError::Missing)?;
    let id = match which {
        Which::Date(id) => id,
        Which::Other(_) => return Err(EditError::NotAlone),
        Which::Whole if entry_of(calendar).others.is_empty() => return Ok(Left::Nothing),
        Which::Whole => {
            // the other events of the entry stay
            let main = main_uid(calendar);
            calendar.retain_components(|c| !is_event(c) || Some(text(c, "UID")) != main);
            let is_empty = !calendar.components().any(is_event);
            return Ok(if is_empty { Left::Nothing } else { Left::Text(doc.to_text()) });
        }
    };
    let zones = Zones::of(calendar);
    let main = main_uid(calendar);
    let found: Option<Moment> = calendar
        .components()
        .filter(|c| is_date_of(c, main.as_ref()))
        .filter_map(|c| moment_of(c, "RECURRENCE-ID", &zones))
        .find(|m| m.value() == *id);
    let date = match found {
        Some(date) => date,
        None => date_of_series(calendar, id, &zones, editor.zone).ok_or(EditError::NoSuchDate)?.1,
    };
    calendar.retain_components(|c| {
        !is_date_of(c, main.as_ref()) || !moment_of(c, "RECURRENCE-ID", &zones).is_some_and(|m| m.is(&date, editor.zone))
    });
    // The series may stand behind its changed dates: the order in a calendar is free.
    if let Some(whole) = calendar.components_mut().find(|c| is_event(c) && !is_date(c) && Some(text(c, "UID")) == main) {
        let like = whole.first("DTSTART").cloned();
        if !whole.all("EXDATE").flat_map(|l| moments(l, &zones)).any(|x| x.is(&date, editor.zone)) {
            whole.push(date.line("EXDATE", like.as_ref()));
        }
        stamp(whole, editor, true);
    }
    let is_empty = !calendar.components().any(is_event);
    Ok(if is_empty { Left::Nothing } else { Left::Text(doc.to_text()) })
}

/// The text of a new event `shown` under `uid`.
#[must_use]
pub fn create(shown: &Shown, uid: &str, editor: &Editor<'_>) -> String {
    let mut calendar = Component::new("VCALENDAR");
    calendar.push(ContentLine::new("VERSION", "2.0"));
    calendar.push(ContentLine::new("PRODID", "-//Azlin//AzCalendar//EN"));
    let mut c = Component::new("VEVENT");
    c.push(ContentLine::text_value("UID", uid));
    let now = editor.now.format("%Y%m%dT%H%M%SZ").to_string();
    c.push(ContentLine::new("DTSTAMP", &now));
    c.push(ContentLine::new("CREATED", &now));
    let zone = || Zone::Named(editor.zone);
    let (start, end) = if shown.all_day {
        (Moment::Day(shown.day), Moment::Day(shown.last_day.succ_opt().unwrap_or(shown.last_day)))
    } else {
        (Moment::At(shown.day.and_time(shown.start), zone()), Moment::At(shown.day.and_time(shown.end), zone()))
    };
    c.push(start.line("DTSTART", None));
    c.push(end.line("DTEND", None));
    let empty = Shown {
        title: String::new(),
        location: String::new(),
        notes: String::new(),
        reminder: None,
        attendees: Vec::new(),
        meeting: None,
        ..shown.clone()
    };
    set_fields(&mut c, &empty, shown, editor);
    if let Some(rule) = &shown.repeat {
        c.push(ContentLine::new("RRULE", &rule_text(rule, &start, editor.zone)));
        for day in &shown.except {
            c.push(start.on(*day).line("EXDATE", None));
        }
    }
    calendar.nodes.push(Node::Component(c));
    ensure_zone(&mut calendar, &[&start, &end]);
    let mut out = calendar.to_text();
    if !out.ends_with('\n') {
        out.push_str("\r\n");
    }
    out
}

/// The entry `raw` as a second one beside it: another UID, `title` made of the old one, and nobody is
/// written to about it.
///
/// # Errors
///
/// The text cannot be read.
pub fn copy(raw: &str, uid: &str, title: impl Fn(&str) -> String) -> Result<String, DocError> {
    let mut doc = Doc::parse(raw)?;
    let calendar = doc.root_mut("VCALENDAR").ok_or(DocError::Missing)?;
    for c in calendar.components_mut().filter(|c| c.name != "VTIMEZONE") {
        c.set(ContentLine::text_value("UID", uid));
        let old = text(c, "SUMMARY");
        c.set(ContentLine::new("SUMMARY", &escape_text(&title(&old))));
        for node in &mut c.nodes {
            if let Node::Line(line) = node {
                if matches!(line.name(), "ATTENDEE" | "ORGANIZER") {
                    let mut parsed = line.parsed.clone();
                    parsed.params.retain(|(name, _)| name != "SCHEDULE-AGENT");
                    *line = crate::doc::Line::new(parsed.with_param("SCHEDULE-AGENT", &["CLIENT"]));
                }
            }
        }
    }
    Ok(doc.to_text())
}

#[cfg(test)]
#[path = "event_test.rs"]
mod event_test;

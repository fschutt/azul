//! iCalendar files (RFC 5545, `.ics`): reading the events of one into AzCalendar's events, and
//! writing AzCalendar's events as one, for File > Open & Export.
//!
//! Reading:
//! - Lines are unfolded first (a line break followed by a space or a tab continues the line) and
//!   text values unescaped (`\,` `\;` `\\` `\n`).
//! - Every `VEVENT` becomes an [`Imported`] event: `SUMMARY`, `LOCATION`, `DESCRIPTION`,
//!   `DTSTART` / `DTEND` (or `DURATION`), `RRULE` (`rrule.rs`'s subset), `EXDATE`, `ATTENDEE`,
//!   the first `VALARM`'s `TRIGGER` (the reminder), `UID`, and AzCalendar's own
//!   `X-AZCAL-MEETING` / `X-AZCAL-MEETING-SERVER` (an AzMeet link).
//! - Times: a date (`VALUE=DATE`) makes an all-day event (`DTEND` is the day after the last).
//!   A UTC time (`...Z`) and a time with a `TZID` are read as the moment they are and shown in
//!   the reader's zone. The `TZID`'s rules come from the file's own `VTIMEZONE` (its
//!   `STANDARD` / `DAYLIGHT` observances, their onsets made by their `RRULE`s), as RFC 5545
//!   wants. A time without either is "floating": the wall-clock time as written.
//! - An event's occurrence that was moved or cancelled (`RECURRENCE-ID`) becomes an exception
//!   of the repeating event, and, moved, an event of its own.
//! - What could not be kept as it was is said in [`IcsCalendar::notes`]: an unsupported repeat
//!   rule (its first date is kept), an unknown time zone (the time is kept as written), an event
//!   with times that runs past midnight (it ends at 23:59).
//! - A file is text of anybody: it is read up to the numbers of [`CalendarLimits`], and what is over
//!   one is said there too.
//!
//! Writing is the same subset, with times "floating" (AzCalendar's events are wall-clock times),
//! every line folded at 75 octets and ended with CRLF.

use std::collections::{BTreeMap, BTreeSet, HashSet};

// The content lines (folding, escaping, parameters) are the format vCard has too:
// azul_pim::content_line.
pub use azul_pim::content_line::{
    escape_text, fold, parse_line, unescape_text, unfold, ContentLine,
};
use azul_pim::{
    dates::{days_after, in_the_calendar},
    mail_address::{is_email, parse_mailbox},
};
use azul_storage::file_name::FileName;
use chrono::{Duration, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Timelike};

use crate::{
    event::{Event, EventError, Meeting},
    limits::{CalendarLimits, Limit},
    meet_rooms::{self, RoomKey},
    rrule::{Freq, Rule},
};

/// What an imported event without a `SUMMARY` is called (as a draft without a title is).
pub const NO_TITLE: &str = "(No title)";
/// AzCalendar's own properties: an event's AzMeet link and the meeting server that has its room.
const MEETING_PROP: &str = "X-AZCAL-MEETING";
const MEETING_SERVER_PROP: &str = "X-AZCAL-MEETING-SERVER";

/// A moment as an .ics file writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum IcsTime {
    Date(NaiveDate),
    Floating(NaiveDateTime),
    Utc(NaiveDateTime),
    Zoned(NaiveDateTime, String),
}

/// `20260930T090000` (seconds may be left out by sloppy writers).
fn parse_date_time(text: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(text, "%Y%m%dT%H%M%S")
        .or_else(|_| NaiveDateTime::parse_from_str(text, "%Y%m%dT%H%M"))
        .ok()
        .filter(|at| in_the_calendar(at.date()).is_some())
}

/// One DATE or DATE-TIME value of a line with `params`.
fn parse_time_value(value: &str, value_date: bool, tzid: Option<&str>) -> Option<IcsTime> {
    let value = value.trim();
    if value_date || (value.len() == 8 && value.bytes().all(|b| b.is_ascii_digit())) {
        return NaiveDate::parse_from_str(value.get(..8)?, "%Y%m%d")
            .ok()
            .and_then(in_the_calendar)
            .map(IcsTime::Date);
    }
    if let Some(utc) = value.strip_suffix('Z').or_else(|| value.strip_suffix('z')) {
        return parse_date_time(utc).map(IcsTime::Utc);
    }
    let local = parse_date_time(value)?;
    Some(match tzid {
        Some(zone) => IcsTime::Zoned(local, zone.to_string()),
        None => IcsTime::Floating(local),
    })
}

/// The DATE / DATE-TIME values of `line` (a comma list for EXDATE).
fn parse_times(line: &ContentLine) -> Vec<IcsTime> {
    let value_date = line
        .param_value("VALUE")
        .is_some_and(|v| v.eq_ignore_ascii_case("DATE"));
    let tzid = line.param_value("TZID");
    line.value
        .split(',')
        .filter_map(|v| parse_time_value(v, value_date, tzid))
        .collect()
}

/// `+0200` / `-0530` / `+023000` as seconds east of UTC.
fn parse_offset(text: &str) -> Option<i32> {
    let text = text.trim();
    let (sign, digits) = match text.as_bytes().first()? {
        b'+' => (1, &text[1..]),
        b'-' => (-1, &text[1..]),
        _ => (1, text),
    };
    if !(digits.len() == 4 || digits.len() == 6) || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hours: i32 = digits[..2].parse().ok()?;
    let minutes: i32 = digits[2..4].parse().ok()?;
    let seconds: i32 = if digits.len() == 6 {
        digits[4..6].parse().ok()?
    } else {
        0
    };
    Some(sign * (hours * 3600 + minutes * 60 + seconds))
}

/// Why a text is no length of time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LengthError {
    /// It is not written as iCalendar writes one.
    NotALength,
    /// It is one, and longer than time is reckoned: `P9999999999999W`.
    TooLong,
}

/// A duration as iCalendar writes it (`PT15M`, `-P1D`, `P1W`, `-PT1H30M`), in seconds.
pub fn parse_duration(text: &str) -> Result<i64, LengthError> {
    use LengthError::{NotALength, TooLong};
    let text = text.trim();
    let (sign, rest) = match text.as_bytes().first() {
        Some(b'-') => (-1, &text[1..]),
        Some(b'+') => (1, &text[1..]),
        _ => (1, text),
    };
    let rest = rest.strip_prefix(['P', 'p']).ok_or(NotALength)?;
    let mut total: i64 = 0;
    let mut number = String::new();
    let mut in_time = false;
    let mut any = false;
    for c in rest.chars() {
        match c.to_ascii_uppercase() {
            'T' => in_time = true,
            d if d.is_ascii_digit() => number.push(d),
            unit => {
                let seconds: i64 = match (unit, in_time) {
                    ('W', false) => 7 * 86_400,
                    ('D', false) => 86_400,
                    ('H', true) => 3_600,
                    ('M', true) => 60,
                    ('S', true) => 1,
                    _ => return Err(NotALength),
                };
                if number.is_empty() {
                    return Err(NotALength);
                }
                // only digits: what is no number of 64 bits is too large for one
                let n: i64 = number.parse().map_err(|_| TooLong)?;
                number.clear();
                any = true;
                total = n
                    .checked_mul(seconds)
                    .and_then(|part| total.checked_add(part))
                    .ok_or(TooLong)?;
            }
        }
    }
    if any && number.is_empty() {
        Ok(sign * total)
    } else {
        Err(NotALength)
    }
}

/// One observance of a `VTIMEZONE` (`STANDARD` or `DAYLIGHT`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Observance {
    /// The first onset, in the local time it replaces.
    start: NaiveDateTime,
    offset_from: i32,
    offset_to: i32,
    rule: Option<Rule>,
    rdates: Vec<NaiveDateTime>,
}

/// The most dates that the rule of one part of a zone makes in a year. The rules of real zones make one.
const ONSETS_A_YEAR: usize = 4;

/// The onsets of one part of a zone.
enum Onsets {
    Found(Vec<NaiveDateTime>),
    /// The rule is none that a clock is changed by: every day, or many times a year.
    TooMany,
}

impl Observance {
    /// All its onsets up to the year 2200; after that the clock is not changed any more.
    fn onsets(&self) -> Onsets {
        let mut onsets = vec![self.start];
        onsets.extend(&self.rdates);
        if let Some(rule) = &self.rule {
            let first = self.start.date();
            let a_year = days_after(first, 366).unwrap_or(first);
            if rule.freq != Freq::Yearly || rule.dates(first, &[], first, a_year).len() > ONSETS_A_YEAR {
                return Onsets::TooMany;
            }
            let last = NaiveDate::from_ymd_opt(2200, 1, 1).map_or(first, |last| last.max(first));
            let time = self.start.time();
            onsets.extend(rule.dates(first, &[], first, last).into_iter().map(|day| day.and_time(time)));
        }
        Onsets::Found(onsets)
    }
}

/// A `VTIMEZONE`'s rules: which UTC offset is in force at a local time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneRules {
    /// The offset (seconds east) before the first change.
    before: i32,
    /// When the clock is changed, in order, and the offset from then on. Made once: a file asks for every time that it holds.
    changes: Vec<(NaiveDateTime, i32)>,
}

impl ZoneRules {
    /// The UTC offset (seconds east) in force at the local time `at`: that of the latest change at or before it.
    fn offset_at(&self, at: NaiveDateTime) -> i32 {
        let passed = self.changes.partition_point(|(onset, _)| *onset <= at);
        match passed.checked_sub(1).and_then(|last| self.changes.get(last)) {
            Some((_, offset)) => *offset,
            None => self.before,
        }
    }
}

/// An event read from an .ics file, before it is an AzCalendar event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    pub uid: String,
    pub title: String,
    pub location: String,
    pub notes: String,
    pub date: NaiveDate,
    pub start: NaiveTime,
    pub end: NaiveTime,
    pub all_day: bool,
    pub last_day: NaiveDate,
    pub repeat: Option<Rule>,
    pub except: Vec<NaiveDate>,
    pub attendees: Vec<String>,
    pub reminder: Option<u32>,
    pub meeting: Option<Meeting>,
}

impl Imported {
    /// The AzCalendar event: id `id`, in the calendar `calendar`.
    pub fn to_event(&self, id: &str, calendar: &str) -> Result<Event, EventError> {
        Event {
            id: id.to_string(),
            title: self.title.clone(),
            date: self.date,
            start: self.start,
            end: self.end,
            meeting: self.meeting.clone(),
            all_day: self.all_day,
            last_day: self.last_day,
            location: self.location.clone(),
            notes: self.notes.clone(),
            attendees: self.attendees.clone(),
            reminder: self.reminder,
            calendar: calendar.to_string(),
            repeat: self.repeat.clone(),
            except: self.except.clone(),
            uid: self.uid.clone(),
        }
        .check()
    }
}

/// What an .ics file holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IcsCalendar {
    /// The calendar's name (`X-WR-CALNAME`).
    pub name: Option<String>,
    pub events: Vec<Imported>,
    /// What could not be kept as it was, for the user (the app says each).
    pub notes: Vec<ImportNote>,
}

/// What an import could not keep as it was: data an app says to the user in the window's
/// language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportNote {
    /// The time zone (its `TZID`) has no rules in the file: its times are kept as written.
    ZoneWithoutRules(String),
    /// The event (its title) has no start: it is left out.
    NoStart(String),
    /// The event runs past midnight: here it ends at 23:59 on its first day.
    PastMidnight(String),
    /// The event's repeat rule is none AzCalendar keeps (`why`, the rule reader's words): only
    /// its first date is imported.
    FirstDateOnly { title: String, why: String },
    /// The event is cancelled: it is left out.
    Cancelled(String),
    /// This many items that are no events (tasks, journal entries) are left out.
    NotEvents(usize),
    /// The event (its title) has more than an event may have. [`Limit::Days`]: it is left out. [`Limit::Repeat`]: only its first date
    /// is imported. Any other: a text is cut, the attendees after the last one that counts are left out, or the reminder is.
    OverLimit { title: String, limit: Limit },
}

/// What is said and counted while a file is read.
struct Reading<'a> {
    limits: &'a CalendarLimits,
    notes: Vec<ImportNote>,
    /// The zones without rules that a note names already.
    zones_said: HashSet<String>,
    /// What the rules so far cost ([`Rule::work`]).
    repeat_work: u64,
}

impl Reading<'_> {
    fn over(&mut self, title: &str, limit: Limit) {
        self.notes.push(ImportNote::OverLimit {
            title: title.to_string(),
            limit,
        });
    }

    fn zone(&mut self, without_rules: Option<String>) {
        if let Some(tzid) = without_rules {
            if self.zones_said.insert(tzid.clone()) {
                self.notes.push(ImportNote::ZoneWithoutRules(tzid));
            }
        }
    }

    /// `rule` when the file may still have it. Once its rules have cost what they may, no other one is even tried.
    fn repeat(&mut self, rule: Rule, first: NaiveDate, days: i64) -> Result<Rule, Limit> {
        if self.repeat_work >= self.limits.file_repeat_work {
            return Err(Limit::Repeat);
        }
        let work = rule.work(first, days);
        self.repeat_work = self.repeat_work.saturating_add(work);
        if work > self.limits.repeat_work {
            return Err(Limit::Repeat);
        }
        Ok(rule)
    }
}

/// A text of the file, unescaped.
enum TextRead {
    Whole(String),
    /// Its first characters: it has more than it may have.
    Cut(String),
}

/// The text of `line` without the blanks at its end, up to `most` characters.
fn text_within(line: Option<&ContentLine>, most: usize) -> TextRead {
    let text = line.map(|l| unescape_text(&l.value)).unwrap_or_default();
    let text = text.trim_end();
    match text.char_indices().nth(most) {
        None => TextRead::Whole(text.to_string()),
        Some((end, _)) => TextRead::Cut(text[..end].to_string()),
    }
}

/// The deepest nesting that is kept: an alarm in an event in a calendar is three. The components are a tree that is walked (and freed) by
/// recursion, so a file of nothing but `BEGIN:X` must not make it as deep as it is long; what is deeper is left out.
const MAX_DEPTH: usize = 16;

/// A component's lines, as read.
#[derive(Debug, Default)]
struct Component {
    name: String,
    lines: Vec<ContentLine>,
    children: Vec<Component>,
}

impl Component {
    fn first(&self, name: &str) -> Option<&ContentLine> {
        self.lines.iter().find(|l| l.name == name)
    }

    fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a ContentLine> + 'a {
        self.lines.iter().filter(move |l| l.name == name)
    }
}

/// The components of the unfolded `lines`, nested by BEGIN / END.
fn components(lines: &[String]) -> Vec<Component> {
    let mut stack: Vec<Component> = vec![Component::default()];
    // how many components too deep are open
    let mut below = 0usize;
    for raw in lines {
        let Ok(line) = parse_line(raw) else {
            continue;
        };
        match line.name.as_str() {
            "BEGIN" if stack.len() > MAX_DEPTH => below += 1,
            "END" if below > 0 => below -= 1,
            _ if below > 0 => {}
            "BEGIN" => stack.push(Component {
                name: line.value.trim().to_ascii_uppercase(),
                ..Component::default()
            }),
            "END" if stack.len() > 1 => {
                if let Some(done) = stack.pop() {
                    if let Some(parent) = stack.last_mut() {
                        parent.children.push(done);
                    }
                }
            }
            _ => {
                if let Some(top) = stack.last_mut() {
                    top.lines.push(line);
                }
            }
        }
    }
    // An unclosed component still counts.
    while stack.len() > 1 {
        if let Some(done) = stack.pop() {
            if let Some(parent) = stack.last_mut() {
                parent.children.push(done);
            }
        }
    }
    stack.pop().map(|root| root.children).unwrap_or_default()
}

/// One `STANDARD` or `DAYLIGHT` part; `None` when one of its lines is missing or is not read.
fn observance(part: &Component, limits: &CalendarLimits) -> Option<Observance> {
    let start = match parse_times(part.first("DTSTART")?).into_iter().next()? {
        IcsTime::Floating(t) | IcsTime::Utc(t) | IcsTime::Zoned(t, _) => t,
        IcsTime::Date(d) => d.and_time(NaiveTime::MIN),
    };
    Some(Observance {
        start,
        offset_from: parse_offset(&part.first("TZOFFSETFROM")?.value)?,
        offset_to: parse_offset(&part.first("TZOFFSETTO")?.value)?,
        rule: part.first("RRULE").and_then(|l| Rule::parse(&l.value).ok()),
        rdates: part
            .all("RDATE")
            .flat_map(parse_times)
            .map(|t| match t {
                IcsTime::Floating(t) | IcsTime::Utc(t) | IcsTime::Zoned(t, _) => t,
                IcsTime::Date(d) => d.and_time(NaiveTime::MIN),
            })
            // one more than there may be, which the zone then is refused for
            .take(limits.zone_changes + 1)
            .collect(),
    })
}

/// What a `VTIMEZONE` says.
enum ZoneRead {
    Rules(ZoneRules),
    /// No part of it can be read, or it is over a limit: its times are kept as they are written, as those of an unknown zone.
    Unusable,
}

/// A `VTIMEZONE`'s rules. `parts` counts the parts of all the zones of the file.
fn zone_rules(zone: &Component, limits: &CalendarLimits, parts: &mut usize) -> ZoneRead {
    let mut first: Option<(NaiveDateTime, i32)> = None;
    let mut changes: Vec<(NaiveDateTime, i32)> = Vec::new();
    for part in zone.children.iter().filter(|c| c.name == "STANDARD" || c.name == "DAYLIGHT") {
        *parts += 1;
        if *parts > limits.zone_parts {
            return ZoneRead::Unusable;
        }
        let Some(observance) = observance(part, limits) else {
            continue;
        };
        if first.is_none_or(|(start, _)| observance.start < start) {
            first = Some((observance.start, observance.offset_from));
        }
        match observance.onsets() {
            Onsets::Found(onsets) => changes.extend(onsets.into_iter().map(|onset| (onset, observance.offset_to))),
            Onsets::TooMany => return ZoneRead::Unusable,
        }
        if changes.len() > limits.zone_changes {
            return ZoneRead::Unusable;
        }
    }
    let Some((_, before)) = first else {
        return ZoneRead::Unusable;
    };
    changes.sort_by_key(|(onset, _)| *onset);
    ZoneRead::Rules(ZoneRules { before, changes })
}

/// The zones every reader knows without a `VTIMEZONE`.
fn is_utc_name(tzid: &str) -> bool {
    matches!(
        tzid.trim().to_ascii_uppercase().as_str(),
        "UTC" | "Z" | "GMT" | "ETC/UTC" | "ETC/GMT" | "ZULU"
    )
}

/// Reads times into the reader's zone.
struct Clock<'a, Tz: TimeZone> {
    zone: &'a Tz,
    zones: &'a BTreeMap<String, ZoneRules>,
}

/// A time read into the reader's zone: a day (all day) or a local date and time; and the
/// unknown time zone, when the time was kept as written for want of its rules.
enum Read {
    Day(NaiveDate),
    At(NaiveDateTime),
}

impl<Tz: TimeZone> Clock<'_, Tz> {
    fn local_of_utc(&self, utc: NaiveDateTime) -> NaiveDateTime {
        self.zone.from_utc_datetime(&utc).naive_local()
    }

    /// `time` in the reader's zone; `Err(tzid)` alongside the time as written for a zone whose
    /// rules are unknown.
    fn read(&self, time: &IcsTime) -> (Read, Option<String>) {
        match time {
            IcsTime::Date(d) => (Read::Day(*d), None),
            IcsTime::Floating(t) => (Read::At(*t), None),
            IcsTime::Utc(t) => (Read::At(self.local_of_utc(*t)), None),
            IcsTime::Zoned(t, tzid) => {
                if is_utc_name(tzid) {
                    return (Read::At(self.local_of_utc(*t)), None);
                }
                match self.zones.get(tzid).map(|zone| zone.offset_at(*t)) {
                    Some(offset) => (
                        Read::At(self.local_of_utc(*t - Duration::seconds(i64::from(offset)))),
                        None,
                    ),
                    None => (Read::At(*t), Some(tzid.clone())),
                }
            }
        }
    }
}

/// The last minute of a day: where an event that runs past midnight ends here.
fn last_minute() -> NaiveTime {
    NaiveTime::from_hms_opt(23, 59, 0).unwrap_or(NaiveTime::MIN)
}

/// The AzMeet meeting an event's link line names, if it names a room by its id.
fn meeting_of(event: &Component) -> Option<Meeting> {
    let link = event
        .first(MEETING_PROP)
        .or_else(|| event.first("URL"))?
        .value
        .trim()
        .to_string();
    if !matches!(meet_rooms::parse_room_link(&link), Some(RoomKey::Id(_))) {
        return None;
    }
    let server = event
        .first(MEETING_SERVER_PROP)
        .map(|l| unescape_text(l.value.trim()))
        .unwrap_or_default();
    Some(Meeting {
        link,
        server,
        code: String::new(),
        expires: String::new(),
        starts_at: String::new(),
        ends_at: String::new(),
        // Who made it registered it, or will: this copy does not register it again.
        pending: false,
    })
}

/// The first alarm of an event that is relative to its start.
enum Alarm {
    None,
    /// This many minutes before.
    Before(u32),
    /// Longer before the start than a reminder may be.
    TooEarly,
}

/// The reminder of the event's first alarm that is relative to its start.
fn reminder_of(event: &Component, limits: &CalendarLimits) -> Alarm {
    event
        .children
        .iter()
        .filter(|c| c.name == "VALARM")
        .find_map(|alarm| {
            let trigger = alarm.first("TRIGGER")?;
            if trigger
                .param_value("RELATED")
                .is_some_and(|r| r.eq_ignore_ascii_case("END"))
                || trigger
                    .param_value("VALUE")
                    .is_some_and(|v| v.eq_ignore_ascii_case("DATE-TIME"))
            {
                return None;
            }
            match parse_duration(&trigger.value) {
                Ok(seconds) if seconds > 0 => None,
                Ok(seconds) => match u32::try_from(-(seconds / 60)) {
                    Ok(minutes) if minutes <= limits.reminder_minutes => Some(Alarm::Before(minutes)),
                    _ => Some(Alarm::TooEarly),
                },
                Err(LengthError::TooLong) => Some(Alarm::TooEarly),
                Err(LengthError::NotALength) => None,
            }
        })
        .unwrap_or(Alarm::None)
}

/// The day of a RECURRENCE-ID / EXDATE time in the reader's zone.
fn day_of(read: Read) -> NaiveDate {
    match read {
        Read::Day(d) => d,
        Read::At(t) => t.date(),
    }
}

/// One VEVENT; `None` when it is left out, which a note of `reading` says.
fn imported<Tz: TimeZone>(
    event: &Component,
    clock: &Clock<'_, Tz>,
    reading: &mut Reading<'_>,
) -> Option<(Imported, Option<NaiveDate>, bool)> {
    let limits = reading.limits;
    let title = match text_within(event.first("SUMMARY"), limits.title_chars) {
        TextRead::Whole(title) if title.is_empty() => String::from(NO_TITLE),
        TextRead::Whole(title) => title,
        TextRead::Cut(title) => {
            reading.over(&title, Limit::Title);
            title
        }
    };
    let Some(start) = event
        .first("DTSTART")
        .and_then(|l| parse_times(l).into_iter().next())
    else {
        reading.notes.push(ImportNote::NoStart(title));
        return None;
    };
    let (start, zone) = clock.read(&start);
    reading.zone(zone);
    let end = event
        .first("DTEND")
        .and_then(|l| parse_times(l).into_iter().next())
        .map(|t| {
            let (read, zone) = clock.read(&t);
            reading.zone(zone);
            read
        });
    let duration = match event.first("DURATION").map(|l| parse_duration(&l.value)) {
        Some(Ok(seconds)) => Some(seconds),
        None | Some(Err(LengthError::NotALength)) => None,
        Some(Err(LengthError::TooLong)) => {
            reading.over(&title, Limit::Days);
            return None;
        }
    };
    let (date, start_time, end_time, all_day, last_day) = match start {
        Read::Day(first) => {
            let last = match end {
                Some(Read::Day(after)) => after.pred_opt(),
                Some(Read::At(t)) => Some(t.date()),
                None => days_after(first, duration.map_or(0, |s| (s / 86_400 - 1).max(0))),
            };
            let last = last.map(|last| last.max(first));
            let Some(last) = last.filter(|last| (*last - first).num_days() <= limits.days) else {
                reading.over(&title, Limit::Days);
                return None;
            };
            (first, NaiveTime::MIN, last_minute(), true, last)
        }
        Read::At(at) => {
            let end_at = match end {
                Some(Read::At(t)) => Some(t),
                Some(Read::Day(d)) => Some(d.and_time(NaiveTime::MIN)),
                None => Duration::try_seconds(duration.unwrap_or(3_600)).and_then(|d| at.checked_add_signed(d)),
            };
            let Some(end_at) = end_at else {
                reading.over(&title, Limit::Days);
                return None;
            };
            let start_time = NaiveTime::from_hms_opt(at.hour(), at.minute(), 0)
                .unwrap_or(NaiveTime::MIN)
                .min(NaiveTime::from_hms_opt(23, 58, 0).unwrap_or(NaiveTime::MIN));
            let mut end_time = if end_at.date() > at.date() {
                reading.notes.push(ImportNote::PastMidnight(title.clone()));
                last_minute()
            } else {
                NaiveTime::from_hms_opt(end_at.hour(), end_at.minute(), 0).unwrap_or(last_minute())
            };
            if end_time <= start_time {
                end_time = (start_time + Duration::hours(1)).min(last_minute());
                if end_time <= start_time {
                    end_time = last_minute();
                }
            }
            (at.date(), start_time, end_time, false, at.date())
        }
    };
    let mut except: BTreeSet<NaiveDate> = BTreeSet::new();
    for time in event.all("EXDATE").flat_map(parse_times) {
        let (read, zone) = clock.read(&time);
        reading.zone(zone);
        except.insert(day_of(read));
        if except.len() > limits.exceptions {
            break;
        }
    }
    let repeat = match event.first("RRULE") {
        // with some of its exceptions left out, the event would be shown on days it is not on
        Some(_) if except.len() > limits.exceptions => {
            reading.over(&title, Limit::Repeat);
            None
        }
        Some(line) => match Rule::parse(&line.value) {
            Ok(rule) => match reading.repeat(rule, date, (last_day - date).num_days()) {
                Ok(rule) => Some(rule),
                Err(limit) => {
                    reading.over(&title, limit);
                    None
                }
            },
            Err(e) => {
                reading.notes.push(ImportNote::FirstDateOnly {
                    title: title.clone(),
                    why: e.to_string(),
                });
                None
            }
        },
        None => None,
    };
    if repeat.is_none() {
        except.clear();
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut attendees: Vec<String> = Vec::new();
    for line in event.all("ATTENDEE") {
        // `mailto:ana@example.com`: the address after its scheme.
        let address = parse_mailbox(&line.value).address;
        if !is_email(&address) || !seen.insert(address.to_ascii_lowercase()) {
            continue;
        }
        if attendees.len() == limits.guests {
            reading.over(&title, Limit::Guests);
            break;
        }
        attendees.push(address);
    }
    let location = match text_within(event.first("LOCATION"), limits.location_chars) {
        TextRead::Whole(location) => location,
        TextRead::Cut(location) => {
            reading.over(&title, Limit::Location);
            location
        }
    };
    let notes = match text_within(event.first("DESCRIPTION"), limits.notes_chars) {
        TextRead::Whole(notes) => notes,
        TextRead::Cut(notes) => {
            reading.over(&title, Limit::Notes);
            notes
        }
    };
    let reminder = match reminder_of(event, limits) {
        Alarm::None => None,
        Alarm::Before(minutes) => Some(minutes),
        Alarm::TooEarly => {
            reading.over(&title, Limit::Reminder);
            None
        }
    };
    let recurrence = event
        .first("RECURRENCE-ID")
        .and_then(|l| parse_times(l).into_iter().next())
        .map(|t| day_of(clock.read(&t).0));
    let cancelled = event
        .first("STATUS")
        .is_some_and(|s| s.value.trim().eq_ignore_ascii_case("CANCELLED"));
    let event = Imported {
        uid: event
            .first("UID")
            .map(|l| unescape_text(l.value.trim()))
            .unwrap_or_default(),
        title,
        location,
        notes,
        date,
        start: start_time,
        end: end_time,
        all_day,
        last_day,
        repeat,
        except: except.into_iter().collect(),
        attendees,
        reminder,
        meeting: meeting_of(event),
    };
    Some((event, recurrence, cancelled))
}

/// Reads an .ics file's events, their times in `zone` (the reader's: `chrono::Local` in the
/// app), up to [`CalendarLimits::standard`]. `Err` when the text is no iCalendar file.
pub fn parse<Tz: TimeZone>(text: &str, zone: &Tz) -> Result<IcsCalendar, String> {
    parse_within(text, zone, &CalendarLimits::standard())
}

/// [`parse`] with other numbers.
pub fn parse_within<Tz: TimeZone>(text: &str, zone: &Tz, limits: &CalendarLimits) -> Result<IcsCalendar, String> {
    let lines = unfold(text.strip_prefix('\u{feff}').unwrap_or(text));
    let roots = components(&lines);
    let calendars: Vec<&Component> = roots.iter().filter(|c| c.name == "VCALENDAR").collect();
    if calendars.is_empty() {
        return Err(String::from(
            "this is not an iCalendar file (no BEGIN:VCALENDAR)",
        ));
    }
    let mut out = IcsCalendar::default();
    let mut zones: BTreeMap<String, ZoneRules> = BTreeMap::new();
    let mut zone_parts = 0usize;
    for cal in &calendars {
        for zone in cal.children.iter().filter(|c| c.name == "VTIMEZONE") {
            let Some(tzid) = zone.first("TZID") else {
                continue;
            };
            if let ZoneRead::Rules(rules) = zone_rules(zone, limits, &mut zone_parts) {
                zones.insert(tzid.value.trim().to_string(), rules);
            }
        }
        if out.name.is_none() {
            // the name of a calendar here, not an event of the file: a cut one is as good
            let (TextRead::Whole(name) | TextRead::Cut(name)) = text_within(cal.first("X-WR-CALNAME"), limits.title_chars);
            out.name = Some(name).filter(|name| !name.is_empty());
        }
    }
    let clock = Clock {
        zone,
        zones: &zones,
    };
    let mut masters: Vec<Imported> = Vec::new();
    let mut overrides: Vec<(Imported, NaiveDate, bool)> = Vec::new();
    let mut other = 0usize;
    let mut reading = Reading {
        limits,
        notes: Vec::new(),
        zones_said: HashSet::new(),
        repeat_work: 0,
    };
    for cal in &calendars {
        for child in &cal.children {
            match child.name.as_str() {
                "VEVENT" => {
                    let Some((event, recurrence, cancelled)) =
                        imported(child, &clock, &mut reading)
                    else {
                        continue;
                    };
                    match recurrence {
                        Some(day) => overrides.push((event, day, cancelled)),
                        None if cancelled => reading.notes.push(ImportNote::Cancelled(event.title)),
                        None => masters.push(event),
                    }
                }
                "VTIMEZONE" => {}
                _ => other += 1,
            }
        }
    }
    // the series by its UID: a file may move many occurrences of many series
    let mut series: BTreeMap<String, usize> = BTreeMap::new();
    for (n, master) in masters.iter().enumerate() {
        if !master.uid.is_empty() {
            series.entry(master.uid.clone()).or_insert(n);
        }
    }
    // the days of each series that moved or were cancelled
    let mut away: BTreeMap<usize, BTreeSet<NaiveDate>> = BTreeMap::new();
    for (mut moved, day, cancelled) in overrides {
        if let Some(n) = series.get(&moved.uid) {
            away.entry(*n).or_default().insert(day);
        }
        if !cancelled {
            moved.uid = format!("{}#{}", moved.uid, day.format("%Y%m%d"));
            moved.repeat = None;
            moved.except.clear();
            masters.push(moved);
        }
    }
    for (n, mut days) in away {
        let Some(master) = masters.get_mut(n) else {
            continue;
        };
        days.extend(master.except.drain(..));
        if days.len() > limits.exceptions {
            reading.over(&master.title, Limit::Repeat);
            master.repeat = None;
        } else {
            master.except = days.into_iter().collect();
        }
    }
    out.notes = reading.notes;
    if other > 0 {
        out.notes.push(ImportNote::NotEvents(other));
    }
    out.events = masters;
    Ok(out)
}

/// `YYYYMMDD`
fn basic_date(d: NaiveDate) -> String {
    d.format("%Y%m%d").to_string()
}

/// `YYYYMMDDTHHMMSS`
fn basic_date_time(d: NaiveDate, t: NaiveTime) -> String {
    format!("{}T{}", basic_date(d), t.format("%H%M%S"))
}

/// `-PT15M`, `-PT1H`, `-P1D`, `PT0S`: a reminder's trigger.
fn trigger_of(minutes: u32) -> String {
    match minutes {
        0 => String::from("PT0S"),
        m if m % 1440 == 0 => format!("-P{}D", m / 1440),
        m if m % 60 == 0 => format!("-PT{}H", m / 60),
        m => format!("-PT{m}M"),
    }
}

/// The events as an .ics file named `name`, stamped `stamp` (UTC, the export's time): every
/// line folded at 75 octets and ended with CRLF.
#[must_use]
pub fn write(events: &[&Event], name: &str, stamp: NaiveDateTime) -> String {
    let mut lines: Vec<String> = vec![
        String::from("BEGIN:VCALENDAR"),
        String::from("VERSION:2.0"),
        String::from("PRODID:-//azul//AzCalendar//EN"),
        String::from("CALSCALE:GREGORIAN"),
        String::from("METHOD:PUBLISH"),
        format!("X-WR-CALNAME:{}", escape_text(name)),
    ];
    let stamp = format!("{}Z", basic_date_time(stamp.date(), stamp.time()));
    for e in events {
        lines.push(String::from("BEGIN:VEVENT"));
        lines.push(format!("UID:{}", escape_text(&e.ical_uid())));
        lines.push(format!("DTSTAMP:{stamp}"));
        if e.all_day {
            lines.push(format!("DTSTART;VALUE=DATE:{}", basic_date(e.date)));
            lines.push(format!(
                "DTEND;VALUE=DATE:{}",
                basic_date(e.last_day + Duration::days(1))
            ));
        } else {
            lines.push(format!("DTSTART:{}", basic_date_time(e.date, e.start)));
            lines.push(format!("DTEND:{}", basic_date_time(e.date, e.end)));
        }
        lines.push(format!("SUMMARY:{}", escape_text(&e.title)));
        if !e.location.is_empty() {
            lines.push(format!("LOCATION:{}", escape_text(&e.location)));
        }
        if !e.notes.is_empty() {
            lines.push(format!("DESCRIPTION:{}", escape_text(&e.notes)));
        }
        if let Some(rule) = &e.repeat {
            lines.push(format!("RRULE:{}", rule.to_rrule(e.all_day)));
        }
        if !e.except.is_empty() {
            let days: Vec<String> = e
                .except
                .iter()
                .map(|d| {
                    if e.all_day {
                        basic_date(*d)
                    } else {
                        basic_date_time(*d, e.start)
                    }
                })
                .collect();
            let param = if e.all_day { ";VALUE=DATE" } else { "" };
            lines.push(format!("EXDATE{param}:{}", days.join(",")));
        }
        for who in &e.attendees {
            lines.push(format!("ATTENDEE;RSVP=TRUE:mailto:{who}"));
        }
        if let Some(m) = &e.meeting {
            lines.push(format!("{MEETING_PROP}:{}", m.link));
            lines.push(format!("{MEETING_SERVER_PROP}:{}", escape_text(&m.server)));
        }
        if let Some(minutes) = e.reminder {
            lines.push(String::from("BEGIN:VALARM"));
            lines.push(String::from("ACTION:DISPLAY"));
            lines.push(format!("DESCRIPTION:{}", escape_text(&e.title)));
            lines.push(format!("TRIGGER:{}", trigger_of(minutes)));
            lines.push(String::from("END:VALARM"));
        }
        lines.push(String::from("END:VEVENT"));
    }
    lines.push(String::from("END:VCALENDAR"));
    let mut out = String::new();
    for line in lines {
        out.push_str(&fold(&line));
        out.push_str("\r\n");
    }
    out
}

/// The file name of an export of the calendar `name`.
#[must_use]
pub fn file_name_for(name: &str) -> String {
    FileName::of_title(name, "calendar", "ics").into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    const ID: &str = "0b0f6f2e-5b8e-4c43-9a57-3f1f0d6f4b1a";
    const ROOM: &str = "a2h859hyqkfaa11nhzxfh3gd7f";

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn at(h: u32, m: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, m, 0).unwrap()
    }

    fn utc() -> FixedOffset {
        FixedOffset::east_opt(0).unwrap()
    }

    fn calendar(body: &str) -> String {
        format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//test//EN\r\n{body}END:VCALENDAR\r\n")
    }

    const BERLIN: &str = "BEGIN:VTIMEZONE\r\nTZID:Europe/Berlin\r\nBEGIN:DAYLIGHT\r\n\
        TZOFFSETFROM:+0100\r\nTZOFFSETTO:+0200\r\nTZNAME:CEST\r\nDTSTART:19700329T020000\r\n\
        RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU\r\nEND:DAYLIGHT\r\nBEGIN:STANDARD\r\n\
        TZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\nTZNAME:CET\r\nDTSTART:19701025T030000\r\n\
        RRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n";

    fn one(body: &str, zone: &FixedOffset) -> (Imported, Vec<ImportNote>) {
        let cal = parse(&calendar(body), zone).unwrap();
        assert_eq!(cal.events.len(), 1, "{:?}", cal.events);
        (cal.events[0].clone(), cal.notes)
    }

    /// 200,000 components inside each other ended the program: the tree was as deep as the file was long.
    #[test]
    fn a_file_of_components_without_end_is_read_to_a_depth() {
        let text = format!("BEGIN:VCALENDAR\r\n{}", "BEGIN:X\r\n".repeat(200_000));
        let read = parse(&text, &utc()).unwrap();
        assert!(read.events.is_empty());
        // what follows a too deep part that is closed is read
        let deep = format!("BEGIN:VCALENDAR\r\n{}{}BEGIN:VEVENT\r\nUID:a\r\nDTSTART:20261224T170000Z\r\nSUMMARY:After\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n", "BEGIN:X\r\n".repeat(50), "END:X\r\n".repeat(50));
        assert_eq!(parse(&deep, &utc()).unwrap().events.len(), 1);
    }

    #[test]
    fn durations_read_weeks_days_hours_minutes_and_seconds() {
        assert_eq!(parse_duration("-PT15M"), Ok(-900));
        assert_eq!(parse_duration("PT1H30M"), Ok(5400));
        assert_eq!(parse_duration("-P1D"), Ok(-86_400));
        assert_eq!(parse_duration("P1W"), Ok(604_800));
        assert_eq!(parse_duration("PT0S"), Ok(0));
        assert_eq!(parse_duration("P"), Err(LengthError::NotALength));
        assert_eq!(parse_duration("PT5"), Err(LengthError::NotALength));
        assert_eq!(parse_duration("15M"), Err(LengthError::NotALength));
        assert_eq!(parse_duration("P9999999999999W"), Ok(9_999_999_999_999 * 604_800));
        assert_eq!(parse_duration("P99999999999999999999W"), Err(LengthError::TooLong));
        assert_eq!(parse_duration("P9000000000000000W"), Err(LengthError::TooLong));
    }

    #[test]
    fn a_tzid_time_is_read_through_the_files_vtimezone() {
        let body = |when: &str| {
            format!(
                "{BERLIN}BEGIN:VEVENT\r\nUID:x\r\nSUMMARY:Sync\r\nDTSTART;TZID=Europe/Berlin:\
                 {when}T090000\r\nDTEND;TZID=Europe/Berlin:{when}T100000\r\nEND:VEVENT\r\n"
            )
        };
        // summer: Berlin is UTC+2, so 09:00 there is 07:00 UTC
        let (summer, notes) = one(&body("20260715"), &utc());
        assert_eq!(
            (summer.date, summer.start, summer.end),
            (d(2026, 7, 15), at(7, 0), at(8, 0))
        );
        assert!(notes.is_empty(), "{notes:?}");
        // winter: UTC+1
        let (winter, _) = one(&body("20261215"), &utc());
        assert_eq!((winter.start, winter.end), (at(8, 0), at(9, 0)));
        // a reader in UTC+2 sees the summer meeting at 09:00
        let (there, _) = one(&body("20260715"), &FixedOffset::east_opt(7200).unwrap());
        assert_eq!(there.start, at(9, 0));
        // the change itself: 29 March 2026 is the last Sunday of March
        let (before, _) = one(&body("20260328"), &utc());
        assert_eq!(before.start, at(8, 0));
        let (after, _) = one(&body("20260330"), &utc());
        assert_eq!(after.start, at(7, 0));
    }

    #[test]
    fn a_utc_time_is_shown_in_the_readers_zone_and_a_floating_one_as_written() {
        let body = "BEGIN:VEVENT\r\nSUMMARY:Call\r\nDTSTART:20260930T070000Z\r\n\
                    DTEND:20260930T073000Z\r\nEND:VEVENT\r\n";
        let (call, _) = one(body, &FixedOffset::east_opt(7200).unwrap());
        assert_eq!((call.start, call.end), (at(9, 0), at(9, 30)));
        let floating = "BEGIN:VEVENT\r\nSUMMARY:Lunch\r\nDTSTART:20260930T123000\r\n\
                        DURATION:PT45M\r\nEND:VEVENT\r\n";
        let (lunch, _) = one(floating, &FixedOffset::east_opt(7200).unwrap());
        assert_eq!((lunch.start, lunch.end), (at(12, 30), at(13, 15)));
    }

    #[test]
    fn a_tzid_without_rules_is_kept_as_written_and_said() {
        let body = "BEGIN:VEVENT\r\nSUMMARY:Sync\r\nDTSTART;TZID=Mars/Olympus:20260930T090000\r\n\
                    DTEND;TZID=Mars/Olympus:20260930T100000\r\nEND:VEVENT\r\n";
        let (sync, notes) = one(body, &utc());
        assert_eq!(sync.start, at(9, 0));
        assert_eq!(
            notes.len(),
            1,
            "one note for the zone, not one per time: {notes:?}"
        );
        assert_eq!(
            notes[0],
            ImportNote::ZoneWithoutRules(String::from("Mars/Olympus"))
        );
        // UTC by name needs no rules
        let body = body.replace("Mars/Olympus", "UTC");
        let (sync, notes) = one(&body, &FixedOffset::east_opt(3600).unwrap());
        assert_eq!(sync.start, at(10, 0));
        assert!(notes.is_empty());
    }

    #[test]
    fn a_date_is_an_all_day_event_whose_end_is_the_day_after() {
        let body = "BEGIN:VEVENT\r\nSUMMARY:Holiday\r\nDTSTART;VALUE=DATE:20261009\r\n\
                    DTEND;VALUE=DATE:20261012\r\nEND:VEVENT\r\n";
        let (holiday, _) = one(body, &utc());
        assert!(holiday.all_day);
        assert_eq!(
            (holiday.date, holiday.last_day),
            (d(2026, 10, 9), d(2026, 10, 11))
        );
        let single =
            "BEGIN:VEVENT\r\nSUMMARY:Day off\r\nDTSTART;VALUE=DATE:20261009\r\nEND:VEVENT\r\n";
        let (off, _) = one(single, &utc());
        assert_eq!(off.last_day, d(2026, 10, 9));
    }

    #[test]
    fn a_repeat_rule_and_its_exceptions_are_read_in_the_readers_zone() {
        let body = format!(
            "{BERLIN}BEGIN:VEVENT\r\nUID:standup@example.com\r\nSUMMARY:Standup\r\n\
             DTSTART;TZID=Europe/Berlin:20260930T090000\r\nDURATION:PT15M\r\n\
             RRULE:FREQ=WEEKLY;BYDAY=WE\r\nEXDATE;TZID=Europe/Berlin:20261007T090000,\
             20261014T090000\r\nEXDATE;VALUE=DATE:20261021\r\nEND:VEVENT\r\n"
        );
        let (standup, _) = one(&body, &utc());
        assert_eq!(
            standup.repeat,
            Some(Rule::parse("FREQ=WEEKLY;BYDAY=WE").unwrap())
        );
        assert_eq!(
            standup.except,
            vec![d(2026, 10, 7), d(2026, 10, 14), d(2026, 10, 21)]
        );
        assert_eq!(standup.uid, "standup@example.com");
        let event = standup.to_event(ID, "").unwrap();
        assert_eq!(
            event.starts_between(d(2026, 9, 28), d(2026, 11, 1)),
            vec![d(2026, 9, 30), d(2026, 10, 28)]
        );
    }

    #[test]
    fn a_rule_outside_the_subset_keeps_the_first_date_and_says_so() {
        let body = "BEGIN:VEVENT\r\nSUMMARY:Pills\r\nDTSTART:20260930T080000\r\n\
                    RRULE:FREQ=HOURLY;INTERVAL=8\r\nEND:VEVENT\r\n";
        let (pills, notes) = one(body, &utc());
        assert_eq!(pills.repeat, None);
        assert!(
            notes
                .iter()
                .any(|n| matches!(n, ImportNote::FirstDateOnly { title, .. } if title == "Pills")),
            "{notes:?}"
        );
    }

    #[test]
    fn a_moved_occurrence_is_an_exception_of_its_series_and_an_event_of_its_own() {
        let body = "BEGIN:VEVENT\r\nUID:s1\r\nSUMMARY:Review\r\nDTSTART:20260930T140000\r\n\
                    DTEND:20260930T150000\r\nRRULE:FREQ=WEEKLY\r\nEND:VEVENT\r\n\
                    BEGIN:VEVENT\r\nUID:s1\r\nRECURRENCE-ID:20261007T140000\r\nSUMMARY:Review (moved)\r\n\
                    DTSTART:20261008T100000\r\nDTEND:20261008T110000\r\nEND:VEVENT\r\n\
                    BEGIN:VEVENT\r\nUID:s1\r\nRECURRENCE-ID:20261014T140000\r\nSTATUS:CANCELLED\r\n\
                    DTSTART:20261014T140000\r\nEND:VEVENT\r\n";
        let cal = parse(&calendar(body), &utc()).unwrap();
        assert_eq!(cal.events.len(), 2);
        assert_eq!(cal.events[0].except, vec![d(2026, 10, 7), d(2026, 10, 14)]);
        assert_eq!(cal.events[1].title, "Review (moved)");
        assert_eq!(cal.events[1].uid, "s1#20261007");
        assert_eq!(cal.events[1].date, d(2026, 10, 8));
    }

    #[test]
    fn the_first_alarm_before_the_start_is_the_reminder() {
        let body = |trigger: &str| {
            format!(
                "BEGIN:VEVENT\r\nSUMMARY:x\r\nDTSTART:20260930T090000\r\nBEGIN:VALARM\r\n\
                 ACTION:DISPLAY\r\nTRIGGER{trigger}\r\nEND:VALARM\r\nEND:VEVENT\r\n"
            )
        };
        assert_eq!(one(&body(":-PT15M"), &utc()).0.reminder, Some(15));
        assert_eq!(one(&body(":-P1D"), &utc()).0.reminder, Some(1440));
        assert_eq!(one(&body(":PT0S"), &utc()).0.reminder, Some(0));
        assert_eq!(one(&body(";RELATED=END:-PT5M"), &utc()).0.reminder, None);
        assert_eq!(one(&body(":PT10M"), &utc()).0.reminder, None);
    }

    #[test]
    fn attendees_meeting_links_and_a_missing_title_are_read() {
        let body = format!(
            "BEGIN:VEVENT\r\nDTSTART:20260930T090000\r\nDTEND:20260930T100000\r\n\
             ATTENDEE;CN=Ana:MAILTO:ana@example.com\r\nATTENDEE:mailto:ANA@example.com\r\n\
             ATTENDEE:urn:uuid:123\r\nX-AZCAL-MEETING:azlin://meet/{ROOM}\r\n\
             X-AZCAL-MEETING-SERVER:https://meet.example.com\r\nEND:VEVENT\r\n"
        );
        let (e, _) = one(&body, &utc());
        assert_eq!(e.title, NO_TITLE);
        assert_eq!(e.attendees, vec!["ana@example.com"]);
        let m = e.meeting.unwrap();
        assert_eq!(m.link, format!("azlin://meet/{ROOM}"));
        assert_eq!(m.server, "https://meet.example.com");
        assert!(!m.pending);
    }

    #[test]
    fn an_event_past_midnight_ends_at_23_59_and_says_so() {
        let body = "BEGIN:VEVENT\r\nSUMMARY:Party\r\nDTSTART:20260930T220000\r\n\
                    DTEND:20261001T020000\r\nEND:VEVENT\r\n";
        let (party, notes) = one(body, &utc());
        assert_eq!((party.start, party.end), (at(22, 0), at(23, 59)));
        assert_eq!(notes, vec![ImportNote::PastMidnight(String::from("Party"))]);
    }

    #[test]
    fn text_that_is_no_calendar_is_refused_and_tasks_are_left_out() {
        assert!(parse("hello", &utc()).is_err());
        let body = "BEGIN:VTODO\r\nSUMMARY:Buy milk\r\nEND:VTODO\r\n";
        let cal = parse(&calendar(body), &utc()).unwrap();
        assert!(cal.events.is_empty());
        assert_eq!(cal.notes, vec![ImportNote::NotEvents(1)]);
    }

    /// Every field AzCalendar keeps survives a write and a read: text with commas, semicolons,
    /// backslashes and lines, a long note that folds, an all-day event of several days, a rule
    /// and its exceptions, attendees, a reminder and an AzMeet link.
    #[test]
    fn events_written_and_read_back_are_the_same_events() {
        let mut a = Event::create(
            ID,
            "Plan; review, \\ ship",
            d(2026, 9, 30),
            at(9, 0),
            at(10, 30),
            None,
        )
        .unwrap();
        a.location = String::from("Room 4, floor 2");
        a.notes = format!("Agenda:\n{}", "Discuss the roadmap. ".repeat(10));
        a.attendees = vec![
            String::from("ana@example.com"),
            String::from("bo@example.org"),
        ];
        a.reminder = Some(30);
        a.repeat = Some(Rule::new(Freq::Weekly).with_interval(2));
        a.except = vec![d(2026, 10, 14)];
        // What AzCalendar's `meeting::pending_meeting` makes (a link made here, not registered).
        a.meeting = Some(Meeting {
            link: format!("{}{ROOM}", crate::meet_rooms::APP_LINK_PREFIX),
            server: String::from("https://meet.example.com"),
            code: String::new(),
            expires: String::new(),
            starts_at: String::new(),
            ends_at: String::new(),
            pending: true,
        });
        let a = a.check().unwrap();
        let b = Event::create_all_day(
            "9d4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3",
            "Holiday",
            d(2026, 10, 9),
            d(2026, 10, 11),
        )
        .unwrap();
        let stamp = d(2026, 10, 1).and_time(at(6, 0));
        let text = write(&[&a, &b], "Work, mostly", stamp);
        assert!(text.ends_with("END:VCALENDAR\r\n"));
        for line in text.split("\r\n") {
            assert!(line.len() <= 75, "{} octets: {line:?}", line.len());
        }
        assert!(text.contains("DTSTAMP:20261001T060000Z"));
        let cal = parse(&text, &utc()).unwrap();
        assert_eq!(cal.name.as_deref(), Some("Work, mostly"));
        assert!(cal.notes.is_empty(), "{:?}", cal.notes);
        assert_eq!(cal.events.len(), 2);
        let ra = cal.events[0].to_event(ID, "").unwrap();
        assert_eq!(ra.uid, format!("{ID}@azcalendar"));
        // what was written, the meeting as a registered copy and the uid as written
        let expected = Event {
            uid: format!("{ID}@azcalendar"),
            meeting: a.meeting.clone().map(|m| Meeting {
                pending: false,
                ..m
            }),
            ..a.clone()
        };
        assert_eq!(ra, expected);
        let rb = cal.events[1]
            .to_event("9d4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3", "")
            .unwrap();
        assert!(rb.all_day);
        assert_eq!((rb.date, rb.last_day), (d(2026, 10, 9), d(2026, 10, 11)));
        assert_eq!(rb.title, "Holiday");
    }

    #[test]
    fn an_export_is_named_after_its_calendar() {
        assert_eq!(file_name_for("Work"), "Work.ics");
        assert_eq!(file_name_for("My cal/../x"), "My cal_.._x.ics");
        assert_eq!(file_name_for("  "), "calendar.ics");
    }
}

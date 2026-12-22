//! When reminders ring, and what the system is told about it.
//!
//! The coming [`HORIZON_DAYS`] days' reminders are handed to the system as notifications with a
//! delivery time ([`plan`]), so that they ring while no window is open: macOS, iOS, Windows and
//! Android keep them for an app that is closed, elsewhere the running process does. The system
//! only ever sees single instants, in UTC, made from the events' wall-clock times by the zone of
//! the device. One notification per occurrence, under an id of its own ([`Ring::id`]): planned
//! again it replaces itself, moved or deleted it is withdrawn ([`changes`]).
//!
//! What rang is remembered ([`Memory`], `reminders.json` in the data folder), so a reminder rings
//! once, whether the system or AzCalendar said it; one that fell into the machine's sleep, or into
//! the time AzCalendar was not running on a system that keeps nothing, rings at the next look
//! ([`due`]).

use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};

use crate::event::Event;

/// How far ahead reminders are planned.
pub const HORIZON_DAYS: i64 = 14;
/// The most notifications planned at once (iOS keeps no more).
pub const BUDGET: usize = 64;
/// The reminder of a new event with times: minutes before its start.
pub const TIMED_DEFAULT: u32 = 15;
/// The reminder of a new all-day event: 9:00 on the day before (minutes before its midnight).
pub const ALL_DAY_DEFAULT: u32 = 15 * 60;
/// How long after its time Windows still shows a toast it was given (the machine slept or was off);
/// after that it drops it.
const TOAST_MS: i64 = 5 * 60 * 1000;
/// The longest a reminder reaches ahead: a year.
const LONGEST_MINUTES: u32 = 366 * 24 * 60;
/// How long after an event's start its reminder still rings when nobody was told before (an event
/// made late, a first start).
const GRACE_MS: i64 = 5 * 60 * 1000;
/// How long after an event's end a reminder that was missed still rings.
const CATCH_UP_MS: i64 = 24 * 60 * 60 * 1000;

/// The memory's file in the data folder.
pub const FILE_NAME: &str = "reminders.json";
/// The longest memory read.
const MAX_BYTES: usize = 1024 * 1024;
/// The most rings remembered; the ones longest over go first.
const MAX_RUNG: usize = 4096;

/// The reminder a new event has.
#[must_use]
pub const fn default_minutes(all_day: bool) -> u32 {
    if all_day {
        ALL_DAY_DEFAULT
    } else {
        TIMED_DEFAULT
    }
}

/// How many minutes before its start `event` reminds. An all-day event with the 15 minutes the
/// editor gave every new event once (23:45 the evening before) reminds at the all-day default.
#[must_use]
pub fn minutes_of(event: &Event) -> Option<u32> {
    match event.reminder {
        Some(TIMED_DEFAULT) if event.all_day => Some(ALL_DAY_DEFAULT),
        minutes => minutes.map(|m| m.min(LONGEST_MINUTES)),
    }
}

/// The instant of the wall-clock time `local` in `zone`: of a time the clocks pass twice the
/// first, a time they skip an hour later.
fn instant<Tz: TimeZone>(zone: &Tz, local: NaiveDateTime) -> Option<i64> {
    zone.from_local_datetime(&local)
        .earliest()
        .or_else(|| {
            zone.from_local_datetime(&local.checked_add_signed(Duration::hours(1))?)
                .earliest()
        })
        .map(|t| t.timestamp_millis())
}

/// One reminder of one occurrence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ring {
    /// The event's id, and the day of the occurrence.
    pub event: String,
    pub day: NaiveDate,
    /// When it rings, and when the occurrence starts and ends (ms since 1970).
    pub at_ms: i64,
    pub start_ms: i64,
    pub end_ms: i64,
}

impl Ring {
    /// The id of its notification: the same however often it is planned.
    #[must_use]
    pub fn id(&self) -> String {
        ring_id(&self.event, self.day)
    }

    /// The reminder of the occurrence of `event` on `day`; `None` without one. Whole days before
    /// the start keep the time of day over a change of the clocks, an all-day event's reminder is
    /// a time of day throughout; minutes and hours before a start are that long.
    fn of<Tz: TimeZone>(event: &Event, day: NaiveDate, zone: &Tz) -> Option<Ring> {
        let minutes = i64::from(minutes_of(event)?);
        let start = day.and_time(event.start);
        let (by_clock, exactly) = if event.all_day {
            (minutes, 0)
        } else {
            (minutes - minutes % 1440, minutes % 1440)
        };
        let at = instant(zone, start.checked_sub_signed(Duration::minutes(by_clock))?)?;
        let last = day.checked_add_signed(Duration::days(event.span_days()))?;
        Some(Ring {
            event: event.id.clone(),
            day,
            at_ms: at - exactly * 60_000,
            start_ms: instant(zone, start)?,
            end_ms: instant(zone, last.and_time(event.end))?,
        })
    }
}

/// [`Ring::id`] of the occurrence of `event` on `day`.
#[must_use]
pub fn ring_id(event: &str, day: NaiveDate) -> String {
    format!("azcal.{event}.{day}")
}

/// The event and the day a notification's payload (its id) names.
#[must_use]
pub fn parse_id(text: &str) -> Option<(String, NaiveDate)> {
    let (event, day) = text.strip_prefix("azcal.")?.rsplit_once('.')?;
    (!event.is_empty()).then_some(())?;
    Some((event.to_string(), day.parse().ok()?))
}

/// The reminders of the `shown` events that ring from `from_ms` to `to_ms`, and those of the
/// occurrences that are not over at `from_ms`; soonest first.
fn rings<Tz: TimeZone>(
    events: &[Event],
    from_ms: i64,
    to_ms: i64,
    zone: &Tz,
    shown: impl Fn(&Event) -> bool,
) -> Vec<Ring> {
    let day_of = |ms: i64| {
        DateTime::<Utc>::from_timestamp_millis(ms).map(|t| t.with_timezone(zone).date_naive())
    };
    let (Some(first), Some(last)) = (day_of(from_ms), day_of(to_ms)) else {
        return Vec::new();
    };
    let mut out: Vec<Ring> = events
        .iter()
        .filter(|e| shown(e))
        .filter_map(|e| Some((e, i64::from(minutes_of(e)?))))
        .flat_map(|(e, minutes)| {
            // An occurrence that rings by `to_ms` starts at most the reminder's length later.
            let last = last
                .checked_add_signed(Duration::days(minutes / 1440 + 2))
                .unwrap_or(last);
            e.starts_between(first - Duration::days(1), last)
                .into_iter()
                .filter_map(|day| Ring::of(e, day, zone))
                .collect::<Vec<Ring>>()
        })
        .filter(|r| r.at_ms <= to_ms && (r.at_ms >= from_ms || r.end_ms >= from_ms))
        .collect();
    out.sort_by(|a, b| (a.at_ms, &a.event, a.day).cmp(&(b.at_ms, &b.event, b.day)));
    out
}

// ---- what the system is told ----

/// One notification for the system to keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    /// Its id, which is its payload too ([`parse_id`]).
    pub id: String,
    pub at_ms: i64,
    pub title: String,
    pub body: String,
}

/// The reminders after `now_ms` the system is to ring, soonest first, [`BUDGET`] at most.
#[must_use]
pub fn plan<Tz: TimeZone>(
    events: &[Event],
    now_ms: i64,
    zone: &Tz,
    shown: impl Fn(&Event) -> bool,
) -> Vec<Planned> {
    let until = now_ms.saturating_add(HORIZON_DAYS * 24 * 60 * 60 * 1000);
    rings(events, now_ms, until, zone, shown)
        .into_iter()
        .filter(|r| r.at_ms > now_ms)
        .take(BUDGET)
        .filter_map(|r| {
            let event = events.iter().find(|e| e.id == r.event)?;
            let read_on = DateTime::<Utc>::from_timestamp_millis(r.at_ms)?
                .with_timezone(zone)
                .date_naive();
            Some(said(&r, event, read_on))
        })
        .collect()
}

/// The notification of `ring`, as it reads on the day `read_on`.
#[must_use]
pub fn said(ring: &Ring, event: &Event, read_on: NaiveDate) -> Planned {
    use azul_appkit::l10n::DateStyle;
    let day = |d| crate::day_text(DateStyle::WeekdayDayMonth, d);
    let when = if event.all_day {
        match event.span_days() {
            0 => day(ring.day),
            more => format!("{} - {}", day(ring.day), day(ring.day + Duration::days(more))),
        }
    } else if ring.day == read_on {
        crate::week::time_range(event.start, event.end)
    } else {
        crate::week::draft_label(ring.day, event.start, event.end)
    };
    Planned {
        id: ring.id(),
        at_ms: ring.at_ms,
        title: event.title.clone(),
        body: if event.location.is_empty() {
            when
        } else {
            format!("{when}, {}", event.location)
        },
    }
}

/// What to post and what to withdraw so that the system keeps `next`. `posted`: what this run
/// posted last (`None`: nothing yet, everything is posted again under its own id). `held`: the ids
/// the system may still keep, from an earlier run too. What has rung by `now_ms` stays where the
/// system shows it.
#[must_use]
pub fn changes(
    posted: Option<&[Planned]>,
    held: &[Held],
    next: &[Planned],
    now_ms: i64,
) -> (Vec<Planned>, Vec<String>) {
    let post = next
        .iter()
        .filter(|p| !posted.is_some_and(|before| before.contains(p)))
        .cloned()
        .collect();
    let withdraw = held
        .iter()
        .filter(|h| h.at_ms > now_ms && !next.iter().any(|p| p.id == h.id))
        .map(|h| h.id.clone())
        .collect();
    (post, withdraw)
}

// ---- what rang ----

/// Who keeps a notification until its time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Keeper {
    /// The running app: a closed one rings nothing.
    #[default]
    Process,
    /// The system, also over a sleep.
    System,
    /// Windows: the system, but a toast is dropped some minutes after its time ([`TOAST_MS`]).
    SystemForMinutes,
}

/// Whether the user was told of a reminder that is due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Told {
    Yes,
    No,
    /// By the system or by nobody: AzCalendar was closed, and the computer was on or was not.
    Perhaps,
}

/// Whether the reminder for `at_ms` has rung when AzCalendar finds it due at `now_ms`. `given`: it
/// was handed over for that time; `running`: by this run of AzCalendar, which looks every few
/// seconds, so a time that is minutes past was slept through.
#[must_use]
pub fn told(given: bool, keeper: Keeper, running: bool, at_ms: i64, now_ms: i64) -> Told {
    match keeper {
        _ if !given => Told::No,
        Keeper::Process if !running => Told::No,
        Keeper::SystemForMinutes if now_ms - at_ms > TOAST_MS => {
            if running {
                Told::No
            } else {
                Told::Perhaps
            }
        }
        _ => Told::Yes,
    }
}

/// A notification the system was given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    pub id: String,
    pub at_ms: i64,
}

/// A reminder that rang: another time of the same occurrence (it was moved) rings again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Rung {
    id: String,
    at_ms: i64,
    /// Until when it could ring again if it were forgotten.
    until_ms: i64,
}

/// What this device knows of the reminders: what the system keeps, what rang, and when somebody
/// looked last.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    /// The last look for due reminders (ms since 1970; 0: never).
    pub seen_ms: i64,
    pub held: Vec<Held>,
    rung: Vec<Rung>,
}

impl Memory {
    /// The memory in `bytes`; an empty one for a file that is none.
    #[must_use]
    pub fn read(bytes: &[u8]) -> Memory {
        if bytes.len() > MAX_BYTES {
            return Memory::default();
        }
        serde_json::from_slice(bytes).unwrap_or_default()
    }

    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// Whether `other` knows the same, the time of the last look aside.
    #[must_use]
    pub fn says_the_same(&self, other: &Memory) -> bool {
        self.held == other.held && self.rung == other.rung
    }

    /// Some reminder is still to come.
    #[must_use]
    pub fn awaits_any(&self, now_ms: i64) -> bool {
        self.held.iter().any(|h| h.at_ms > now_ms)
    }

    /// The notification `id` is still to come: it rang, and its event was put off to later that day.
    #[must_use]
    pub fn awaits(&self, id: &str, now_ms: i64) -> bool {
        self.held.iter().any(|h| h.id == id && h.at_ms > now_ms)
    }

    fn has_rung(&self, ring: &Ring) -> bool {
        let id = ring.id();
        self.rung.iter().any(|r| r.id == id && r.at_ms == ring.at_ms)
    }

    /// The system was given this reminder for this time.
    #[must_use]
    pub fn holds(&self, ring: &Ring) -> bool {
        let id = ring.id();
        self.held.iter().any(|h| h.id == id && h.at_ms == ring.at_ms)
    }

    /// Remembers that `ring` rang, and forgets what cannot ring again.
    pub fn rang(&mut self, ring: &Ring, now_ms: i64) {
        let id = ring.id();
        self.rung.retain(|r| r.until_ms >= now_ms && r.id != id);
        self.rung.push(Rung {
            id,
            at_ms: ring.at_ms,
            until_ms: ring.end_ms.max(ring.start_ms + GRACE_MS) + CATCH_UP_MS,
        });
        if self.rung.len() > MAX_RUNG {
            self.rung.sort_by_key(|r| r.until_ms);
            self.rung.drain(..self.rung.len() - MAX_RUNG);
        }
    }
}

/// A reminder that is due.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Due {
    pub ring: Ring,
    /// The event has begun more than [`GRACE_MS`] ago: the reminder was missed.
    pub late: bool,
}

/// The reminders that are due at `now_ms` and did not ring yet, soonest first: until just after
/// the start, and for one whose time came since the last look (the machine slept, AzCalendar was
/// not running) until a day after the end.
#[must_use]
pub fn due<Tz: TimeZone>(
    events: &[Event],
    now_ms: i64,
    zone: &Tz,
    memory: &Memory,
    shown: impl Fn(&Event) -> bool,
) -> Vec<Due> {
    rings(events, now_ms - CATCH_UP_MS, now_ms, zone, shown)
        .into_iter()
        .filter_map(|ring| {
            let late = now_ms > ring.start_ms + GRACE_MS;
            let missed = memory.seen_ms > 0
                && ring.at_ms > memory.seen_ms
                && now_ms <= ring.end_ms + CATCH_UP_MS;
            ((!late || missed) && !memory.has_rung(&ring)).then_some(Due { ring, late })
        })
        .collect()
}

#[cfg(test)]
#[path = "reminders_test.rs"]
mod reminders_test;

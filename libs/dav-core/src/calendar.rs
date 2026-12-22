//! An entry as AzCalendar's events, and an event's change as a change of the entry's text ([`crate::event`]).
//!
//! One entry may be several events here: a series, and those of its dates that are on their own. Each has an
//! id made of the entry and the date, and a [`Handle`] that leads back.

use azcal_core::{
    calendars::Colour,
    event::{Event, Meeting},
    ics::NO_TITLE,
};
use chrono::NaiveDate;
use chrono_tz::Tz;

use crate::{
    doc::DocError,
    event::{self, EditError, Editor, Left, Shown, Which},
    shelf::uuid_of,
};

/// What an event of the app is a part of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handle {
    /// The calendar (its id is the collection's).
    pub calendar: String,
    /// The entry.
    pub item: String,
    pub which: Which,
}

/// How far ahead the dates of a series that are on their own are shown, in days.
const DAYS_AHEAD: i64 = 800;

/// The day up to which single dates of a series are shown, on the day `today`.
#[must_use]
pub fn horizon(today: NaiveDate) -> NaiveDate {
    today.checked_add_signed(chrono::Duration::days(DAYS_AHEAD)).unwrap_or(today)
}

/// The id of a part of an entry.
#[must_use]
pub fn event_id(item: &str, which: &Which) -> String {
    match which {
        Which::Whole => uuid_of(&["event", item]),
        Which::Date(date) => uuid_of(&["event", item, date]),
        Which::Other(other) => uuid_of(&["event", item, "other", other]),
    }
}

fn event_of(shown: &Shown, calendar: &str, item: &str, uid: &str) -> Option<Event> {
    let title = if shown.title.is_empty() { NO_TITLE.to_string() } else { shown.title.clone() };
    let event = Event {
        id: event_id(item, &shown.which),
        title,
        date: shown.day,
        start: shown.start,
        end: shown.end,
        meeting: shown.meeting.as_ref().map(|m| Meeting {
            link: m.link.clone(),
            server: m.server.clone(),
            code: String::new(),
            expires: String::new(),
            starts_at: String::new(),
            ends_at: String::new(),
            pending: m.pending,
        }),
        all_day: shown.all_day,
        last_day: shown.last_day,
        location: shown.location.clone(),
        notes: shown.notes.clone(),
        attendees: shown.attendees.clone(),
        reminder: shown.reminder,
        calendar: calendar.to_string(),
        repeat: shown.repeat.clone(),
        except: shown.except.clone(),
        // as the import of a file names a changed date of a series (azlin-calendar-core)
        uid: match &shown.which {
            Which::Whole => uid.to_string(),
            Which::Date(date) => format!("{uid}#{}", date.get(..8).unwrap_or(date)),
            Which::Other(_) => String::new(),
        },
    };
    // a link that is no AzMeet room is no reason to lose the event
    event.clone().check().or_else(|_| Event { meeting: None, ..event }.check()).ok()
}

/// The events the entry `item` of the calendar `calendar` is, for a reader in `zone` on the day `today`.
///
/// # Errors
///
/// The text cannot be read, or holds no event.
pub fn events_of(calendar: &str, item: &str, text: &str, zone: Tz, today: NaiveDate) -> Result<Vec<(Event, Handle)>, DocError> {
    let uid = crate::card::uid_of(text).unwrap_or_default();
    Ok(event::view(text, zone, horizon(today))?
        .into_iter()
        .filter_map(|shown| {
            let event = event_of(&shown, calendar, item, &uid)?;
            Some((event, Handle { calendar: calendar.to_string(), item: item.to_string(), which: shown.which }))
        })
        .collect())
}

/// The event of the app as this crate shows it.
fn shown_of(event: &Event, which: Which) -> Shown {
    Shown {
        which,
        title: event.title.trim().to_string(),
        location: event.location.trim().to_string(),
        notes: event.notes.trim().to_string(),
        all_day: event.all_day,
        day: event.date,
        last_day: event.last_day,
        start: event.start,
        end: event.end,
        repeat: event.repeat.clone(),
        except: event.except.clone(),
        attendees: event.attendees.clone(),
        reminder: event.reminder,
        meeting: event.meeting.as_ref().map(|m| event::Meeting { link: m.link.clone(), server: m.server.clone(), pending: m.pending }),
        cut: false,
    }
}

/// The text of an entry with the event `after` in the place of the one `handle` leads to. `text` is the one
/// the event was shown from.
///
/// # Errors
///
/// The date is not in the text (any more), or the event is somebody else's invitation.
pub fn edited(text: &str, handle: &Handle, after: &Event, today: NaiveDate, editor: &Editor<'_>) -> Result<String, EditError> {
    let before = event::view(text, editor.zone, horizon(today))?
        .into_iter()
        .find(|s| s.which == handle.which)
        .ok_or(EditError::NoSuchDate)?;
    let mut after = Shown { cut: before.cut, ..shown_of(after, handle.which.clone()) };
    if before.title.is_empty() && after.title == NO_TITLE {
        after.title.clear();
    }
    // a link the app could not show is not taken out by an edit of something else
    if after.meeting.is_none() && event_of(&before, "", &handle.item, "").is_some_and(|e| e.meeting.is_none()) {
        after.meeting = before.meeting.clone();
    }
    event::edit(text, &before, &after, editor)
}

/// The text of an entry without the event `handle` leads to.
///
/// # Errors
///
/// The date is not in the text.
pub fn deleted(text: &str, handle: &Handle, editor: &Editor<'_>) -> Result<Left, EditError> {
    event::leave_out(text, &handle.which, editor)
}

/// One date of a series changed to `after`: the date gets a part of its own in the entry.
///
/// # Errors
///
/// The series has no date on that day, or is somebody else's invitation.
pub fn date_edited(text: &str, day: NaiveDate, after: &Event, editor: &Editor<'_>) -> Result<String, EditError> {
    let which = event::date_on(text, day, editor.zone).ok_or(EditError::NoSuchDate)?;
    let before = event::date_shown(text, &which, editor.zone).ok_or(EditError::NoSuchDate)?;
    let after = Shown { cut: before.cut, repeat: None, except: Vec::new(), ..shown_of(after, which) };
    event::edit(text, &before, &after, editor)
}

/// The text of a new entry with `event` in it, under a UID of its own.
#[must_use]
pub fn created(event: &Event, editor: &Editor<'_>) -> String {
    event::create(&shown_of(event, Which::Whole), &event.ical_uid(), editor)
}

/// The colour of the app nearest to a server's `#rrggbb`.
#[must_use]
pub fn nearest_colour(hex: &str) -> Option<Colour> {
    let rgb = |hex: &str| -> Option<[i32; 3]> {
        let hex = hex.strip_prefix('#')?;
        let part = |at: usize| hex.get(at..at + 2).and_then(|h| i32::from_str_radix(h, 16).ok());
        Some([part(0)?, part(2)?, part(4)?])
    };
    let wanted = rgb(hex)?;
    Colour::ALL.into_iter().min_by_key(|c| {
        let have = rgb(c.paint().light_edge).unwrap_or_default();
        wanted.iter().zip(have).map(|(a, b)| (a - b) * (a - b)).sum::<i32>()
    })
}

#[cfg(test)]
#[path = "calendar_test.rs"]
mod calendar_test;

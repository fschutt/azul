//! The calendar's files in a folder other devices write into: an event's or a calendar's two versions
//! as one ([`azul_pim::records`]), and the merge of every file the calendar writes ([`merge_file`]).
//!
//! An event's day and times are one field: a change of either side is never mixed with the other's into
//! a time nobody chose. Where both sides changed one field, the version that is saved keeps the event
//! and the other one becomes an event next to it, its title marked with `(2)`.

use azul_pim::{
    merge::{field, list, set},
    records::{self, Record},
    shared_files::{derived_id, is_copy_name, Kind, Merged},
};
use chrono::{NaiveDate, NaiveTime};

use crate::{
    calendars::{self, Calendar, Colour},
    event::{self, Event, EventError, Meeting},
};

/// The settings file: lines `key=value`, merged line by line.
pub const SETTINGS_FILE: &str = "settings.txt";
/// The mark of an event that is another device's version.
const OTHER: &str = " (2)";

/// The prefixes of the files a scan reads.
pub const PREFIXES: [&str; 2] = ["events/", "calendars/"];

/// Whether `key` is a file that is read again and merged: an event, a calendar, the settings.
#[must_use]
pub fn is_merged(key: &str) -> bool {
    key == SETTINGS_FILE || (PREFIXES.iter().any(|p| key.starts_with(p)) && key.ends_with(".json"))
}

/// What a file of the data folder is ([`azul_pim::shared_files::Known::take`]).
#[must_use]
pub fn kind(key: &str, bytes: &[u8]) -> Kind {
    if key == SETTINGS_FILE {
        Kind::File
    } else if key.starts_with(PREFIXES[1]) {
        records::kind::<Calendar>(key, bytes)
    } else {
        records::kind::<Event>(key, bytes)
    }
}

fn text(bytes: &[u8]) -> Option<&str> {
    std::str::from_utf8(bytes).ok()
}

/// The day and the times of an event.
fn when(e: &Event) -> (NaiveDate, NaiveTime, NaiveTime, bool, NaiveDate) {
    (e.date, e.start, e.end, e.all_day, e.last_day)
}

impl Record for Event {
    fn key(&self) -> String {
        event::object_key(&self.id)
    }

    fn bytes(&self) -> Vec<u8> {
        event::to_json(self).into_bytes()
    }

    fn read(key: &str, bytes: &[u8]) -> Option<Event> {
        event::from_json(text(bytes)?).ok().filter(|e| event::object_key(&e.id) == key)
    }

    fn read_copy(key: &str, bytes: &[u8]) -> Option<Event> {
        let name = key.strip_prefix(PREFIXES[0])?;
        event::from_json(text(bytes)?).ok().filter(|e| is_copy_name(name, &e.id, ".json"))
    }

    fn refuses(bytes: &[u8]) -> Option<String> {
        match event::from_json(text(bytes)?) {
            Err(e @ EventError::NewerVersion(_)) => Some(e.to_string()),
            _ => None,
        }
    }

    fn merge(base: Option<&Event>, a: &Event, b: &Event) -> (Event, bool) {
        let mut conflict = false;
        let mut one = a.clone();
        macro_rules! merged {
            ($field:ident, $empty:expr) => {
                let (value, lost) = field(base.map(|x| &x.$field), &a.$field, &b.$field, &$empty);
                one.$field = value;
                conflict |= lost.is_some();
            };
        }
        merged!(title, String::new());
        merged!(location, String::new());
        merged!(notes, String::new());
        merged!(repeat, None);
        merged!(calendar, String::new());
        merged!(uid, String::new());
        merged!(reminder, None);

        let (at, lost) = field(base.map(when).as_ref(), &when(a), &when(b), &when(a));
        // Without a base nothing is "empty" here: two different times are a conflict.
        conflict |= lost.is_some() || (base.is_none() && when(a) != when(b));
        let at = if base.is_none() { when(a) } else { at };
        (one.date, one.start, one.end, one.all_day, one.last_day) = at;

        let (meeting, lost) = field(base.map(|x| &x.meeting), &a.meeting, &b.meeting, &None);
        one.meeting = meeting;
        if lost.is_some() {
            match (&a.meeting, &b.meeting) {
                // One link, registered by one of the devices: the registered one says more.
                (Some(x), Some(y)) if same_room(x, y) => {
                    one.meeting = Some(if x.pending { y.clone() } else { x.clone() });
                }
                _ => conflict = true,
            }
        }
        one.attendees = set(base.map(|x| x.attendees.as_slice()), &a.attendees, &b.attendees);
        one.except = set(base.map(|x| x.except.as_slice()), &a.except, &b.except);
        // Every value is one a version that was read had; what does not go together stays as `a` has it.
        match one.check() {
            Ok(one) => (one, conflict),
            Err(_) => (a.clone(), true),
        }
    }

    fn as_other(&self) -> Event {
        let mut other = self.clone();
        other.id = derived_id(&[b"other version", self.id.as_bytes(), &self.bytes()]);
        // One UID is one event for every calendar program.
        other.uid = String::new();
        other.title.push_str(OTHER);
        other
    }
}

/// Whether two links name one room of one server.
fn same_room(x: &Meeting, y: &Meeting) -> bool {
    let room = |m: &Meeting| m.link.split(['?', '#']).next().unwrap_or_default().to_string();
    x.server == y.server && room(x) == room(y)
}

impl Record for Calendar {
    fn key(&self) -> String {
        calendars::object_key(&self.id)
    }

    fn bytes(&self) -> Vec<u8> {
        calendars::to_json(self).into_bytes()
    }

    fn read(key: &str, bytes: &[u8]) -> Option<Calendar> {
        calendars::from_json(text(bytes)?).ok().filter(|c| calendars::object_key(&c.id) == key)
    }

    fn read_copy(key: &str, bytes: &[u8]) -> Option<Calendar> {
        let name = key.strip_prefix(PREFIXES[1])?;
        calendars::from_json(text(bytes)?).ok().filter(|c| {
            let file = calendars::file_name(&c.id);
            is_copy_name(name, file.trim_end_matches(".json"), ".json")
        })
    }

    /// A name or a colour both changed is `a`'s: a second calendar would be no help.
    fn merge(base: Option<&Calendar>, a: &Calendar, b: &Calendar) -> (Calendar, bool) {
        let name = field(base.map(|x| &x.name), &a.name, &b.name, &String::new()).0;
        let colour = field(base.map(|x| &x.colour), &a.colour, &b.colour, &Colour::Blue).0;
        (Calendar { id: a.id.clone(), name, colour }, false)
    }

    fn as_other(&self) -> Calendar {
        self.clone()
    }
}

/// The settings' lines as one; a line both changed is `mine`'s.
fn merge_settings(base: Option<&[u8]>, mine: &[u8], theirs: &[u8]) -> Merged {
    fn lines(bytes: &[u8]) -> Vec<String> {
        String::from_utf8_lossy(bytes).lines().map(str::to_string).collect()
    }
    let base = base.map(lines);
    let one = list(
        base.as_deref(),
        &lines(mine),
        &lines(theirs),
        |line| line.split('=').next().unwrap_or_default().trim().to_string(),
        |was, a, b| field(was, a, b, &String::new()).0,
    );
    let mut text = one.join("\n");
    text.push('\n');
    Merged::One(text.into_bytes())
}

/// The merge of every file the calendar writes ([`azul_pim::shared_files::save`]).
#[must_use]
pub fn merge_file(key: &str, base: Option<&[u8]>, mine: &[u8], theirs: &[u8]) -> Merged {
    if key == SETTINGS_FILE {
        merge_settings(base, mine, theirs)
    } else if key.starts_with(PREFIXES[1]) {
        records::merge_file::<Calendar>(key, base, mine, theirs)
    } else {
        records::merge_file::<Event>(key, base, mine, theirs)
    }
}

#[cfg(test)]
#[path = "shared_test.rs"]
mod shared_test;

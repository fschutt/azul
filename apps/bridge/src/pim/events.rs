//! CalDAV's events: AzCalendar's files, read and written with AzCalendar's own code
//! (azlin-calendar-core) - one `events/<id>.json` per event and one `calendars/<id>.json` per
//! calendar in AzCalendar's data folder.
//!
//! - Each calendar is a collection, `/calendars/<id>/` (the default calendar, whose id is empty,
//!   is `/calendars/default/`); an event is in the collection of its calendar, an event whose
//!   calendar is gone in the default one (as AzCalendar shows it).
//! - GET is AzCalendar's export of the one event (`ics::write`: floating times, the `UID`, the
//!   repeat rule, the exceptions, the attendees, the reminder, an AzMeet link), stamped with the
//!   file's time, without the export's `METHOD` (RFC 4791 4.1).
//! - PUT is AzCalendar's import (`ics::parse`, times in this computer's zone): the resource's
//!   event becomes the file, keeping what iCalendar does not carry (an AzMeet meeting's code,
//!   times and state when its link is the same). An occurrence the program moved
//!   (`RECURRENCE-ID`) becomes an event of its own, as AzCalendar's File > Open makes it, with an
//!   id made from the event's, so sending the event again replaces it; deleting the event deletes
//!   them too.

use std::collections::{HashMap, HashSet};

use azcal_core::{
    calendars::{self, Calendar, Colour},
    event::{self, Event},
    ics::{self, Imported},
};
use azul_storage::{ops, DriveError, ObjectInfo};
use chrono::{Duration, NaiveDateTime};

use super::{dav_error, delete_as_seen, precondition, version_of, write_as_seen, Item, Kind, Patched, Pim, Place, APPLE, DEFAULT_SEGMENT};
use crate::dav::DAV;
use crate::{
    dates, digest,
    http::{Head, Response, Status},
};

/// What an event is served as.
pub const CONTENT_TYPE: &str = "text/calendar; charset=utf-8; component=vevent";

/// A calendar's URL segment: [`DEFAULT_SEGMENT`] for the default calendar (its id is empty),
/// else its id.
#[must_use]
pub fn segment_of(id: &str) -> &str {
    if id.is_empty() {
        DEFAULT_SEGMENT
    } else {
        id
    }
}

/// The calendar id a URL segment can name (the default calendar's is empty).
#[must_use]
pub fn calendar_id_of(segment: &str) -> Option<&str> {
    if segment == DEFAULT_SEGMENT {
        Some("")
    } else {
        event::is_event_id(segment).then_some(segment)
    }
}

/// A calendar's colour as Apple's programs write it (`#RRGGBBAA`): its swatch.
#[must_use]
pub fn colour_of(calendar: &Calendar) -> String {
    format!("{}FF", calendar.colour.paint().light_edge.to_ascii_uppercase())
}

/// `#RRGGBB` / `#RRGGBBAA` as its red, green and blue.
fn rgb_of(text: &str) -> Option<(i32, i32, i32)> {
    let hex = text.trim().strip_prefix('#')?;
    if !(hex.len() == 6 || hex.len() == 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let part = |at: usize| i32::from_str_radix(&hex[at..at + 2], 16).ok();
    Some((part(0)?, part(2)?, part(4)?))
}

/// The AzCalendar colour nearest a program's (`#RRGGBB` or Apple's `#RRGGBBAA`): the swatch
/// closest in red, green and blue.
#[must_use]
pub fn nearest_colour(text: &str) -> Option<Colour> {
    let (r, g, b) = rgb_of(text)?;
    Colour::ALL.into_iter().min_by_key(|colour| {
        let (cr, cg, cb) = rgb_of(colour.paint().light_edge).unwrap_or((0, 0, 0));
        (r - cr).pow(2) + (g - cg).pow(2) + (b - cb).pow(2)
    })
}

/// Whether a calendar takes the property a program sets: its name (`displayname`, not empty)
/// and its colour (`calendar-color`, a colour).
pub(crate) fn patchable(p: &Patched) -> bool {
    match (p.namespace.as_str(), p.name.as_str(), &p.value) {
        (DAV, "displayname", Some(value)) => !value.trim().is_empty(),
        (APPLE, "calendar-color", Some(value)) => nearest_colour(value).is_some(),
        _ => false,
    }
}

/// One event as iCalendar: AzCalendar's export of it, stamped with its file's time, without the
/// export's `METHOD` (a calendar's resource has none).
#[must_use]
pub fn ics_of(event: &Event, calendar_name: &str, info: &ObjectInfo) -> String {
    let secs = i64::try_from(info.modified.unwrap_or(0)).unwrap_or(0);
    let stamp = chrono::DateTime::from_timestamp(secs, 0)
        .map(|time| time.naive_utc())
        .unwrap_or_default();
    ics::write(&[event], calendar_name, stamp).replace("METHOD:PUBLISH\r\n", "")
}

/// Whether `event` may fall into the time range `from` to `to` (UTC, either end open). An
/// event's times are wall-clock times of no zone, so a day more on each side; a repeating event
/// always may (the program expands it).
#[must_use]
pub fn may_overlap(event: &Event, from: Option<NaiveDateTime>, to: Option<NaiveDateTime>) -> bool {
    if event.repeat.is_some() {
        return true;
    }
    let start = event.date.and_time(event.start);
    let end = if event.all_day {
        (event.last_day + Duration::days(1))
            .and_hms_opt(0, 0, 0)
            .unwrap_or(start)
    } else {
        event.last_day.and_time(event.end)
    };
    let margin = Duration::days(1);
    from.is_none_or(|from| end + margin > from) && to.is_none_or(|to| start - margin < to)
}

/// The id of an occurrence the program moved (its uid `<uid>#<day>`) of the event `id`, or of a new event
/// (its uid) that a program sends under the name `id`: the same every time it is sent again, shaped as AzCalendar's ids are (a version-4 UUID in
/// lower case).
#[must_use]
pub fn occurrence_id(id: &str, uid: &str) -> String {
    let hex = digest::md5_hex(&format!("{id}/{uid}"));
    let variant = ["8", "9", "a", "b"][usize::from(hex.as_bytes()[16]) % 4];
    format!(
        "{}-{}-4{}-{variant}{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[13..16],
        &hex[17..20],
        &hex[20..32]
    )
}

/// Sets a calendar's name and colour from the properties a program sends (the others are not a
/// calendar's).
fn apply(calendar: &mut Calendar, props: &[Patched]) {
    for p in props {
        match (p.namespace.as_str(), p.name.as_str(), &p.value) {
            (DAV, "displayname", Some(value)) if !value.trim().is_empty() => {
                calendar.name = value.trim().to_string();
            }
            (APPLE, "calendar-color", Some(value)) => {
                if let Some(colour) = nearest_colour(value) {
                    calendar.colour = colour;
                }
            }
            _ => {}
        }
    }
}

/// An event file and the name its href has.
#[derive(Debug, Clone)]
pub(crate) struct EventFile {
    pub name: String,
    pub info: ObjectInfo,
    pub event: Event,
}

/// What a save of a series does with one occurrence the program moved.
enum MovedWrite {
    /// It is there as the program sends it.
    Same,
    /// Its event is written over the version `seen`, or where none is.
    Write {
        key: String,
        json: String,
        seen: Option<ObjectInfo>,
    },
    /// Its event was changed by somebody else since the bridge wrote it.
    Changed,
}

impl Pim {
    fn lock_moved(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.moved
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Compares the event of a moved occurrence with the one that is there. A program cannot say which
    /// version of it it knows: the event is a resource of its own by now.
    fn look_at_moved(&self, event: &Event) -> Result<MovedWrite, DriveError> {
        let key = event::object_key(&event.id);
        let json = event::to_json(event);
        let info = match self.calendar.head(&key) {
            Ok(info) => info,
            Err(DriveError::NotFound { .. }) => return Ok(MovedWrite::Write { key, json, seen: None }),
            Err(e) => return Err(e),
        };
        let there = self.read_event_checked(&info, &event.id)?;
        if there.is_some_and(|there| event::to_json(&there) == json) {
            return Ok(MovedWrite::Same);
        }
        let ours = self.lock_moved().get(&key).is_some_and(|version| *version == version_of(&info));
        Ok(if ours { MovedWrite::Write { key, json, seen: Some(info) } } else { MovedWrite::Changed })
    }

    /// Writes the event of a moved occurrence and keeps in mind which version that is.
    fn write_moved(&self, key: String, json: &str, seen: Option<&ObjectInfo>) -> Result<(), DriveError> {
        let version = match write_as_seen(&*self.calendar, &key, json.as_bytes(), seen)? {
            Some(tag) => tag.trim_matches('"').to_string(),
            None => version_of(&self.calendar.head(&key)?),
        };
        self.lock_moved().insert(key, version);
        Ok(())
    }

    fn lock_events(&self) -> std::sync::MutexGuard<'_, HashMap<String, (String, Event)>> {
        self.events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Every calendar, the default one first.
    pub(crate) fn calendars(&self) -> Vec<Calendar> {
        calendars::load(&*self.calendar)
    }

    /// A calendar's URL segment: the path a program made it under (MKCALENDAR), else its id
    /// ([`DEFAULT_SEGMENT`] for the default calendar).
    pub(crate) fn segment_of_calendar(&self, id: &str) -> String {
        self.names
            .name_of(Kind::Calendar, id)
            .unwrap_or_else(|| segment_of(id).to_string())
    }

    /// The calendar id a URL segment names: the one kept for a program's path, else the
    /// segment's own (`default`, a calendar id).
    pub(crate) fn calendar_id(&self, segment: &str) -> Option<String> {
        self.names
            .id_of(Kind::Calendar, segment)
            .or_else(|| calendar_id_of(segment).map(str::to_string))
    }

    /// The segment of the calendar `event` is in (an event whose calendar is gone is in the
    /// default one, as AzCalendar shows it).
    fn segment_in(&self, calendars: &[Calendar], event: &Event) -> String {
        calendars::calendar_of(calendars, &event.calendar)
            .map_or_else(|| DEFAULT_SEGMENT.to_string(), |calendar| self.segment_of_calendar(&calendar.id))
    }

    /// MKCALENDAR: a new AzCalendar calendar at the segment of `place` - its name and colour
    /// from the body (else "Calendar" and the next colour AzCalendar would give), its id the
    /// segment when that is one, else a new one kept for the segment.
    pub(crate) fn mkcalendar(&self, place: &Place, body: &[u8]) -> Result<Response, DriveError> {
        let Place::Calendar(segment) = place else {
            return Ok(Response::text(Status::FORBIDDEN, "A calendar is made under /calendars/."));
        };
        if self.item(place)?.is_some() {
            return Ok(Response::text(Status::METHOD_NOT_ALLOWED, "A calendar is there."));
        }
        let Some(props) = super::mkcalendar_props(body) else {
            return Ok(Response::text(Status::BAD_REQUEST, "Not a MKCALENDAR body."));
        };
        // For to-dos only (Apple Reminders' new list): one of AzTasks' lists.
        let components = super::mkcalendar_components(body);
        if components.iter().any(|c| c == "VTODO") && !components.iter().any(|c| c == "VEVENT") {
            return self.make_task_list(segment, &props);
        }
        let calendars = self.calendars();
        let id = if event::is_event_id(segment) {
            segment.clone()
        } else {
            calendars::new_calendar_id()
        };
        let mut calendar = Calendar {
            id,
            name: String::from(calendars::DEFAULT_NAME),
            colour: calendars::next_colour(&calendars),
        };
        apply(&mut calendar, &props);
        self.calendar
            .put(&calendars::object_key(&calendar.id), calendars::to_json(&calendar).as_bytes())?;
        if *segment != calendar.id {
            self.names.set(Kind::Calendar, segment, &calendar.id);
        }
        Ok(Response::new(Status::CREATED))
    }

    /// A calendar's name and colour as a PROPPATCH sets them (every property `patchable`).
    pub(crate) fn patch_calendar(&self, calendar: &Calendar, props: &[Patched]) -> Result<(), DriveError> {
        let mut changed = calendar.clone();
        apply(&mut changed, props);
        if changed != *calendar {
            self.calendar
                .put(&calendars::object_key(&changed.id), calendars::to_json(&changed).as_bytes())?;
        }
        Ok(())
    }

    /// The event of the file `info` (named for `id`), read through the cache: a file is read
    /// again only when its version changed. `None` for a file AzCalendar cannot read either (it
    /// reports those).
    fn read_event(&self, info: &ObjectInfo, id: &str) -> Option<Event> {
        // collapse-ok: a listing shows what it can read; a write asks `read_event_checked`.
        self.read_event_checked(info, id).ok().flatten()
    }

    /// [`Pim::read_event`] that tells a read that FAILED from a file that is not an event: `Err`
    /// for the first (the drive did not answer), `Ok(None)` for a file that is gone since the look
    /// or that AzCalendar cannot read either. A write that keeps what the old event held asks this
    /// one.
    fn read_event_checked(&self, info: &ObjectInfo, id: &str) -> Result<Option<Event>, DriveError> {
        let version = version_of(info);
        if let Some((cached, event)) = self.lock_events().get(&info.key) {
            if *cached == version {
                return Ok(Some(event.clone()));
            }
        }
        let bytes = match self.calendar.get(&info.key) {
            Ok(bytes) => bytes,
            Err(DriveError::NotFound { .. }) => return Ok(None),
            Err(e) => return Err(e),
        };
        let Some(event) = String::from_utf8(bytes)
            .ok()
            .and_then(|text| event::from_json(&text).ok())
            .filter(|event| event.id == id)
        else {
            return Ok(None);
        };
        self.lock_events()
            .insert(info.key.clone(), (version, event.clone()));
        Ok(Some(event))
    }

    /// Every event file, under the names the programs gave them (else their ids).
    pub(crate) fn event_files(&self) -> Result<Vec<EventFile>, DriveError> {
        let prefix = format!("{}/", event::EVENTS_DIR);
        let mut out = Vec::new();
        let mut ids = HashSet::new();
        let mut keys = HashSet::new();
        for info in ops::list_all(&*self.calendar, &prefix)? {
            let Some(id) = info
                .key
                .strip_prefix(prefix.as_str())
                .and_then(event::id_of_file_name)
                .map(str::to_string)
            else {
                continue;
            };
            let event = match self.read_event_checked(&info, &id) {
                Ok(Some(event)) => event,
                Ok(None) => continue,
                // Left out of this listing, and still there: its name stays the program's.
                Err(_) => {
                    ids.insert(id);
                    continue;
                }
            };
            keys.insert(info.key.clone());
            let name = self
                .names
                .name_of(Kind::Event, &id)
                .unwrap_or_else(|| id.clone());
            ids.insert(id);
            out.push(EventFile { name, info, event });
        }
        self.lock_events().retain(|key, _| keys.contains(key));
        self.lock_moved().retain(|key, _| keys.contains(key));
        self.names.keep_only(Kind::Event, &ids);
        Ok(out)
    }

    /// Every calendar as a collection, with its CTag: a hash of its name, its colour, and its
    /// events' names and versions.
    pub(crate) fn calendar_items(&self) -> Result<Vec<Item>, DriveError> {
        let calendars = self.calendars();
        let files = self.event_files()?;
        let placed: Vec<String> = files
            .iter()
            .map(|file| self.segment_in(&calendars, &file.event))
            .collect();
        // A calendar whose file is there and was not read now (no connection) keeps the address its
        // program gave it: forgotten, it was not found under it any more when the drive was back.
        let prefix = format!("{}/", calendars::CALENDARS_DIR);
        if let Ok(listed) = ops::list_all(&*self.calendar, &prefix) {
            let mut ids: HashSet<String> = calendars.iter().map(|c| c.id.clone()).collect();
            ids.extend(listed.iter().filter_map(|file| {
                let name = file.key.strip_prefix(&prefix)?;
                name.strip_suffix(".json").map(str::to_string)
            }));
            self.names.keep_only(Kind::Calendar, &ids);
        }
        let mut items = Vec::new();
        for calendar in &calendars {
            let segment = self.segment_of_calendar(&calendar.id);
            let mut text = format!("{}\n{}\n", calendar.name, calendar.colour.name());
            for (file, place) in files.iter().zip(&placed) {
                if *place == segment {
                    text.push_str(&format!("{}\n{}\n", file.name, version_of(&file.info)));
                }
            }
            items.push(Item::Calendar {
                segment,
                calendar: calendar.clone(),
                ctag: super::ctag_of(&text),
            });
        }
        Ok(items)
    }

    /// The events of the calendar `segment`.
    pub(crate) fn event_items(&self, segment: &str) -> Result<Vec<Item>, DriveError> {
        let calendars = self.calendars();
        let Some(calendar_name) = self
            .calendar_id(segment)
            .and_then(|id| calendars.iter().find(|calendar| calendar.id == id))
            .map(|calendar| calendar.name.clone())
        else {
            return Ok(Vec::new());
        };
        Ok(self
            .event_files()?
            .into_iter()
            .filter(|file| self.segment_in(&calendars, &file.event) == segment)
            .map(|file| Item::Event {
                segment: segment.to_string(),
                calendar_name: calendar_name.clone(),
                name: file.name,
                info: file.info,
                event: file.event,
            })
            .collect())
    }

    /// The event a program's `name` stands for: the id kept for it, else the name itself when it
    /// is an event id.
    fn event_id(&self, name: &str) -> Option<String> {
        self.names
            .id_of(Kind::Event, name)
            .or_else(|| event::is_event_id(name).then(|| name.to_string()))
    }

    /// The event `name` of the calendar `segment`, if it is there and in that calendar.
    pub(crate) fn event_item(&self, segment: &str, name: &str) -> Result<Option<Item>, DriveError> {
        let Some(id) = self.event_id(name) else {
            return Ok(None);
        };
        let info = match self.calendar.head(&event::object_key(&id)) {
            Ok(info) => info,
            Err(DriveError::NotFound { .. }) => return Ok(None),
            Err(e) => return Err(e),
        };
        let Some(event) = self.read_event(&info, &id) else {
            return Ok(None);
        };
        let calendars = self.calendars();
        if self.segment_in(&calendars, &event) != segment {
            return Ok(None);
        }
        let calendar_name = calendars::calendar_of(&calendars, &event.calendar)
            .map(|calendar| calendar.name.clone())
            .unwrap_or_default();
        Ok(Some(Item::Event {
            segment: segment.to_string(),
            calendar_name,
            name: name.to_string(),
            info,
            event,
        }))
    }

    pub(crate) fn get_event(&self, segment: &str, name: &str) -> Result<Response, DriveError> {
        let Some(Item::Event {
            calendar_name,
            info,
            event,
            ..
        }) = self.event_item(segment, name)?
        else {
            return Ok(Response::text(Status::NOT_FOUND, "Not there."));
        };
        let mut response = Response::new(Status::OK)
            .with_header("ETag", format!("\"{}\"", version_of(&info)))
            .with_body(CONTENT_TYPE, ics_of(&event, &calendar_name, &info).into_bytes());
        if let Some(modified) = info.modified {
            response = response.with_header("Last-Modified", dates::http_date(i64::try_from(modified).unwrap_or(0)));
        }
        Ok(response)
    }

    pub(crate) fn put_event(&self, head: &Head, segment: &str, name: &str, body: &[u8]) -> Result<Response, DriveError> {
        let calendars = self.calendars();
        let Some(calendar_id) = self
            .calendar_id(segment)
            .filter(|id| calendars.iter().any(|calendar| calendar.id == *id))
        else {
            return Ok(Response::text(Status::CONFLICT, "No calendar has this path."));
        };
        let parsed = std::str::from_utf8(body)
            .map_err(|e| e.to_string())
            .and_then(|text| ics::parse(text, &chrono::Local));
        let Ok(parsed) = parsed else {
            return Ok(dav_error(Status::FORBIDDEN, "<C:valid-calendar-data/>"));
        };
        // The resource's event first, then the occurrences it moved (`<uid>#<day>`).
        let (moved, masters): (Vec<Imported>, Vec<Imported>) =
            parsed.events.into_iter().partition(|imported| imported.uid.contains('#'));
        let mut all = masters.into_iter().chain(moved);
        let Some(master) = all.next() else {
            return Ok(dav_error(Status::FORBIDDEN, "<C:supported-calendar-component/>"));
        };
        let moved: Vec<Imported> = all.collect();
        // A new event has the same id each time the program sends it. With a new one each time, a try that
        // failed half way would leave its occurrences behind, and the next try would make them again.
        let id = self.event_id(name).unwrap_or_else(|| occurrence_id(name, &master.uid));
        let key = event::object_key(&id);
        let current = match self.calendar.head(&key) {
            Ok(info) => Some(info),
            Err(DriveError::NotFound { .. }) => None,
            Err(e) => return Err(e),
        };
        if current.is_some() && id != name {
            // The answer to a save was lost before the name was kept: the program finds its event by it.
            self.names.set(Kind::Event, name, &id);
        }
        if let Some(refusal) = precondition(head, current.as_ref().map(version_of).as_deref()) {
            return Ok(refusal);
        }
        let Ok(mut new) = master.to_event(&id, &calendar_id) else {
            return Ok(dav_error(Status::FORBIDDEN, "<C:valid-calendar-data/>"));
        };
        // What iCalendar does not carry stays: the meeting's code, times and state, same link. An
        // event that is there and whose read FAILED is an unknown, not an empty one: nothing is
        // written over it (X-DELTA-SYNC4-21).
        let old = match current.as_ref() {
            Some(info) => self.read_event_checked(info, &id)?,
            None => None,
        };
        if let Some(old) = old {
            if let (Some(kept), Some(meeting)) = (old.meeting, new.meeting.as_mut()) {
                if kept.link == meeting.link {
                    *meeting = kept;
                }
            }
        }
        // The occurrences it moved are looked at before anything is written: one that another device
        // changed is an answer for the whole series, and the program fetches both again.
        let mut occurrences = Vec::with_capacity(moved.len());
        for occurrence in &moved {
            let Ok(event) = occurrence.to_event(&occurrence_id(&id, &occurrence.uid), &calendar_id) else {
                return Ok(dav_error(Status::FORBIDDEN, "<C:valid-calendar-data/>"));
            };
            match self.look_at_moved(&event)? {
                MovedWrite::Same => {}
                MovedWrite::Write { key, json, seen } => occurrences.push((key, json, seen)),
                MovedWrite::Changed => {
                    return Ok(Response::text(Status::PRECONDITION_FAILED, "An occurrence of it was changed meanwhile."));
                }
            }
        }
        // The occurrences first: the series leaves out their days. Written first, and the drive gone after
        // it, it would be there without them, and the next try would hear that it is there (412): the
        // program takes that for the truth, and the appointment is gone. This way round it is there twice
        // until the next try.
        for (key, json, seen) in occurrences {
            self.write_moved(key, &json, seen.as_ref())?;
        }
        write_as_seen(&*self.calendar, &key, event::to_json(&new).as_bytes(), current.as_ref())?;
        if id != name {
            self.names.set(Kind::Event, name, &id);
        }
        // No ETag: the file is AzCalendar's, not the program's text - it fetches what it became.
        Ok(Response::new(if current.is_some() { Status::NO_CONTENT } else { Status::CREATED }))
    }

    pub(crate) fn delete_event(&self, head: &Head, segment: &str, name: &str) -> Result<Response, DriveError> {
        let Some(Item::Event { info, event, .. }) = self.event_item(segment, name)? else {
            return Ok(Response::text(Status::NOT_FOUND, "Not there."));
        };
        if let Some(refusal) = precondition(head, Some(version_of(&info).as_str())) {
            return Ok(refusal);
        }
        delete_as_seen(&*self.calendar, &info)?;
        self.names.forget(Kind::Event, name);
        // The occurrences it moved go with it.
        let moved = format!("{}#", event.ical_uid());
        for file in self.event_files()? {
            if file.event.uid.starts_with(moved.as_str()) {
                match delete_as_seen(&*self.calendar, &file.info) {
                    // Saved since the listing: that version stays.
                    Err(DriveError::Conflict { .. }) => {}
                    done => done?,
                }
            }
        }
        Ok(Response::new(Status::NO_CONTENT))
    }
}

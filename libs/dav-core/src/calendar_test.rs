use azcal_core::{calendars::Colour, event::Event, ics::NO_TITLE};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use chrono_tz::Tz;

use super::{created, date_edited, deleted, edited, events_of, nearest_colour, Handle};
use crate::event::{EditError, Editor, Left, Which};

const CALENDAR: &str = "9d4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3";

fn d(m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, m, day).unwrap()
}

fn t(h: u32, m: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(h, m, 0).unwrap()
}

fn editor() -> Editor<'static> {
    let now: NaiveDateTime = d(6, 1).and_time(t(8, 0));
    Editor { zone: Tz::Europe__Berlin, now, me: &[] }
}

fn all(text: &str) -> Vec<(Event, Handle)> {
    events_of(CALENDAR, "item", text, Tz::Europe__Berlin, d(6, 1)).unwrap()
}

fn text(lines: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:e1\r\n{lines}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n")
}

const SERIES: &str = "DTSTART;TZID=Europe/Berlin:20260601T090000\r\nDTEND;TZID=Europe/Berlin:20260601T100000\r\nSUMMARY:Stand-up\r\nRRULE:FREQ=DAILY;COUNT=5";

#[test]
fn an_event_that_is_not_changed_changes_nothing() {
    let raw = text(&format!("{SERIES}\r\nX-KEEP:1\r\nDTSTAMP:20200101T000000Z"));
    let (event, handle) = all(&raw).remove(0);
    assert_eq!((event.calendar.as_str(), event.uid.as_str(), event.title.as_str()), (CALENDAR, "e1", "Stand-up"));
    let back = edited(&raw, &handle, &event, d(6, 1), &editor()).unwrap();
    assert_eq!(back, raw);
}

#[test]
fn an_event_without_a_title_stays_without_one() {
    let raw = text("DTSTART:20260601T090000Z\r\nDTEND:20260601T100000Z");
    let (mut event, handle) = all(&raw).remove(0);
    assert_eq!(event.title, NO_TITLE);
    event.location = "Hall".into();
    let back = edited(&raw, &handle, &event, d(6, 1), &editor()).unwrap();
    assert!(!back.contains("SUMMARY") && back.contains("LOCATION:Hall"), "{back}");
}

#[test]
fn one_date_of_a_series_changed_stays_a_part_of_it() {
    let raw = text(SERIES);
    let (series, handle) = all(&raw).remove(0);
    let mut one = Event { repeat: None, date: d(6, 3), last_day: d(6, 3), start: t(11, 0), end: t(12, 0), title: "Stand-up, late".into(), ..series };
    let back = date_edited(&raw, d(6, 3), &one, &editor()).unwrap();
    assert!(back.contains("RECURRENCE-ID;TZID=Europe/Berlin:20260603T090000\r\n"), "{back}");
    let events = all(&back);
    assert_eq!(events.len(), 2, "{events:?}");
    let whole = events.iter().find(|(_, h)| h.which == Which::Whole).unwrap();
    assert_eq!(whole.0.except, vec![d(6, 3)]);
    assert_eq!(whole.0.id, super::event_id("item", &handle.which), "the ids stay");
    let (date, at) = events.iter().find(|(_, h)| h.which != Which::Whole).unwrap();
    assert_eq!((date.start, date.title.as_str()), (t(11, 0), "Stand-up, late"));
    // and out of it
    let Left::Text(left) = deleted(&back, at, &editor()).unwrap() else { panic!() };
    assert_eq!(all(&left).len(), 1);
    one.date = d(6, 20);
    assert_eq!(date_edited(&raw, d(6, 20), &one, &editor()), Err(EditError::NoSuchDate));
}

#[test]
fn a_new_event_comes_back_as_it_was() {
    let event = Event {
        location: "Hall".into(),
        reminder: Some(10),
        calendar: CALENDAR.into(),
        ..Event::create(CALENDAR, "Tea", d(6, 5), t(9, 0), t(9, 30), None).unwrap()
    };
    let raw = created(&event, &editor());
    let (back, _) = all(&raw).remove(0);
    let same = Event { id: event.id.clone(), uid: String::new(), ..back.clone() };
    assert_eq!(same, event);
    assert_eq!(back.uid, event.ical_uid());
}

#[test]
fn the_servers_colour_is_the_nearest_of_the_apps() {
    assert_eq!(nearest_colour("#ff2222"), Some(Colour::Red));
    assert_eq!(nearest_colour("#2f6db0"), Some(Colour::Blue));
    assert_eq!(nearest_colour("#808080"), Some(Colour::Grey));
    assert_eq!(nearest_colour("nope"), None);
}

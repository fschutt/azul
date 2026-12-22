//! Two versions of an event, a calendar and the settings.

use super::*;

const ID: &str = "0b0f6f2e-5b8e-4c43-9a57-3f1f0d6f4b1a";

fn day(d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, d).unwrap()
}

fn time(h: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(h, 0, 0).unwrap()
}

fn lunch() -> Event {
    Event::create(ID, "Lunch", day(21), time(12), time(13), None).unwrap()
}

#[test]
fn different_fields_are_one_event() {
    let base = lunch();
    let a = Event { location: "Canteen".into(), attendees: vec!["ann@example.org".into()], ..base.clone() };
    let mut b = Event { date: day(22), last_day: day(22), ..base.clone() };
    b.attendees = vec!["bo@example.org".into()];
    let (one, conflict) = Event::merge(Some(&base), &a, &b);
    assert!(!conflict);
    assert_eq!((one.location.as_str(), one.date, one.last_day, one.attendees.len()), ("Canteen", day(22), day(22), 2));
}

#[test]
fn a_time_both_moved_is_two_events() {
    let base = lunch();
    let a = Event { start: time(11), end: time(12), ..base.clone() };
    let b = Event { start: time(14), end: time(15), ..base.clone() };
    let key = base.key();
    let Merged::Two { bytes, other_key, other } =
        merge_file(&key, Some(&base.bytes()), &a.bytes(), &b.bytes())
    else {
        panic!("both versions are kept");
    };
    assert_eq!(Event::read(&key, &bytes), Some(a));
    let other = Event::read(&other_key, &other).expect("an event of its own");
    assert_eq!((other.title.as_str(), other.start), ("Lunch (2)", time(14)));
    assert_ne!(other.id, ID);
    assert_eq!(b.as_other().id, other.id, "the same on every device");
}

#[test]
fn a_link_one_device_registered_is_the_registered_one() {
    let link = |pending: bool| Meeting {
        link: "azlin://meet/a2h859hyqkfaa11nhzxfh3gd7f".into(),
        server: "https://meet.example.org".into(),
        code: String::new(),
        expires: if pending { String::new() } else { "2027-01-01T00:00:00Z".into() },
        starts_at: String::new(),
        ends_at: String::new(),
        pending,
    };
    let a = Event { meeting: Some(link(true)), ..lunch() };
    let b = Event { meeting: Some(link(false)), ..lunch() };
    let (one, conflict) = Event::merge(None, &a, &b);
    assert_eq!((one.meeting.map(|m| m.pending), conflict), (Some(false), false));
}

#[test]
fn a_newer_apps_file_is_refused_and_a_half_written_one_waited_for() {
    let e = lunch();
    let newer = String::from_utf8(e.bytes()).unwrap().replace("\"version\": 2", "\"version\": 99");
    assert!(matches!(merge_file(&e.key(), None, &e.bytes(), newer.as_bytes()), Merged::Refused(_)));
    let half = &e.bytes()[..40];
    assert_eq!(merge_file(&e.key(), None, &e.bytes(), half), Merged::Unreadable);
}

#[test]
fn a_sync_tools_copies_are_read_as_what_they_are_copies_of() {
    let e = lunch();
    let copy = format!("events/{ID} (conflict phone 2026-12-21).json");
    assert_eq!(Event::read(&copy, &e.bytes()), None);
    assert_eq!(Event::read_copy(&copy, &e.bytes()), Some(e));
    let c = Calendar::default_calendar();
    assert_eq!(Calendar::read_copy("calendars/default (1).json", &c.bytes()), Some(c));
}

#[test]
fn settings_are_merged_line_by_line() {
    let base = b"view=week\nhour_px=48\n";
    let one = merge_file(SETTINGS_FILE, Some(base), b"view=day\nhour_px=48\n", b"view=week\nhour_px=60\npreview=0\n");
    assert_eq!(one, Merged::One(b"view=day\nhour_px=60\npreview=0\n".to_vec()));
    assert!(is_merged(SETTINGS_FILE) && is_merged("events/x.json") && !is_merged("exports/a.ics"));
}

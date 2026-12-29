//! Files of a stranger. Each of these ended AzCalendar or stopped its window, and did so again at every start: the event was saved
//! before it was shown.

use chrono::FixedOffset;

use super::*;
use crate::{
    event::{from_json, to_json, EventError},
    ics::{parse, parse_within, IcsCalendar, ImportNote},
};

const ID: &str = "0b0f6f2e-5b8e-4c43-9a57-3f1f0d6f4b1a";

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

fn utc() -> FixedOffset {
    FixedOffset::east_opt(0).unwrap()
}

/// An event called `title` with `lines`.
fn event(title: &str, lines: &str) -> String {
    format!("BEGIN:VEVENT\r\nUID:{title}\r\nSUMMARY:{title}\r\n{lines}END:VEVENT\r\n")
}

/// `events` and, after them, an honest one that is called "After".
fn file(events: &str) -> String {
    let after = event("After", "DTSTART:20261224T170000\r\nDURATION:PT1H\r\nRRULE:FREQ=WEEKLY;BYDAY=TH\r\n");
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{events}{after}END:VCALENDAR\r\n")
}

fn over(title: &str, limit: Limit) -> ImportNote {
    ImportNote::OverLimit {
        title: title.to_string(),
        limit,
    }
}

/// The last event of `read` is the honest one, whole.
fn after_is_there(read: &IcsCalendar) {
    let after = read.events.iter().find(|e| e.title == "After").expect("the honest event of the file");
    assert!(after.repeat.is_some());
    after.to_event(ID, "").unwrap();
}

#[test]
fn an_event_of_ten_thousand_million_weeks_is_left_out_and_said() {
    for length in ["P9999999999999W", "P99999999999999999999W", "P20000W"] {
        for start in ["DTSTART;VALUE=DATE:20260101", "DTSTART:20260101T090000"] {
            let read = parse(&file(&event("Long", &format!("{start}\r\nDURATION:{length}\r\n"))), &utc()).unwrap();
            after_is_there(&read);
            // 20,000 weeks after nine o'clock is a day that there is: that event ends at midnight
            if length != "P20000W" || start.contains("VALUE=DATE") {
                assert_eq!(read.notes, [over("Long", Limit::Days)], "{start} {length}");
                assert_eq!(read.events.len(), 1);
            }
        }
    }
    let to_the_end = event("Long", "DTSTART;VALUE=DATE:00010101\r\nDTEND;VALUE=DATE:99991231\r\n");
    let read = parse(&file(&to_the_end), &utc()).unwrap();
    after_is_there(&read);
    assert_eq!(read.notes, [over("Long", Limit::Days)]);
}

#[test]
fn a_rule_that_takes_a_day_to_follow_keeps_its_first_date() {
    // 20,000 times the first of the month, counted from 1900 to a number that never comes
    let ones = vec!["1"; 20_000].join(",");
    let many: Vec<String> = (1..=31).chain(-31..=-1).map(|d: i32| d.to_string()).collect();
    let many = many.join(",");
    let rules = [
        format!("FREQ=DAILY;COUNT=4000000000;BYMONTHDAY={ones}"),
        format!("FREQ=DAILY;COUNT=4000000000;BYMONTHDAY={many}"),
    ];
    for rule in &rules {
        let read = parse(&file(&event("Often", &format!("DTSTART:19000101T090000\r\nRRULE:{rule}\r\n"))), &utc()).unwrap();
        after_is_there(&read);
        for event in &read.events {
            // what is shown of it is found in little time, also far away
            let made = event.to_event(ID, "").unwrap();
            for year in [1900, 2026, 2100] {
                assert!(made.starts_between(day(year, 1, 1), day(year, 2, 11)).len() <= 42);
            }
        }
    }
    let read = parse(&file(&event("Often", &format!("DTSTART:19000101T090000\r\nRRULE:{}\r\n", rules[1]))), &utc()).unwrap();
    assert_eq!(read.notes, [over("Often", Limit::Repeat)]);
    assert_eq!(read.events[0].repeat, None);
}

#[test]
fn the_rules_of_one_file_are_followed_up_to_a_limit() {
    let limits = CalendarLimits {
        file_repeat_work: 1_000,
        ..CalendarLimits::standard()
    };
    let weekly = event("Weekly", "DTSTART:20260101T090000\r\nRRULE:FREQ=WEEKLY;BYDAY=TH\r\n").repeat(1_000);
    let read = parse_within(&file(&weekly), &utc(), &limits).unwrap();
    assert_eq!(read.events.len(), 1_001, "all the events are there");
    let kept = read.events.iter().filter(|e| e.repeat.is_some()).count();
    assert!((1..100).contains(&kept), "{kept} rules");
    assert_eq!(read.notes.len(), 1_001 - kept);
}

#[test]
fn guests_exceptions_texts_and_reminders_over_a_limit_are_said() {
    let limits = CalendarLimits {
        title_chars: 5,
        location_chars: 5,
        notes_chars: 5,
        guests: 2,
        exceptions: 2,
        ..CalendarLimits::standard()
    };
    let read = |lines: &str| {
        let text = format!("BEGIN:VCALENDAR\r\n{}END:VCALENDAR\r\n", event("Party", lines));
        parse_within(&text, &utc(), &limits).unwrap()
    };
    // just below: whole
    let below = read(
        "DTSTART:20260930T090000\r\nLOCATION:Room4\r\nDESCRIPTION:Cakes\r\nRRULE:FREQ=WEEKLY\r\n\
         EXDATE:20261007T090000,20261014T090000,20261007T090000\r\nATTENDEE:mailto:a@example.com\r\n\
         ATTENDEE:mailto:b@example.com\r\nATTENDEE:mailto:A@example.com\r\nBEGIN:VALARM\r\nTRIGGER:-P366D\r\nEND:VALARM\r\n",
    );
    assert!(below.notes.is_empty(), "{:?}", below.notes);
    assert_eq!((below.events[0].attendees.len(), below.events[0].except.len()), (2, 2));

    let guests = read(
        "DTSTART:20260930T090000\r\nATTENDEE:mailto:a@example.com\r\nATTENDEE:mailto:b@example.com\r\n\
         ATTENDEE:mailto:c@example.com\r\n",
    );
    assert_eq!(guests.notes, [over("Party", Limit::Guests)]);
    assert_eq!(guests.events[0].attendees.len(), 2);

    let except = read(
        "DTSTART:20260930T090000\r\nRRULE:FREQ=WEEKLY\r\nEXDATE:20261007T090000,20261014T090000,20261021T090000\r\n",
    );
    assert_eq!(except.notes, [over("Party", Limit::Repeat)]);
    assert_eq!((except.events[0].repeat.is_none(), except.events[0].except.len()), (true, 0));

    // cut between two letters, also where a letter has more than one byte
    let place = read(&format!("DTSTART:20260930T090000\r\nLOCATION:{}\r\n", "\u{fc}".repeat(9)));
    assert_eq!(place.notes, [over("Party", Limit::Location)]);
    assert_eq!(place.events[0].location, "\u{fc}".repeat(5));

    let early = read("DTSTART:20260930T090000\r\nBEGIN:VALARM\r\nTRIGGER:-P9999999W\r\nEND:VALARM\r\n");
    assert_eq!(early.notes, [over("Party", Limit::Reminder)]);
    assert_eq!(early.events[0].reminder, None);
}

#[test]
fn a_time_zone_that_changes_the_clock_every_day_is_not_followed() {
    let zone = |rule: &str| {
        format!(
            "BEGIN:VTIMEZONE\r\nTZID:X\r\nBEGIN:STANDARD\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\n\
             DTSTART:16010101T000000\r\nRRULE:{rule}\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n{}",
            event("Sync", "DTSTART;TZID=X:20260930T090000\r\n")
        )
    };
    for rule in ["FREQ=DAILY", "FREQ=YEARLY;BYDAY=MO,TU,WE,TH,FR,SA,SU"] {
        let read = parse(&file(&zone(rule)), &utc()).unwrap();
        assert_eq!(read.notes, [ImportNote::ZoneWithoutRules(String::from("X"))], "{rule}");
        assert_eq!(read.events[0].start.to_string(), "09:00:00", "as written");
    }
    let read = parse(&file(&zone("FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU")), &utc()).unwrap();
    assert!(read.notes.is_empty(), "{:?}", read.notes);
    assert_eq!(read.events[0].start.to_string(), "08:00:00");
}

/// The event files are read at every start: one that would stop the window is refused, by name of what it has too much of.
#[test]
fn an_event_file_over_a_limit_is_refused() {
    let honest = Event::create_all_day(ID, "Holiday", day(2026, 10, 9), day(2026, 10, 11)).unwrap();
    let json = to_json(&honest);
    assert_eq!(from_json(&json).unwrap(), honest);
    let with = |from: &str, to: &str| {
        let changed = json.replace(from, to);
        assert_ne!(changed, json, "{from}");
        from_json(&changed)
    };
    assert_eq!(with("\"2026-10-11\"", "\"9999-12-31\""), Err(EventError::OverLimit(Limit::Days)));
    assert!(matches!(
        with("\"2026-10-11\"", "\"+262142-12-31\""),
        Err(EventError::BadField { field: "last_day", .. })
    ));
    let many: Vec<String> = (1..=31).chain(-31..=-1).map(|d: i32| d.to_string()).collect();
    let often = format!(
        "\"date\": \"1900-01-01\", \"repeat\": \"FREQ=DAILY;COUNT=4000000000;BYMONTHDAY={}\"",
        many.join(",")
    );
    let days = "\"date\": \"2026-10-09\"";
    let short = to_json(&Event::create_all_day(ID, "Holiday", day(2026, 10, 9), day(2026, 10, 9)).unwrap());
    assert_eq!(from_json(&short.replace(days, &often)), Err(EventError::OverLimit(Limit::Repeat)));
    assert_eq!(
        with("\"title\"", "\"reminder\": 4294967295, \"title\""),
        Err(EventError::OverLimit(Limit::Reminder))
    );
}

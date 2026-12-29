//! A calendar file of a stranger beside the events that are there.

use chrono::{FixedOffset, NaiveDate, NaiveTime};

use super::{opened, Opened};
use crate::{
    event::{Event, Meeting},
    ics,
};

const BOSS: &str = "0b0f6f2e-5b8e-4c43-9a57-3f1f0d6f4b1a";
const NEW: &str = "9d4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3";
const OTHER: &str = "1e4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3";
const ROOM: &str = "a2h859hyqkfaa11nhzxfh3gd7f";
const GUESTS_ROOM: &str = "b3h859hyqkfaa11nhzxfh3gd7f";

/// The invitation as the boss sent it, with `lines` in the place of the ones in question.
fn file(hour: u32, room: &str, server: &str, lines: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:plan@boss.example\r\nDTSTART:20261202T{hour:02}0000\r\n\
         DTEND:20261202T{:02}0000\r\nSUMMARY:Planning\r\nX-AZCAL-MEETING:azlin://meet/{room}\r\nX-AZCAL-MEETING-SERVER:{server}\r\n\
         {lines}END:VEVENT\r\nEND:VCALENDAR\r\n",
        hour + 1
    )
}

fn read(text: &str, id: &str) -> Event {
    let zone = FixedOffset::east_opt(0).unwrap();
    ics::parse(text, &zone).unwrap().events[0].to_event(id, "").unwrap()
}

fn invitation() -> String {
    file(9, ROOM, "https://meet.boss.example", "ORGANIZER:mailto:boss@boss.example\r\nSEQUENCE:1\r\n")
}

/// What Ann has: the boss's invitation, and an event that has nothing to do with it.
fn there() -> Vec<Event> {
    let day = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();
    let at = |h| NaiveTime::from_hms_opt(h, 0, 0).unwrap();
    vec![read(&invitation(), BOSS), Event::create(OTHER, "Lunch", day, at(12), at(13), None).unwrap()]
}

/// The file of the guest: the UID of the boss's event, another hour and another room. `lines`: whom it names as the organizer.
fn is_beside(lines: &str) {
    let there = there();
    let guests = read(&file(11, GUESTS_ROOM, "https://meet.guest.example", lines), NEW);
    assert_eq!(guests.uid, "plan@boss.example");
    let Opened::Beside(added) = opened(guests, &there) else { panic!("{lines}") };
    assert_eq!(added.id, NEW, "an event of its own");
    assert_eq!(added.uid, "", "two events with one UID are one event to other programs");
    assert_ne!(added.ical_uid(), there[0].ical_uid());
    assert_eq!(added.start, NaiveTime::from_hms_opt(11, 0, 0).unwrap());
}

#[test]
fn a_known_uid_with_another_organizer_changes_no_event() {
    is_beside("ORGANIZER:mailto:guest@guest.example\r\nSEQUENCE:9\r\n");
}

/// The guest has the invitation, so he can write the boss's address and a higher number into his own file.
#[test]
fn nor_does_one_that_claims_to_be_the_organizers_next_version() {
    is_beside("ORGANIZER:mailto:boss@boss.example\r\nSEQUENCE:2\r\n");
    is_beside("");
}

#[test]
fn the_same_file_opened_again_adds_nothing() {
    let mut there = there();
    assert_eq!(opened(read(&invitation(), NEW), &there), Opened::There);
    // the guest's file twice
    let guests = file(11, GUESTS_ROOM, "https://meet.guest.example", "");
    let Opened::Beside(added) = opened(read(&guests, NEW), &there) else { panic!() };
    there.push(added);
    assert_eq!(opened(read(&guests, "2e4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3"), &there), Opened::There);
}

/// A file of the person's own: AzCalendar's event has a room with a code and a calendar, and the export says neither.
#[test]
fn an_export_opened_again_adds_nothing() {
    let mut mine = there().remove(1);
    mine.calendar = String::from("3e4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3");
    mine.meeting = Some(Meeting {
        link: format!("azlin://meet/{ROOM}"),
        server: String::from("https://meet.example.com"),
        code: String::from("xq4-8kd-2nm"),
        expires: String::from("2026-12-03T13:00:00.000Z"),
        starts_at: String::new(),
        ends_at: String::new(),
        pending: false,
    });
    let stamp = mine.date.and_time(mine.start);
    let text = ics::write(&[&mine], "Mine", stamp);
    assert_eq!(opened(read(&text, NEW), &[mine]), Opened::There);
}

#[test]
fn an_event_nobody_has_yet_is_added_as_it_is() {
    let there = there().split_off(1);
    let boss = read(&invitation(), NEW);
    assert_eq!(opened(boss.clone(), &there), Opened::New(boss), "with its UID");
    // a file without a UID
    let none = read(&invitation().replace("UID:plan@boss.example\r\n", ""), NEW);
    assert_eq!(opened(none.clone(), &there), Opened::New(none));
}

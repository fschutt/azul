use azul_appkit::command_bar_rules::check;
use chrono::NaiveDate;

use super::*;
use crate::event::Event;

fn event(title: &str, day: u32, hour: u32) -> Event {
    Event::create(
        &crate::event::new_event_id(),
        title,
        NaiveDate::from_ymd_opt(2026, 12, day).unwrap(),
        chrono::NaiveTime::from_hms_opt(hour, 0, 0).unwrap(),
        chrono::NaiveTime::from_hms_opt(hour + 1, 0, 0).unwrap(),
        None,
    )
    .unwrap()
}

#[test]
fn the_table_has_no_problem_the_bar_can_name() {
    assert_eq!(check(&COMMANDS), Vec::<String>::new());
}

#[test]
fn the_actions_are_numbered_by_their_place_in_the_table() {
    for (index, command) in COMMANDS.iter().enumerate() {
        assert_eq!(command.action, index, "{}", command.name);
    }
}

#[test]
fn go_takes_a_date_and_every_view_command_names_a_view() {
    let go = COMMANDS.iter().find(|c| c.action == action::GO).unwrap();
    assert!(go.args.takes_text());
    for a in [action::DAY, action::WORK_WEEK, action::WEEK, action::MONTH, action::SCHEDULE] {
        assert!(view_of(a).is_some(), "{a}");
    }
    assert!(view_of(action::TODAY).is_none());
}

#[test]
fn a_command_on_an_event_says_why_it_cannot_run() {
    assert_eq!(unavailable_why(action::DELETE, false, false), Some("azcalendar-needs-an-event"));
    assert_eq!(unavailable_why(action::DELETE, true, false), None);
    assert_eq!(unavailable_why(action::JOIN_MEETING, true, false), Some("azcalendar-needs-a-meeting"));
    assert_eq!(unavailable_why(action::COPY_LINK, true, true), None);
    for a in [action::NEW_APPOINTMENT, action::TODAY, action::GO, action::PRINT, action::ABOUT] {
        assert_eq!(unavailable_why(a, false, false), None);
    }
}

#[test]
fn a_search_finds_the_title_the_place_the_notes_and_the_people_in_date_order() {
    let mut roadmap = event("Roadmap planning", 8, 10);
    roadmap.location = String::from("Room 2");
    let mut lunch = event("Lunch", 2, 12);
    lunch.notes = String::from("talk about the ROADMAP");
    let mut call = event("Call", 5, 9);
    call.attendees = vec![String::from("anna.berger@example.org")];
    let events = vec![roadmap, lunch, call, event("Yoga", 3, 18)];
    assert_eq!(matching(&events, "roadmap"), vec![1, 0], "title and notes, by day");
    assert_eq!(matching(&events, "room 2"), vec![0]);
    assert_eq!(matching(&events, "ANNA"), vec![2], "an attendee, whatever the case");
    assert!(matching(&events, "   ").is_empty(), "nothing typed, nothing found");
    assert!(matching(&events, "zebra").is_empty());
}

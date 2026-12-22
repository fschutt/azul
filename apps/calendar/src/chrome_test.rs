use super::*;

#[test]
fn the_footer_has_nothing_to_say_while_no_meeting_link_waits() {
    assert_eq!(link_note(0, 0, false), None);
    assert_eq!(link_note(0, 0, true), None, "a failed try with nothing left to send says nothing");
}

#[test]
fn the_footer_names_the_state_of_the_links_that_wait() {
    assert_eq!(link_note(3, 0, false), Some(LinkNote::Waiting(3)));
    assert_eq!(link_note(3, 0, true), Some(LinkNote::Unreached(3)));
    assert_eq!(link_note(3, 2, false), Some(LinkNote::Sending(2)), "a send under way comes first");
    assert_eq!(link_note(3, 2, true), Some(LinkNote::Sending(2)));
}

/// A calendar with the default calendar and "Work", in a folder of its own.
fn with_work(name: &str) -> (CalState, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("azcal-chrome-{name}-{}", std::process::id()));
    let mut s = crate::server_events::server_events_test::state(&dir);
    s.calendars = vec![calendars::Calendar::default_calendar(), Calendar { id: "w".into(), name: "Work".into(), colour: Colour::Green }];
    (s, dir)
}

#[test]
fn a_calendars_name_is_kept_when_the_page_is_shut_from_under_its_field() {
    let (mut s, _dir) = with_work("shut");
    s.calendar_typed = Some(("w".into(), " Studio ".into()));
    store_typed_name(&mut s);
    assert_eq!(s.calendars[1].name, "Studio");
    assert!(s.calendar_typed.is_none());
    // an empty name is no name: the old one stays
    s.calendar_typed = Some(("w".into(), "  ".into()));
    store_typed_name(&mut s);
    assert_eq!(s.calendars[1].name, "Studio");
    assert!(s.calendar_error.is_empty(), "nobody is there to read it");
}

#[test]
fn an_empty_name_is_refused_and_the_old_one_typed_back_takes_the_error_away() {
    let _words = crate::l10n::in_english();
    let (mut s, _dir) = with_work("empty");
    assert!(rename_calendar(&mut s, "w", ""));
    assert!(!s.calendar_error.is_empty());
    assert!(rename_calendar(&mut s, "w", "Work"), "the page is drawn again without the error");
    assert!(s.calendar_error.is_empty());
    assert!(!rename_calendar(&mut s, "w", "Work"), "the same name writes nothing");
    assert!(!rename_calendar(&mut s, "gone", "Other"), "a calendar another device removed");
    assert_eq!(s.calendars.len(), 2);
}

#[test]
fn an_event_saved_into_a_hidden_calendar_shows_the_calendar() {
    let (mut s, _dir) = with_work("hidden");
    s.hidden.insert("w".into());
    let day = NaiveDate::from_ymd_opt(2026, 6, 3).expect("a day");
    let time = |h| chrono::NaiveTime::from_hms_opt(h, 0, 0).expect("a time");
    let mut event = event::Event::create(&event::new_event_id(), "Dentist", day, time(9), time(10), None).expect("an event");
    event.calendar = "w".into();
    assert!(!s.shows(&event));
    show_calendar_of(&mut s, &event);
    assert!(s.shows(&event));
    // a calendar that is shown stays so
    show_calendar_of(&mut s, &event);
    assert!(s.shows(&event));
}

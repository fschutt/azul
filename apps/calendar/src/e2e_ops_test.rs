use super::*;

#[test]
fn every_op_has_the_apps_prefix_a_summary_and_a_name_of_its_own() {
    let mut seen = std::collections::BTreeSet::new();
    for (name, summary) in OPS {
        assert!(name.starts_with("azcal_"), "{name}");
        assert!(!summary.is_empty(), "{name}");
        assert!(seen.insert(name), "{name} is listed twice");
    }
    assert_eq!(seen.len(), OPS.len());
}

#[test]
fn an_ops_description_is_a_json_object_with_its_name() {
    let def: serde_json::Value = serde_json::from_str(&op_def(OP_VIEW, "show a view")).unwrap();
    assert_eq!(def["name"], OP_VIEW);
    assert_eq!(def["summary"], "show a view");
}

#[test]
fn the_sample_is_only_in_memory_and_only_into_an_empty_calendar() {
    let today = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
    let (mut events, mut calendars) = (Vec::new(), vec![Calendar::default_calendar()]);
    let added = load_sample(&mut events, &mut calendars, today);
    assert!(added >= 5, "a week of events: {added}");
    assert_eq!(events.len(), added);
    assert!(calendars.iter().any(|c| c.name == "Work"), "the Work calendar");
    assert_eq!(calendars.len(), 2, "the default one and Work");
    assert_eq!(load_sample(&mut events, &mut calendars, today), 0, "twice adds nothing");
    assert_eq!(events.len(), added);
    // an event of the user's is never joined by the sample
    let mut mine = vec![events[0].clone()];
    assert_eq!(load_sample(&mut mine, &mut calendars, today), 0);
    assert_eq!(mine.len(), 1);
}

#[test]
fn a_page_and_a_date_are_named_the_way_the_command_line_names_them() {
    assert_eq!(page_of("print"), Some(BackstagePage::Print));
    assert_eq!(page_of("calendars"), Some(BackstagePage::Calendars));
    assert_eq!(page_of("nope"), None);
    assert_eq!(date_of("2026-11-28"), NaiveDate::from_ymd_opt(2026, 11, 28));
    assert_eq!(date_of(" 2026-1-5 "), NaiveDate::from_ymd_opt(2026, 1, 5));
    assert_eq!(date_of("2026-13-01"), None);
    assert_eq!(date_of("tomorrow"), None);
    assert_eq!(date_of(""), None);
}

#[test]
fn many_events_are_valid_spread_over_the_year_and_cut_at_the_import_cap() {
    let today = NaiveDate::from_ymd_opt(2026, 12, 5).unwrap();
    let cal = crate::calendars::new_calendar_id();
    let few = sample::many_events(today, &cal, 40, event::new_event_id);
    assert_eq!(few.len(), 40);
    assert!(few.iter().all(|e| e.calendar == cal && e.end > e.start));
    assert!(few.iter().any(|e| e.all_day), "some events take the whole day");
    let ids: std::collections::BTreeSet<_> = few.iter().map(|e| e.id.clone()).collect();
    assert_eq!(ids.len(), 40, "each has an id of its own");
    let all = sample::many_events(today, &cal, 9_999, event::new_event_id);
    assert_eq!(all.len(), sample::MANY_EVENTS_MAX);
    let (first, last) = (all.iter().map(|e| e.date).min().unwrap(), all.iter().map(|e| e.date).max().unwrap());
    assert!((last - first).num_days() < 366, "inside one year: {first} to {last}");
    assert!(sample::many_events(today, &cal, 0, event::new_event_id).is_empty());
}

#[test]
fn the_showcase_week_is_valid_has_people_a_room_link_and_events_that_overlap() {
    let today = NaiveDate::from_ymd_opt(2026, 12, 5).unwrap();
    let (mut events, mut calendars) = (Vec::new(), vec![Calendar::default_calendar()]);
    let added = load_showcase(&mut events, &mut calendars, today);
    assert!(added >= 15, "a busy week: {added}");
    assert_eq!(calendars.len(), 5, "the default calendar and four more");
    let names: Vec<&str> = calendars.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Calendar", "Work", "Product", "Events", "Family"]);
    // every event is in a calendar that exists
    assert!(events.iter().all(|e| e.calendar.is_empty() || calendars.iter().any(|c| c.id == e.calendar)));
    assert!(events.iter().any(|e| e.attendees.len() >= 3), "meetings with people");
    assert!(events.iter().all(|e| e.attendees.iter().all(|a| a.ends_with("@example.org"))), "made-up addresses only");
    assert!(events.iter().any(|e| e.meeting.is_some()), "a room link");
    assert!(events.iter().any(|e| e.all_day && e.span_days() > 1), "a several-day event");
    // two events overlap on Monday afternoon
    let monday = crate::week::week_start(today, chrono::Weekday::Mon);
    let on_monday: Vec<&Event> = events.iter().filter(|e| e.date == monday && !e.all_day).collect();
    assert!(on_monday.iter().any(|a| on_monday.iter().any(|b| a.id != b.id && a.start < b.end && b.start < a.end)));
    // a second load adds nothing
    assert_eq!(load_showcase(&mut events, &mut calendars, today), 0);
}

//! What a form does with an event another device changed while it was open.

use chrono::{NaiveDate, NaiveTime};

use super::*;

fn lunch() -> Event {
    let time = |h| NaiveTime::from_hms_opt(h, 0, 0).unwrap();
    let day = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
    Event::create("0b0f6f2e-5b8e-4c43-9a57-3f1f0d6f4b1a", "Lunch", day, time(12), time(13), None).unwrap()
}

#[test]
fn a_form_keeps_the_fields_another_device_changed_meanwhile() {
    let opened = lunch();
    let now = Event { location: "Canteen".into(), ..opened.clone() };
    let form = Event { title: "Team lunch".into(), ..opened.clone() };
    let saved = with_changes_outside(&[now], Some(&opened), vec![form]);
    assert_eq!(saved.len(), 1);
    assert_eq!((saved[0].title.as_str(), saved[0].location.as_str()), ("Team lunch", "Canteen"));
}

#[test]
fn a_form_and_another_device_that_change_one_field_make_two_events() {
    let opened = lunch();
    let now = Event { title: "Lunch with Bo".into(), ..opened.clone() };
    let form = Event { title: "Team lunch".into(), ..opened.clone() };
    let saved = with_changes_outside(&[now], Some(&opened), vec![form.clone()]);
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0].title, "Lunch with Bo (2)");
    assert_eq!(saved[1], form, "the event of the form is the last one: the window shows it");
    assert_eq!(with_changes_outside(&[opened.clone()], Some(&opened), vec![form.clone()]), [form]);
}

//! A contact or an event another device saves while a program's save of it is on its way.

use super::*;
use crate::memory::memory_test::ChangedAfterLook;

#[test]
fn a_contact_another_device_saved_meanwhile_is_not_written_over() {
    let f = fixture();
    let key = format!("contacts/{CARD}.vcf");
    let theirs = CARD_TEXT.replace("END:VCARD", "NOTE:from the phone\r\nEND:VCARD");
    let href = card_href(CARD);
    let etag = ask(&f.pim, "GET", &href, &[], "")
        .header("ETag")
        .unwrap()
        .to_string();
    let (at, text_there) = (key.clone(), theirs.clone());
    let changing = ChangedAfterLook::new(f.contacts.clone(), &key, move |d| {
        d.put(&at, text_there.as_bytes()).unwrap();
    });
    let pim = Pim::new(
        Arc::new(changing),
        f.calendar.clone(),
        Names::in_memory(),
        ADDRESS,
    );
    let mine = CARD_TEXT.replace("END:VCARD", "NOTE:from the desk\r\nEND:VCARD");
    let answer = ask(&pim, "PUT", &href, &[("If-Match", etag.as_str())], &mine);
    assert_eq!(
        answer.status,
        Status::PRECONDITION_FAILED,
        "{}",
        text(&answer)
    );
    assert_eq!(f.contacts.get(&key).unwrap(), theirs.as_bytes());
}

#[test]
fn an_event_another_device_saved_meanwhile_is_not_written_over() {
    let f = fixture();
    let key = event::object_key(EVENT);
    let mut theirs = stored(&f.calendar, EVENT);
    theirs.title = String::from("Standup in room 4");
    let (at_key, json) = (key.clone(), event::to_json(&theirs));
    let changing = ChangedAfterLook::new(f.calendar.clone(), &key, move |d| {
        d.put(&at_key, json.as_bytes()).unwrap();
    });
    let pim = Pim::new(
        f.contacts.clone(),
        Arc::new(changing),
        Names::in_memory(),
        ADDRESS,
    );
    let answer = ask(
        &pim,
        "PUT",
        &format!("/calendars/default/{EVENT}.ics"),
        &[],
        DENTIST,
    );
    assert_eq!(
        answer.status,
        Status::PRECONDITION_FAILED,
        "{}",
        text(&answer)
    );
    assert_eq!(stored(&f.calendar, EVENT).title, "Standup in room 4");
}

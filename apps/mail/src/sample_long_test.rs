//! The long sample mailbox of the list's scroll scenarios: message n is a plain mail whose number is
//! its place in the list, and all of them stand in one date group.

use super::*;

#[test]
fn a_synthetic_message_is_a_plain_mail_numbered_by_its_place() {
    let view = message::parse_view(&synthetic_message(7)).expect("a message");
    assert_eq!(view.subject, "Message 0007");
    assert!(view.from.contains("Sender 0007"), "{}", view.from);
    assert!(view.text.contains("Body of message 0007."), "{}", view.text);
    assert!(view.attachments.is_empty() && view.html.is_none());
}

#[test]
fn the_newest_is_number_one_and_all_of_them_are_old() {
    let seconds = |n: usize| {
        let view = message::parse_view(&synthetic_message(n)).expect("a message");
        chrono::DateTime::parse_from_rfc3339(&view.date)
            .expect("a date")
            .timestamp()
    };
    assert!(seconds(1) > seconds(2) && seconds(2) > seconds(20_000), "a minute apart, newest first");
    // 2020, whichever day a test runs on: a month away from any "today", so one date group
    assert!(seconds(1) < 1_609_459_200, "before 2021");
    assert!(seconds(20_000) > 1_577_836_800, "after the start of 2020");
}

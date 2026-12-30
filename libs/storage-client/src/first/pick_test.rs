use azlin_cluster_map::names::{LinkId, RootId};

use super::*;

fn address(port: u16) -> StorageAddress {
    let key = LinkId::from_bytes([0xa1; 48]);
    let root = RootId::from_bytes([0x5c; 48]);
    StorageAddress::new(([203, 0, 113, 7], port).into(), key, root).expect("an address")
}

/// Somebody clicks on a text in a mail. The app opens with the text in the field, and that is all.
#[test]
fn a_text_that_was_clicked_on_connects_nobody() {
    let mut page = Picker::new();
    let text = address(1).to_string();
    assert_eq!(page.on(Event::Opened(text.clone())), None);
    assert_eq!(page.typed(), text);
    assert_eq!(page.step(), &Step::Choose);
    assert_eq!(page.on(Event::Connect), Some(Work::Meet(address(1))));
    assert!(page.waits());
}

/// While one storage is being asked, a second click in a mail does not put another one in its place.
#[test]
fn a_second_text_does_not_take_the_place_of_the_first() {
    let mut page = Picker::new();
    let _ = page.on(Event::Typed(address(1).to_string()));
    assert_eq!(page.on(Event::Connect), Some(Work::Meet(address(1))));
    assert_eq!(page.on(Event::Opened(address(2).to_string())), None);
    assert_eq!(page.on(Event::Typed(address(2).to_string())), None);
    assert_eq!(
        page.on(Event::Connect),
        None,
        "the second press of a double click"
    );
    assert_eq!(page.step(), &Step::Meeting(address(1)));
    assert_eq!(page.typed(), address(1).to_string());
}

#[test]
fn a_text_that_is_no_storage_says_so_at_the_field() {
    let mut page = Picker::new();
    for (text, why) in [
        ("azlin://meet/abc#secret", Fault::OtherApp(App::Meet)),
        ("https://example.org", Fault::Text(NotRead::OtherText)),
        ("azlin://203.0.113.7:12611/a1", Fault::Text(NotRead::NoKey)),
    ] {
        assert_eq!(page.on(Event::Typed(text.to_string())), None);
        assert_eq!(page.fault(), None, "typing takes the last reason away");
        assert_eq!(page.on(Event::Connect), None);
        assert_eq!(page.fault(), Some(&why));
        assert_eq!(page.step(), &Step::Choose);
    }
}

/// The person went back and asks another storage. What the first one says now belongs nowhere.
#[test]
fn an_answer_that_nobody_waits_for_changes_nothing() {
    let mut page = Picker::new();
    let _ = page.on(Event::Typed(address(1).to_string()));
    let _ = page.on(Event::Connect);
    assert_eq!(page.on(Event::Back), Some(Work::Leave));
    let failed = |port| Done::Failed(address(port), Fault::NotDone(NotDone::Stopped));
    page.done(failed(1));
    assert_eq!((page.step(), page.fault()), (&Step::Choose, None));

    let _ = page.on(Event::Typed(address(2).to_string()));
    let _ = page.on(Event::Connect);
    page.done(Done::Connected(address(1)));
    page.done(failed(1));
    page.done(Done::Left);
    assert_eq!(page.step(), &Step::Meeting(address(2)));

    page.done(failed(2));
    assert_eq!(page.step(), &Step::Choose);
    assert_eq!(page.fault(), Some(&Fault::NotDone(NotDone::Stopped)));
    assert_eq!(
        page.typed(),
        address(2).to_string(),
        "the text stays, to try again"
    );
}

/// A phone shows a text with the account to a new laptop. The page keeps the number for the step after it.
#[test]
fn the_account_in_a_text_is_there_for_the_next_step() {
    let mut page = Picker::new();
    let text = format!("{}&account={}", address(1), "0a".repeat(16));
    let _ = page.on(Event::Typed(text));
    assert_eq!(page.on(Event::Connect), Some(Work::Meet(address(1))));
    assert_eq!(page.account(), Some(AccountNumber::from_bytes([0x0a; 16])));
    let _ = page.on(Event::Back);
    let _ = page.on(Event::Typed(address(1).to_string()));
    let _ = page.on(Event::Connect);
    assert_eq!(page.account(), None);
}

use azlin_cluster_map::{
    address::InvitationSecret,
    names::{LinkId, RootId},
};
use azlin_seams::AccountKind;

use super::*;

fn address(port: u16) -> StorageAddress {
    let key = LinkId::from_bytes([0xa1; 48]);
    let root = RootId::from_bytes([0x5c; 48]);
    StorageAddress::new(([203, 0, 113, 7], port).into(), key, root).expect("an address")
}

fn question(number: u64, port: u16) -> Question {
    Question {
        number,
        address: address(port),
    }
}

/// Somebody clicks on a text in a mail. The app opens with the text in the field, and that is all.
#[test]
fn a_text_that_was_clicked_on_connects_nobody() {
    let mut page = Picker::new();
    let text = address(1).to_string();
    assert_eq!(page.on(Event::Opened(text.clone())), None);
    assert_eq!(page.typed(), text);
    assert_eq!(page.step(), &Step::Choose);
    assert_eq!(page.on(Event::Connect), Some(Work::Meet(question(1, 1))));
    assert!(page.waits());
}

/// Whoever has the secret of an invitation takes the account that is meant for somebody else, so no log may have it.
#[test]
fn an_invitation_does_not_get_into_a_log() {
    let secret = InvitationSecret::from_bytes([0xe7; 32]);
    let storage = address(1);
    let kind = AccountKind::Personal;
    let text = InvitedAddress {
        storage,
        secret,
        kind,
    }
    .to_string();
    let digits = "e7".repeat(4);
    assert!(text.contains(&digits), "{text}");
    let mut page = Picker::new();
    let _ = page.on(Event::Opened(text.clone()));
    assert_eq!(page.typed(), text);
    let before = format!("{page:?}");
    let _ = page.on(Event::Connect);
    let said = [
        before,
        format!("{page:?}"),
        format!("{:?}", Event::Typed(text.clone())),
        format!("{:?}", Event::Opened(text)),
    ];
    for said in said {
        assert!(!said.contains(&digits), "{said}");
    }
}

/// While one storage is being asked, a second click in a mail does not put another one in its place.
#[test]
fn a_second_text_does_not_take_the_place_of_the_first() {
    let mut page = Picker::new();
    let _ = page.on(Event::Typed(address(1).to_string()));
    assert_eq!(page.on(Event::Connect), Some(Work::Meet(question(1, 1))));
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

/// The person went back and asks again, the same storage or another one. What the first one says now belongs nowhere.
#[test]
fn an_answer_that_nobody_waits_for_changes_nothing() {
    let mut page = Picker::new();
    let failed = |question| Done::Failed(question, Fault::NotDone(NotDone::Stopped));
    let mut before = Vec::new();
    for (number, port) in [(1, 1), (2, 1), (3, 2)] {
        let _ = page.on(Event::Typed(address(port).to_string()));
        let asked = question(number, port);
        assert_eq!(page.on(Event::Connect), Some(Work::Meet(asked)));
        for old in &before {
            page.done(failed(*old));
            page.done(Done::Connected(*old));
        }
        page.done(Done::Left);
        assert_eq!(page.step(), &Step::Meeting(address(port)));
        before.push(asked);

        assert_eq!(page.on(Event::Back), Some(Work::Leave));
        page.done(failed(asked));
        assert_eq!((page.step(), page.fault()), (&Step::Choose, None));
    }
}

/// It did not work. The reason stands at the field, and the text is still there to try again.
#[test]
fn a_question_that_failed_leaves_the_text_in_the_field() {
    let mut page = Picker::new();
    let _ = page.on(Event::Typed(address(1).to_string()));
    let _ = page.on(Event::Connect);
    let why = Fault::NotDone(NotDone::Stopped);
    page.done(Done::Failed(question(1, 1), why.clone()));
    assert_eq!((page.step(), page.fault()), (&Step::Choose, Some(&why)));
    assert_eq!(page.typed(), address(1).to_string());
}

/// A phone shows a text with the account to a new laptop. The page keeps the number for the step after it.
#[test]
fn the_account_in_a_text_is_there_for_the_next_step() {
    let mut page = Picker::new();
    let text = format!("{}&account={}", address(1), "0a".repeat(16));
    let _ = page.on(Event::Typed(text));
    assert_eq!(page.on(Event::Connect), Some(Work::Meet(question(1, 1))));
    assert_eq!(page.account(), Some(AccountNumber::from_bytes([0x0a; 16])));
    let _ = page.on(Event::Back);
    let _ = page.on(Event::Typed(address(1).to_string()));
    let _ = page.on(Event::Connect);
    assert_eq!(page.account(), None);
}

/// Her brother has invited her. The page asks the storage of the line, and the secret is there when the app opens her account. A text
/// without a secret, typed after it, does not get the secret of the one before.
#[test]
fn the_secret_of_an_invitation_is_there_for_the_next_step() {
    let mut page = Picker::new();
    let text = format!("{}&invite={}&kind=family", address(1), "c4".repeat(32));
    let _ = page.on(Event::Opened(text));
    assert_eq!(page.invitation(), None, "nobody has pressed the button");
    assert_eq!(page.on(Event::Connect), Some(Work::Meet(question(1, 1))));
    let invited = page.invitation().expect("an invitation");
    assert_eq!(invited.secret, InvitationSecret::from_bytes([0xc4; 32]));
    assert_eq!(invited.kind, AccountKind::Family);
    assert_eq!(page.account(), None);
    let _ = page.on(Event::Back);
    let _ = page.on(Event::Typed(address(1).to_string()));
    let _ = page.on(Event::Connect);
    assert_eq!(page.invitation(), None);
}

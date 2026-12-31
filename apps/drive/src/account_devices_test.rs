//! The dialog of the computers of an account: a computer comes in only after the person has compared the words.

use azcloud_kit::devices::Joining;
use azlin_seams::{DeviceId, Stamp};

use super::*;

fn dialog() -> Dialog {
    Dialog {
        number: 1,
        drive_id: String::from("space-81ab"),
        account: String::from("6f0c"),
        shows: Shows::List(None),
        lens: Lens::default(),
        busy: false,
        error: Text::default(),
    }
}

fn listed(number: u8, is_this: bool) -> Listed {
    Listed {
        device: DeviceId::from_bytes([number; 32]),
        called: Called::by(None, &DeviceId::from_bytes([number; 32])),
        is_this,
        since: Stamp::from_secs(1_700_000_000),
        waits_until: None,
        last_seen: None,
        twice_on: None,
    }
}

/// Example: a backup of the laptop was put on a second computer, or somebody has copied its folder. The person reads it at the line of the
/// laptop, and only she decides. The day is the one of the servers, also where it is still the evening before.
#[test]
fn a_key_that_two_computers_use_is_said_at_the_line_of_the_computer() {
    let day = azlin_regbase::DayStart::from_start(Stamp::from_secs(1_798_588_800));
    let mut copied = listed(2, false);
    assert_eq!(key_used_twice(&copied), None);
    assert!(!small_print(&copied).contains("2026"));
    (copied.twice_on, copied.last_seen) = (day, day);
    assert!(small_print(&copied).contains("30") && small_print(&copied).contains("2026"), "{}", small_print(&copied));
    let said = key_used_twice(&copied).expect("a warning");
    copied.is_this = true;
    assert_ne!(key_used_twice(&copied).expect("a warning"), said, "this computer has no button to remove itself");
}

/// What the new computer has on its screen.
fn code_and_words() -> (String, String) {
    let shown = Joining::begin().and_then(|joining| joining.shown()).expect("a new computer");
    (shown.code, shown.words)
}

#[test]
fn a_computer_comes_in_only_after_the_words_were_compared() {
    let (code, on_the_other_screen) = code_and_words();
    let mut d = dialog();
    assert!(d.on(DeviceEvent::Add).is_none());
    assert!(d.on(DeviceEvent::Same).is_none(), "there is no code yet");
    d.on(DeviceEvent::Typed(format!("{code}\n")));
    assert!(d.on(DeviceEvent::Same).is_none(), "nobody has seen the words");
    assert!(d.on(DeviceEvent::Compare).is_none(), "comparing sends nothing");
    let Shows::Words { seen, .. } = &d.shows else {
        panic!("the words are shown: {:?}", d.error);
    };
    assert_eq!(words(seen.code()), on_the_other_screen);
    assert!(matches!(d.on(DeviceEvent::Same), Some(DeviceWork::LetIn(_))));
    assert!(d.on(DeviceEvent::Same).is_none(), "the second press of a double click");
}

/// "Laptop" goes with the code of the new computer, and one without a name comes in too. RED when the name is lost on the way, or when a name that
/// turns the text around ("exe.annA") lets a computer in.
#[test]
fn a_new_computer_comes_in_with_its_name() {
    let comes = |name: &str| {
        let mut d = dialog();
        d.on(DeviceEvent::Add);
        d.on(DeviceEvent::Typed(code_and_words().0));
        d.on(DeviceEvent::Compare);
        d.on(DeviceEvent::Named(String::from(name)));
        (d.on(DeviceEvent::Same), d.error)
    };
    let without = |text: &str| SeenCode::from_text(text).expect("a code").same_words();
    let (code, _) = code_and_words();
    let laptop = named(without(&code), " Laptop ").expect("a good name");
    assert_eq!(laptop, without(&code).called(Name::new("Laptop").expect("a name")));
    assert_ne!(laptop, without(&code));
    assert!(matches!(comes("Laptop"), (Some(DeviceWork::LetIn(_)), _)));
    assert!(matches!(comes("  "), (Some(DeviceWork::LetIn(_)), _)));
    for (name, says) in [
        ("L".repeat(5000), "azdrive-storage-name-long"),
        (String::from("exe.\u{202e}annA"), "azdrive-storage-name-hidden"),
    ] {
        let (work, error) = comes(&name);
        assert!(work.is_none(), "{name:.20} lets a computer in");
        assert_eq!(error, Text::key(says));
    }
}

/// Anna has lost "Anna's phone". RED when the list shows only the day on which it came, or when the name hides that a new one still waits.
#[test]
fn a_computer_stands_in_the_list_with_its_name() {
    let mut phone = listed(2, false);
    let nameless = name_of(&phone);
    phone.called = Called::Name(Name::new("Anna's phone").expect("a name"));
    assert_eq!(name_of(&phone), "Anna's phone");
    assert!(small_print(&phone).contains(&nameless), "{}", small_print(&phone));
    phone.waits_until = Some(Stamp::from_secs(1_798_588_800));
    let waits = since(&phone);
    assert_ne!(waits, nameless);
    assert!(small_print(&phone).contains(&waits));
    phone.is_this = true;
    assert_ne!(name_of(&phone), "Anna's phone", "nothing says that it is this one");
    assert!(name_of(&phone).contains("Anna's phone"));
}

/// Somebody has put his own code in the place of the right one. The words differ, and the person says so.
#[test]
fn other_words_let_nobody_in() {
    let mut d = dialog();
    d.on(DeviceEvent::Add);
    d.on(DeviceEvent::Typed(code_and_words().0));
    d.on(DeviceEvent::Compare);
    assert!(matches!(d.on(DeviceEvent::Back), Some(DeviceWork::List)));
    d.done(DeviceDone::Listed(vec![listed(1, true)]));
    assert!(d.on(DeviceEvent::Same).is_none(), "the code is forgotten");
}

#[test]
fn a_text_that_is_no_code_is_told() {
    let mut d = dialog();
    d.on(DeviceEvent::Add);
    d.on(DeviceEvent::Typed(String::from("azlin://203.0.113.7:12611")));
    d.on(DeviceEvent::Compare);
    assert!(matches!(d.shows, Shows::Code(_)));
    assert_eq!(d.error, Text::key("azdrive-devices-no-code"));
}

#[test]
fn a_computer_goes_only_after_a_second_press() {
    let mut d = dialog();
    d.done(DeviceDone::Listed(vec![listed(1, true), listed(2, false)]));
    assert!(d.on(DeviceEvent::RemoveNow).is_none(), "nobody was named");
    assert!(d.on(DeviceEvent::Remove(Leaving::One(listed(2, false)))).is_none());
    let Some(DeviceWork::TakeOut(whom)) = d.on(DeviceEvent::RemoveNow) else {
        panic!("the second press");
    };
    assert_eq!(whom, Whom::One(DeviceId::from_bytes([2; 32])));
    d.done(DeviceDone::Out(1, vec![listed(1, true)]));
    assert!(matches!(&d.shows, Shows::List(Some(left)) if left.len() == 1));
}

/// The removal did not go through: the question stays, and the reason stands below it.
#[test]
fn a_removal_that_failed_can_be_tried_again() {
    let mut d = dialog();
    d.on(DeviceEvent::Remove(Leaving::AllOthers));
    assert!(d.on(DeviceEvent::RemoveNow).is_some());
    d.done(DeviceDone::Failed(Text::key("azdrive-account-offline")));
    assert_eq!(d.error, Text::key("azdrive-account-offline"));
    assert!(matches!(d.on(DeviceEvent::RemoveNow), Some(DeviceWork::TakeOut(Whom::AllOthers))));
}

#[test]
fn the_line_is_for_the_screen_of_the_new_computer() {
    let mut d = dialog();
    d.done(DeviceDone::In(String::from("azlin://...&account=...")));
    assert!(matches!(&d.shows, Shows::Line(line) if line.contains("account")));
}

/// A code that the camera has read goes the same way as one that was pasted. When it is the code of a stranger, his computer has other words than the
/// one beside her, and nobody is in before she has said that they are the same.
#[test]
fn the_camera_is_on_while_the_code_is_asked_for_and_lets_nobody_in() {
    let mut d = dialog();
    d.done(DeviceDone::Listed(vec![listed(1, true)]));
    assert!(d.on(DeviceEvent::Camera).is_none());
    assert!(matches!(d.lens, Lens::Off), "the list needs no camera");
    d.on(DeviceEvent::Add);
    d.on(DeviceEvent::Camera);
    assert!(matches!(d.lens, Lens::On(_)));
    d.on(DeviceEvent::Back);
    assert!(matches!(d.lens, Lens::Off));

    d.done(DeviceDone::Listed(vec![listed(1, true)]));
    d.on(DeviceEvent::Add);
    d.on(DeviceEvent::Camera);
    let (code, words_of_the_stranger) = code_and_words();
    d.on(DeviceEvent::Typed(code));
    assert!(d.on(DeviceEvent::Compare).is_none(), "what the camera has read sends nothing");
    assert!(matches!(d.lens, Lens::Off));
    let Shows::Words { seen, .. } = &d.shows else {
        panic!("the words are shown: {:?}", d.error);
    };
    assert_eq!(words(seen.code()), words_of_the_stranger);
    assert_ne!(words_of_the_stranger, code_and_words().1);
}

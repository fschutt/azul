//! What the bar says of a space, and that each thing is told once.

use super::*;

fn key(saying: Option<&Saying>) -> Option<String> {
    saying.map(|saying| saying.text.keys()[0].to_string())
}

const LEFT: Standing = Standing {
    left: Some((Left::SetBack, 1_700_000_000)),
    alarm: None,
};

#[test]
fn a_space_that_is_well_says_nothing() {
    assert_eq!(saying(Standing::default(), None), None);
}

/// The person has read that the storage was set back. When that happens once more, she reads it again.
#[test]
fn what_is_over_is_said_until_it_was_read() {
    let said = saying(LEFT, None);
    assert_eq!(key(said.as_ref()).as_deref(), Some("azdrive-space-set-back"));
    assert_eq!(said.map(|said| said.helps), Some(Helps::Seen(1_700_000_000)));
    assert_eq!(saying(LEFT, Some(1_700_000_000)), None);
    assert!(saying(LEFT, Some(1_600_000_000)).is_some());
}

/// An alarm is not pressed away, and what is over does not hide it.
#[test]
fn an_alarm_stays_and_goes_first() {
    let both = Standing {
        alarm: Some(Alarm::Behind { shown: 7, named: 9 }),
        ..LEFT
    };
    let said = saying(both, Some(u64::MAX)).expect("the alarm");
    assert_eq!((key(Some(&said)).as_deref(), said.helps), (Some("azdrive-space-behind"), Helps::Nothing));
}

#[test]
fn only_a_lost_note_lets_the_person_begin_anew() {
    let helps = |alarm| saying(Standing { left: None, alarm: Some(alarm) }, None).map(|said| said.helps);
    assert_eq!(helps(Alarm::NoteLost), Some(Helps::BeginAnew));
    for other in [Alarm::UpdateNeeded, Alarm::MayNotWrite, Alarm::Behind { shown: 1, named: 2 }] {
        assert_eq!(helps(other), Some(Helps::Nothing), "{other:?}");
    }
}

/// She pressed the button herself, so nobody tells her afterwards.
#[test]
fn beginning_anew_is_no_news() {
    let anew = Standing {
        left: Some((Left::BeganAnew, 5)),
        alarm: None,
    };
    assert_eq!(saying(anew, None), None);
}

#[test]
fn a_notification_comes_once_for_each_thing() {
    let mut told = Told::default();
    let (update, behind) = (Text::key("azdrive-space-update"), Text::key("azdrive-space-behind"));
    assert!(!told.changes("space-1", None), "there was nothing before");
    assert!(told.changes("space-1", Some(&update)));
    assert!(!told.changes("space-1", Some(&update)));
    assert!(told.changes("space-1", Some(&behind)));
    assert!(told.changes("space-1", None));
    assert!(told.changes("space-1", Some(&update)), "it is back, so it is told again");
    assert!(told.changes("space-2", Some(&update)), "another drive has its own");
}

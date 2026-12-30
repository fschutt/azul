//! The answer to a copy that a callback asked for: one event for each, and the last copy counts.

use azul_core::{
    clipboard::{CopyAnswer, CopyRefusal},
    dom::DomNodeId,
    events::{EventProvider, EventType},
    task::{Instant, SystemTick},
};
use azul_css::AzString;

use super::{AppCopy, ClipboardManager, CopyReceipt};
use crate::managers::selection::ClipboardContent;

fn at(tick_counter: u64) -> Instant {
    Instant::Tick(SystemTick { tick_counter })
}

/// The kinds of the events that the next pass collects, which ends as a pass does.
fn pass(clipboard: &mut ClipboardManager) -> Vec<EventType> {
    let events = clipboard.get_pending_events(at(9));
    assert!(events.iter().all(|e| e.target == DomNodeId::ROOT));
    clipboard.clear_pending_event();
    events.iter().map(|e| e.event_type).collect()
}

#[test]
fn every_answer_is_one_event_and_stays_readable() {
    for answer in [
        CopyAnswer::Accepted,
        CopyAnswer::AcceptedUnmarked,
        CopyAnswer::Refused(CopyRefusal::Content),
        CopyAnswer::Refused(CopyRefusal::System),
        CopyAnswer::NotKnown,
    ] {
        let mut clipboard = ClipboardManager::new();
        assert_eq!(clipboard.copy_answer(), None);
        clipboard.copy_has(AppCopy::Answered(answer));
        assert!(
            clipboard.has_pending_copy(),
            "a pass has to come for the event"
        );
        assert_eq!(
            pass(&mut clipboard),
            [EventType::CopyAnswered],
            "{answer:?}"
        );
        assert_eq!(
            clipboard.copy_answer(),
            Some(answer),
            "the callback of the event reads it"
        );
        assert!(!clipboard.has_pending_copy());
        assert!(pass(&mut clipboard).is_empty(), "{answer:?} is told once");
    }
}

#[test]
fn a_copy_that_waits_raises_nothing_until_it_is_answered() {
    let mut clipboard = ClipboardManager::new();
    clipboard.copy_has(AppCopy::Waits {
        receipt: CopyReceipt(7),
        since: at(1),
    });
    assert_eq!(clipboard.waiting_copy(), Some((CopyReceipt(7), &at(1))));
    assert!(
        clipboard.has_pending_copy(),
        "somebody has to ask the system again"
    );
    assert_eq!(clipboard.copy_answer(), None);
    assert!(pass(&mut clipboard).is_empty());
    assert!(
        clipboard.waiting_copy().is_some(),
        "a pass without an answer does not end the wait"
    );

    clipboard.copy_has(AppCopy::Answered(CopyAnswer::Accepted));
    assert_eq!(clipboard.waiting_copy(), None);
    assert_eq!(pass(&mut clipboard), [EventType::CopyAnswered]);
}

/// A second copy while the first one waits. The app remembers what it copied last, so it must not hear the answer to the
/// first one.
#[test]
fn a_newer_copy_takes_the_place_of_one_that_waits() {
    let mut clipboard = ClipboardManager::new();
    clipboard.copy_has(AppCopy::Answered(CopyAnswer::Accepted));
    clipboard.copy_has(AppCopy::Waits {
        receipt: CopyReceipt(8),
        since: at(2),
    });
    assert_eq!(
        clipboard.copy_answer(),
        None,
        "the answer to the first copy is not the one to the second"
    );
    assert!(pass(&mut clipboard).is_empty());
    clipboard.copy_has(AppCopy::Answered(CopyAnswer::Refused(CopyRefusal::System)));
    assert_eq!(pass(&mut clipboard), [EventType::CopyAnswered]);
    assert_eq!(
        clipboard.copy_answer(),
        Some(CopyAnswer::Refused(CopyRefusal::System))
    );
}

/// The clipboard is cleared a minute after a password was copied. That is not a copy, and "Copied" must not come up for it.
#[test]
fn an_emptied_clipboard_is_answered_with_silence() {
    let mut clipboard = ClipboardManager::new();
    clipboard.copy_has(AppCopy::Answered(CopyAnswer::Accepted));
    let nothing = ClipboardContent {
        concealed: true,
        ..ClipboardContent::default()
    };
    clipboard.copy_has(AppCopy::of(
        &nothing,
        AppCopy::Answered(CopyAnswer::Accepted),
    ));
    assert!(!clipboard.has_pending_copy());
    assert!(pass(&mut clipboard).is_empty());
    assert_eq!(clipboard.copy_answer(), None);
}

#[test]
fn a_content_is_empty_only_when_no_part_of_it_holds_something() {
    assert!(ClipboardContent::default().is_empty());
    assert!(ClipboardContent {
        concealed: true,
        ..ClipboardContent::default()
    }
    .is_empty());
    let with = |part: fn(&mut ClipboardContent)| {
        let mut content = ClipboardContent::default();
        part(&mut content);
        content
    };
    for content in [
        with(|c| c.plain_text = "a".into()),
        with(|c| c.html = Some("<b>a</b>".into()).into()),
        with(|c| c.files = vec![AzString::from("/a")].into()),
        with(|c| c.image = Some(vec![1_u8].into()).into()),
        with(|c| c.link = Some("https://example.com".into()).into()),
    ] {
        assert!(!content.is_empty(), "{content:?}");
    }
}

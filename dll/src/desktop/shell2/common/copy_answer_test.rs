//! Every outcome of a transport has its own answer, and a system that never answers does not keep an app waiting.

use azul_core::{
    clipboard::{CopyAnswer, CopyRefusal},
    task::{Instant, SystemTick},
};
use azul_layout::managers::{
    clipboard::{AppCopy, CopyReceipt},
    selection::ClipboardContent,
};

use super::{at_once, later, LATE_ANSWER_MS};
use crate::desktop::shell2::common::clipboard::{ClipboardCopy, Published};

fn now() -> Instant {
    Instant::Tick(SystemTick { tick_counter: 3 })
}

#[test]
fn an_outcome_that_is_known_at_once_is_answered_at_once() {
    for (published, answer) in [
        (Published::Done, CopyAnswer::Accepted),
        (Published::Unmarked, CopyAnswer::AcceptedUnmarked),
        (Published::NotKnown, CopyAnswer::NotKnown),
        (
            Published::Refused,
            CopyAnswer::Refused(CopyRefusal::Content),
        ),
    ] {
        assert_eq!(
            at_once(published, CopyRefusal::Content, now()),
            AppCopy::Answered(answer)
        );
    }
    assert_eq!(
        at_once(
            Published::NotYet(CopyReceipt(5)),
            CopyRefusal::System,
            now()
        ),
        AppCopy::Waits {
            receipt: CopyReceipt(5),
            since: now()
        }
    );
}

#[test]
fn a_late_answer_is_waited_for_and_not_for_ever() {
    let silent = Published::NotYet(CopyReceipt(5));
    assert_eq!(later(silent, 0), None);
    assert_eq!(later(silent, LATE_ANSWER_MS - 1), None);
    assert_eq!(later(silent, LATE_ANSWER_MS), Some(CopyAnswer::NotKnown));

    assert_eq!(later(Published::Done, 0), Some(CopyAnswer::Accepted));
    assert_eq!(
        later(Published::Unmarked, 0),
        Some(CopyAnswer::AcceptedUnmarked)
    );
    assert_eq!(later(Published::NotKnown, 0), Some(CopyAnswer::NotKnown));
    assert_eq!(
        later(Published::Refused, LATE_ANSWER_MS),
        Some(CopyAnswer::Refused(CopyRefusal::System))
    );
}

/// A cut deletes its text also while the system has not answered: with "no" there would be no cut at all on Wayland.
#[test]
fn a_cut_does_not_wait_for_a_late_answer() {
    assert!(Published::NotYet(CopyReceipt(1)).lets_a_cut_delete());
    assert!(!Published::Refused.lets_a_cut_delete());
}

/// Nothing at all is a copy that empties the clipboard, and it can be written.
#[test]
fn an_empty_content_is_still_a_copy_for_the_system() {
    assert!(ClipboardCopy::of(&ClipboardContent::default()).is_some());
}

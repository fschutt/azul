//! "Copied" is said for a copy that is on the clipboard, and for no other.

use azul::dom::{CopyAnswer, CopyRefusal};

use super::{trouble, Copying};

const ANSWERS: [CopyAnswer; 5] = [
    CopyAnswer::Accepted,
    CopyAnswer::AcceptedUnmarked,
    CopyAnswer::Refused(CopyRefusal::Content),
    CopyAnswer::Refused(CopyRefusal::System),
    CopyAnswer::NotKnown,
];

/// The words of an app are said after "accepted" only. Every other answer has words of its own, in both languages.
#[test]
fn only_an_accepted_copy_is_called_copied() {
    assert_eq!(trouble(CopyAnswer::Accepted), None);
    let mut keys: Vec<&str> = ANSWERS.iter().filter_map(|answer| trouble(*answer)).collect();
    assert_eq!(keys.len(), ANSWERS.len() - 1);
    for key in &keys {
        for resource in [include_str!("../resources/en.ftl"), include_str!("../resources/de.ftl")] {
            assert!(resource.lines().any(|line| line.starts_with(&format!("{key} = "))), "{key}");
        }
    }
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), ANSWERS.len() - 1, "no two answers read alike");
}

#[test]
fn what_an_app_kept_comes_back_once_with_the_answer() {
    for answer in ANSWERS {
        let mut copying = Copying::default();
        copying.asked("the recovery code");
        let heard = copying.answered(answer).expect("the app waits for it");
        assert_eq!((heard.kept, heard.answer), ("the recovery code", answer));
        assert_eq!(copying.answered(answer), None, "said once");
    }
}

/// A list of the engine copied its rows: the window hears of that too, and the app has nothing to say about it.
#[test]
fn a_copy_that_the_app_did_not_ask_for_says_nothing() {
    assert_eq!(Copying::<String>::default().answered(CopyAnswer::Accepted), None);
}

#[test]
fn the_newer_copy_is_the_one_that_is_answered() {
    let mut copying = Copying::default();
    copying.asked("first");
    copying.asked("second");
    assert_eq!(copying.answered(CopyAnswer::Accepted).map(|heard| heard.kept), Some("second"));
    assert_eq!(copying.answered(CopyAnswer::Accepted), None);
}

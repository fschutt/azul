//! What a message window keeps: what is typed is saved, sent or asked about, never lost.

use super::{tests::compose, *};

#[test]
fn a_close_while_the_draft_is_saved_waits_and_what_is_typed_meanwhile_is_asked_about() {
    let mut c = compose();
    c.status = ComposeStatus::Saving;
    assert!(c.close_waits(), "a save that fails needs a window to say so");
    assert!(!c.close_asks());
    c.edited = true;
    assert!(!c.close_waits());
    assert!(c.close_asks(), "typed after Save: not in the draft");
    c.close_after_save = true;
    assert!(!c.closes_for_quit(true), "it closes once it is saved");
}

#[test]
fn a_new_message_starts_in_to_and_an_answer_in_its_text() {
    let mut c = compose();
    assert!(!c.starts_at_to(), "a reply");
    c.kind = ComposeKind::New;
    assert!(!c.starts_at_to(), "a link that names the recipient");
    c.to.clear();
    assert!(c.starts_at_to());
    c.kind = ComposeKind::Forward;
    assert!(c.starts_at_to());
}

#[test]
fn a_draft_open_in_one_window_is_not_opened_in_a_second() {
    let mut c = compose();
    let open = |c: Compose, account: &str, uid| is_being_written(&[c], account, uid);
    assert!(!open(compose(), "ada", None), "never saved");
    c.draft_uid = Some(7);
    assert!(open(c, "ada", Some(7)));
    let mut other = compose();
    other.draft_uid = Some(7);
    assert!(!open(other, "ben", Some(7)), "another account's draft");
}

#[test]
fn the_copy_for_a_crash_is_written_when_something_changed_since_the_last_one() {
    let mut c = compose();
    assert!(c.unkept().is_none(), "untouched");
    c.edited = true;
    c.to_typed = String::from("cleo@exam");
    let first = c.unkept();
    assert!(first.as_ref().is_some_and(|(fields, _)| fields.to.contains("cleo@exam")), "typed, no token yet");
    c.recovered = first;
    assert!(c.unkept().is_none(), "nothing new");
    c.subject.push_str(" plan");
    assert!(c.unkept().is_some());
    c.status = ComposeStatus::Queued(String::from("no route"));
    assert!(c.unkept().is_none(), "the Outbox has it");
}

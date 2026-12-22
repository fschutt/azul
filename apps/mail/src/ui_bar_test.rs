//! What the bar shows of a search and where its step buttons go.

use super::*;

#[test]
fn a_search_shows_its_matches_and_the_one_at_hand() {
    assert_eq!(status_of(12, true, 3), SearchStatus { total: 12, current: 3 });
    assert_eq!(status_of(12, true, 0), SearchStatus { total: 12, current: 1 }, "the first one is at hand");
    assert_eq!(status_of(12, true, 99), SearchStatus { total: 12, current: 12 }, "never past the last");
}

#[test]
fn no_search_or_no_match_shows_nothing() {
    assert_eq!(status_of(12, false, 3), SearchStatus::default());
    assert_eq!(status_of(0, true, 1), SearchStatus::default());
}

#[test]
fn the_next_match_goes_round_at_the_end() {
    assert_eq!(step_to(1, 3, true), 2);
    assert_eq!(step_to(2, 3, true), 3);
    assert_eq!(step_to(3, 3, true), 1);
    assert_eq!(step_to(0, 3, true), 1, "before the first step the first is next");
}

#[test]
fn the_previous_match_goes_round_at_the_start() {
    assert_eq!(step_to(3, 3, false), 2);
    assert_eq!(step_to(2, 3, false), 1);
    assert_eq!(step_to(1, 3, false), 3);
    assert_eq!(step_to(0, 3, false), 3);
}

#[test]
fn with_no_match_there_is_no_step() {
    assert_eq!(step_to(0, 0, true), 0);
    assert_eq!(step_to(0, 0, false), 0);
    assert_eq!(step_to(1, 1, true), 1);
    assert_eq!(step_to(1, 1, false), 1);
}

#[test]
fn reply_reply_all_and_forward_answer_a_message() {
    use crate::ui_main::Action;
    for action in [Action::Reply, Action::ReplyAll, Action::Forward] {
        assert!(answers_a_message(action), "{action:?} answers a message");
    }
    for action in [Action::NewMail, Action::Archive, Action::Junk, Action::Delete, Action::SendReceive] {
        assert!(!answers_a_message(action), "{action:?} needs no open message");
    }
}

#[test]
fn no_command_reaches_a_message_that_is_open_under_the_contacts() {
    use crate::ui_main::Action;
    let contacts = crate::ui_contacts::MODULE;
    for action in [Action::Reply, Action::Delete, Action::Archive, Action::Junk, Action::Move, Action::ToggleFlag] {
        assert!(blocked(contacts, true, action).is_some(), "{action:?} in the contacts");
        assert_eq!(blocked(0, true, action), None, "{action:?} in the mail, with a message open");
    }
    for action in [Action::NewMail, Action::SendReceive, Action::AddressBook, Action::OpenFile] {
        assert_eq!(blocked(contacts, false, action), None, "{action:?} needs no message");
    }
    assert!(blocked(0, false, Action::Reply).is_some());
    assert_eq!(blocked(0, false, Action::Delete), None, "the list's selection is enough");
}

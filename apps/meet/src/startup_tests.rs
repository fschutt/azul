//! The window opens at once: the meetings service is asked after it is up, not before, and the
//! start screen says nothing about the service until its first answer.

use super::*;

const WORKER: &str = "http://127.0.0.1:8790";

fn starting() -> MeetState {
    let _words = crate::l10n::in_english();
    let mut s = MeetState::new("Ada", make_kit());
    s.room = Some(room_at_start(WORKER.to_string(), rooms::Relay::Default, "--worker"));
    s
}

#[test]
fn the_meetings_service_is_asked_as_soon_as_the_window_is_up() {
    let _words = crate::l10n::in_english();
    let mut s = starting();
    assert!(server_retry(&mut s).is_some(), "the first check goes out at once, not after a retry period");
}

#[test]
fn the_start_screen_says_nothing_about_the_service_while_it_is_first_asked() {
    let _words = crate::l10n::in_english();
    let s = starting();
    let lobby = snapshot(&s).lobby.expect("the start screen");
    assert_eq!(ui::server_problem(&lobby), None, "no 'does not answer' before it was asked");
}

#[test]
fn without_a_meetings_service_the_start_screen_says_so_at_once() {
    let _words = crate::l10n::in_english();
    let mut s = MeetState::new("Ada", make_kit());
    s.room = Some(room_at_start(String::new(), rooms::Relay::Default, ""));
    assert!(server_retry(&mut s).is_none(), "nothing to ask");
    let lobby = snapshot(&s).lobby.expect("the start screen");
    assert_eq!(ui::server_problem(&lobby).as_deref(), Some("No meeting server is set."));
}

#[test]
fn an_emptied_field_takes_the_service_out_for_good() {
    let _words = crate::l10n::in_english();
    let mut s = starting();
    assert!(without_server(&mut s));
    assert!(server_retry(&mut s).is_none(), "nothing is asked any more");
    assert!(service_out(&s), "the rooms of before ask theirs no more either");
    let lobby = snapshot(&s).lobby.expect("the start screen");
    assert_eq!(ui::server_problem(&lobby).as_deref(), Some("No meeting server is set."));
    let saved = kit_prefs(&s.kit).server;
    assert_eq!(rooms::server_prefill(saved.as_deref(), Some("https://meet.azlin.io"), "").1, rooms::ServerSource::Unset, "{saved:?}");
    assert!(!without_server(&mut s), "nothing left to take out");
}

/// The list that tells which part of a domain somebody registered, and the pictures of the letters, were made by others.
#[test]
fn the_about_names_the_lists_of_others_and_their_licences() {
    let kit_ref = make_kit();
    let mut kit = kit_ref.clone();
    let credits = kit.downcast_ref::<kit::Kit>().map(|k| k.data_credits.clone()).expect("the kit");
    assert_eq!(credits.iter().map(|(_, license)| license.as_str()).collect::<Vec<_>>(), ["MPL-2.0", "Unicode-3.0"]);
}

use azlin_dav::{
    client::DavError,
    discover::{DiscoverError, Found},
    http::NetError,
    round::{Problem, Round},
};

use super::{Form, Model, NewPassword, Status, Trouble, AFTER_CHANGE_SECS, EVERY_SECS};

fn failed(problem: Problem) -> Round {
    Round { problem: Some(problem), ..Round::default() }
}

#[test]
fn a_yes_goes_into_the_next_search_and_a_new_address_takes_it_back() {
    let mut form = Form { address: "ann@example.org".into(), ..Form::default() };
    form.begins(7);
    form.searched(7, Err(DiscoverError::OtherHost("dav.hoster.example".into())));
    assert_eq!(form.trouble, Some(Trouble::OtherHost("dav.hoster.example".into())));
    assert!(form.say_yes());
    assert_eq!(form.question().approved, vec!["dav.hoster.example"]);
    form.begins(7);
    form.searched(7, Err(DiscoverError::Dav(DavError::Net(NetError::OldEncryption("dav.hoster.example".into())))));
    assert!(form.say_yes());
    assert_eq!(form.older_encryption, vec!["dav.hoster.example"]);
    form.begins(7);
    form.searched(7, Err(DiscoverError::Dav(DavError::Login)));
    assert!(!form.say_yes(), "a wrong password is no question");
    assert_eq!(form.trouble, Some(Trouble::Login));
    form.typed();
    assert!(form.question().approved.is_empty() && form.older_encryption.is_empty() && form.trouble.is_none());
}

#[test]
fn a_password_is_in_no_debug_text() {
    let form = Form { password: "s3cret".into(), ..Form::default() };
    let new = NewPassword { account: "a".into(), text: "s3cret".into() };
    assert!(!format!("{form:?} {new:?}").contains("s3cret"));
}

#[test]
fn a_failure_waits_longer_each_time_and_a_wrong_password_waits_for_the_person() {
    let mut status = Status::default();
    status.ended(&Round::default(), 1_000);
    assert_eq!((status.next, status.failures), (Some(1_000 + EVERY_SECS), 0));
    status.ended(&failed(Problem::Offline), 2_000);
    assert_eq!(status.next, Some(2_060));
    status.ended(&failed(Problem::Offline), 3_000);
    assert_eq!((status.next, status.failures), (Some(3_120), 2));
    status.changed_here(3_001);
    assert_eq!(status.next, Some(3_120), "a change does not knock at a server that is away");
    status.ended(&failed(Problem::Login), 4_000);
    assert_eq!(status.next, None);
    assert!(!status.due(u64::MAX));
}

#[test]
fn a_change_is_sent_soon() {
    let mut status = Status::default();
    status.changed_here(500);
    assert!(!status.due(500) && status.due(500 + AFTER_CHANGE_SECS));
    status.running = true;
    assert!(!status.due(9_999));
}

#[test]
fn what_is_shared_is_not_ticked() {
    use azlin_dav::client::{About, Kind};
    let mut form = Form::default();
    let shared = About { shared: true, ..About::default() };
    form.begins(7);
    form.searched(7, Ok(Found { collections: vec![(Kind::Contacts, About::default()), (Kind::Contacts, shared)], ..Found::default() }));
    assert_eq!(form.found.unwrap().1, vec![true, false]);
    assert!(!form.busy);
}

/// The search looks for what was there when it began. What it finds is not kept under another address or password.
#[test]
fn an_answer_for_other_words_is_no_answer() {
    let mut form = Form { address: "ann@example.org".into(), password: "one".into(), ..Form::default() };
    form.begins(1);
    form.password = "two".into();
    form.typed();
    assert!(!form.busy, "the person can go on at once");
    form.searched(1, Ok(Found::default()));
    assert!(form.found.is_none() && form.trouble.is_none(), "{form:?}");
    form.begins(2);
    form.searched(1, Err(DiscoverError::Nothing));
    assert!(form.busy && form.trouble.is_none(), "the late answer does not end the search that runs");
    form.searched(2, Ok(Found::default()));
    assert!(form.found.is_some());
}

/// A sync that goes by itself does not ask the system for the password; the one for a change of the person may, once.
#[test]
fn the_sync_for_a_change_is_the_persons() {
    let mut status = Status::default();
    assert!(!status.begins());
    status.ended(&Round::default(), 1_000);
    status.changed_here(1_001);
    assert!(status.begins() && status.running);
    status.ended(&Round::default(), 1_010);
    assert!(!status.begins());
}

/// After the start nothing asks for the password by itself, and the page says that the account waits.
#[test]
fn an_account_waits_for_the_person_after_the_start() {
    let account = serde_json::from_str(r#"{"format":"azlin.dav.account","version":1,"id":"a","name":"ann","user":"ann","hosts":[],"collections":[]}"#).unwrap();
    let mut model = Model::default();
    model.read(vec![account]);
    model.pause();
    assert!(model.status("a").paused && model.due(u64::MAX).is_empty());
    model.status("a").changed_here(5);
    assert_eq!(model.due(5 + AFTER_CHANGE_SECS), ["a"]);
    assert!(model.status("a").begins() && !model.status("a").paused);
}

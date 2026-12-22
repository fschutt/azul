//! Who drives a screen.

use super::*;

const MAIN: ScreenId = ScreenId::MAIN;
const SECOND: ScreenId = ScreenId(1);
const MINE: TrustGroup = TrustGroup::MyDevices;
const PERSON: TrustGroup = TrustGroup::Collaborator;

#[test]
fn nobody_drives_a_screen_without_a_claim() {
    let mut c = Claims::default();
    assert!(!c.may_drive(MAIN, "a"));
    assert_eq!(c.claim(MAIN, "a", MINE), Claim::Granted { from: None, waited: None });
    assert!(c.may_drive(MAIN, "a") && !c.may_drive(SECOND, "a") && !c.may_drive(MAIN, "b"));
}

#[test]
fn a_person_gets_a_screen_after_a_yes_and_not_after_a_no() {
    let mut c = Claims::default();
    assert_eq!(c.claim(MAIN, "anna", PERSON), Claim::Asked);
    assert!(!c.may_drive(MAIN, "anna"), "asking is not having");
    assert_eq!(c.claim(MAIN, "anna", PERSON), Claim::Asked, "asked twice is one question");
    assert_eq!(c.claim(SECOND, "ben", PERSON), Claim::Busy, "one question at a time");
    assert_eq!(c.answer(false), Some((MAIN, "anna".to_string())));
    assert!(!c.may_drive(MAIN, "anna"));
    assert_eq!(c.answer(true), None, "nothing is asked any more");
    c.claim(MAIN, "anna", PERSON);
    c.answer(true);
    assert!(c.may_drive(MAIN, "anna"));
}

#[test]
fn an_own_computer_takes_over_and_a_person_does_not() {
    let mut c = Claims::default();
    c.claim(MAIN, "mac", MINE);
    assert_eq!(c.claim(MAIN, "anna", PERSON), Claim::Busy);
    assert_eq!(c.claim(MAIN, "linux", MINE), Claim::Granted { from: Some("mac".to_string()), waited: None });
    assert!(!c.may_drive(MAIN, "mac"));
    // an own computer that comes while a person is being asked about answers the question
    let mut c = Claims::default();
    c.claim(MAIN, "anna", PERSON);
    assert_eq!(c.claim(MAIN, "linux", MINE), Claim::Granted { from: None, waited: Some("anna".to_string()) }, "and she is told");
    assert_eq!(c.question(), None);
}

#[test]
fn what_is_taken_back_let_go_of_or_lost_is_free() {
    let mut c = Claims::default();
    c.claim(MAIN, "a", MINE);
    c.claim(SECOND, "a", MINE);
    assert!(!c.release(MAIN, "b"), "only the one who has it lets go of it");
    assert!(c.release(MAIN, "a"));
    assert_eq!(c.take_back(SECOND), Some("a".to_string()));
    assert_eq!(c.take_back(SECOND), None);
    c.claim(MAIN, "a", MINE);
    c.claim(SECOND, "anna", PERSON);
    assert_eq!(c.gone("a"), vec![MAIN]);
    assert!(c.question().is_some());
    assert!(c.gone("anna").is_empty());
    assert_eq!(c.question(), None, "the one who asked is gone");
    c.claim(SECOND, "a", MINE);
    c.keep_only(&[MAIN]);
    assert_eq!(c.holder(SECOND), None, "a screen that is closed is held by nobody");
}

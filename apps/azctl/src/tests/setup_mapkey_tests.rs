//! The cluster-map key's screen without a window: where the key stands from this computer's
//! generation and the database's.

use super::*;
use crate::setup::StepState;

#[test]
fn the_key_is_done_when_this_computer_holds_the_newest_generation() {
    let _words = crate::l10n::in_english();
    assert_eq!(key_status(Some(2), Some(2), None, true).state, StepState::Done);
    assert_eq!(key_status(Some(1), Some(2), None, true).state, StepState::ToDo, "another computer replaced it");
    let elsewhere = key_status(None, Some(0), None, true);
    assert_eq!(elsewhere.state, StepState::ToDo);
    assert!(elsewhere.detail.contains('0'), "{}", elsewhere.detail);
    assert_eq!(key_status(None, None, None, true).state, StepState::ToDo);
    assert_eq!(key_status(Some(0), None, None, true).state, StepState::ToDo, "its public half is not in the database");
    assert_eq!(key_status(None, None, None, false).state, StepState::Waits, "the database comes first");
}

#[test]
fn making_and_replacing_the_key_are_planned() {
    let make = SetupCall::MapKeyInit { dry_run: true };
    assert_eq!(crate::setup::change_args(&make), ["setup", "map-key-init"]);
    let replace = SetupCall::MapKeyRotate { cluster: "eu1".to_string(), dry_run: false };
    let words = replace.args();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    assert_eq!(SetupCall::of_args(&words[1..]), Some(replace));
}

/// K3-5: this computer's key ahead of the database (a rotation whose publish did not happen, or
/// a database restored to an older generation) is no done key: the servers trust only what the
/// database vouches for.
#[test]
fn k3_5_a_key_the_database_does_not_vouch_for_is_not_done() {
    let _words = crate::l10n::in_english();
    let ahead = key_status(Some(3), Some(2), None, true);
    assert_eq!(ahead.state, StepState::ToDo, "{}", ahead.detail);
    assert!(ahead.detail.contains("does not know"), "{}", ahead.detail);
    assert_eq!(key_status(Some(2), Some(2), None, true).state, StepState::Done);
}

/// TESTREVIEW27 (setup_mapkey_tests.rs:34): `key_status` compared generations only, so this
/// computer's key at the database's generation but with another public half showed Done.
#[test]
fn a_key_of_the_databases_generation_with_another_public_half_is_not_done() {
    let _words = crate::l10n::in_english();
    let other = key_status(Some(2), Some(2), Some(false), true);
    assert_eq!(other.state, StepState::ToDo, "{}", other.detail);
    assert!(other.detail.contains("does not know"), "{}", other.detail);
    assert_eq!(key_status(Some(2), Some(2), Some(true), true).state, StepState::Done);
    assert_eq!(key_status(Some(2), Some(2), None, true).state, StepState::Done, "not compared");
}

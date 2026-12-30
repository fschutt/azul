//! The cluster-map key's screen without a window: where the key stands from this computer's
//! generation and the database's.

use super::*;
use crate::model::{Document, Head};
use crate::setup::kit_sheet::tests::{printed, PRINTED};
use crate::setup::{is_secret_key, vars_for, SetupForms, StepState};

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
    let replace = SetupCall::MapKeyRotate { dry_run: false };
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

#[test]
fn what_is_offered_follows_from_where_the_key_is() {
    for (here, db, offered) in [
        (None, None, Offer::Found),
        (Some(0), None, Offer::Tell),
        (None, Some(3), Offer::TakeOver),
        (Some(3), Some(3), Offer::Replace),
        (Some(2), Some(3), Offer::Replace),
    ] {
        assert_eq!(offer(here, db, true), offered, "{here:?} {db:?}");
        // a database that does not answer has not said that there is no key
        assert_eq!(offer(here, db, false), Offer::Wait, "{here:?} {db:?}");
    }
}

#[test]
fn a_sheet_is_asked_for_with_a_login_or_with_the_word_that_there_is_no_copy() {
    let _words = crate::l10n::in_english();
    let asked = kit_asked("", COPY_YES, (" reader ", "a pass word"), None).unwrap();
    assert_eq!(asked.call, SetupCall::KitMake { cluster: "eu1".to_string(), copy_user: "reader".to_string() });
    assert_eq!(asked.secret, r#"{"password":"a pass word","sheet":null}"#);
    assert!(!format!("{asked:?}").contains("a pass word"));
    assert!(!asked.call.args().iter().any(|word| word.contains("a pass word")));

    for login in [("", ""), ("reader", ""), ("  ", "a pass word")] {
        let why = kit_asked("eu1", COPY_YES, login, None).unwrap_err();
        assert_eq!(why, t("azctl-setup-kit-login-needed"), "{login:?}");
    }
    // a login that was typed before the person chose "none" goes nowhere
    let none = kit_asked("eu2", COPY_NO, ("reader", "a pass word"), None).unwrap();
    assert_eq!(none.call, SetupCall::KitMake { cluster: "eu2".to_string(), copy_user: String::new() });
    assert!(!none.secret.contains("a pass word"));
}

/// The sheet of a cluster that exists is read before the run takes the text out of the field.
#[test]
fn a_typing_error_in_the_old_sheet_is_told_at_once() {
    let _words = crate::l10n::in_english();
    let asked = |sheet: &str| kit_asked("eu1", COPY_NO, ("", ""), Some(sheet));
    assert_eq!(asked(" \n").unwrap_err(), t("azctl-setup-kit-sheet-needed"));
    let why = asked(&PRINTED.replace("made: 2026-12-30", "made: 2026-12-31")).unwrap_err();
    assert!(why.contains("`made`"), "{why}");
    let right: serde_json::Value = serde_json::from_str(&asked(PRINTED).unwrap().secret).unwrap();
    assert_eq!(right["sheet"], PRINTED);
}

#[test]
fn the_call_for_a_sheet_reads_back_from_its_words() {
    for copy_user in ["reader", ""] {
        let call = SetupCall::KitMake { cluster: "eu1".to_string(), copy_user: copy_user.to_string() };
        let words = call.args();
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        assert_eq!(words[..2], ["setup", "kit-make"]);
        assert_eq!(SetupCall::of_args(&words[1..]), Some(call.clone()), "{words:?}");
        assert_eq!(call.command(), KIT_MAKE);
    }
    assert_eq!(SetupCall::of_args(&["kit-make"]), None, "a sheet names its cluster");
}

/// The new root key is in the answer only: the screen's step takes it, and the document that goes on to the outcome has the name of the
/// cluster.
#[test]
fn the_sheet_goes_into_the_step_and_into_no_log() {
    let _words = crate::l10n::in_english();
    let mut s = crate::tests::windowless();
    for (key, text) in [(COPY_PASSWORD, "a pass word"), (SHEET, PRINTED), (KIT_ASKED, "{}"), (COPY_USER, "reader")] {
        s.setup.forms.set(key, text);
    }
    let mut parsed = Parsed::Doc(Document {
        head: Head::default(),
        body: Body::Setup(Box::new(SetupBody::Kit(printed()))),
        findings: false,
    });
    let root = PRINTED.lines().find(|line| line.starts_with("root: ")).unwrap().to_string();
    let root = &root["root: ".len()..];
    take_sheet(&mut s, &mut parsed);
    let Parsed::Doc(Document { body: Body::Action(told), .. }) = &parsed else {
        panic!("{parsed:?}");
    };
    assert!(told.done);
    assert!(told.summary.contains("eu1"), "{}", told.summary);
    assert_eq!(s.setup.kit, Some(KitStep { sheet: printed(), kept: Kept::No }));
    assert!(!format!("{parsed:?} {:?}", s.setup).contains(root), "a key is in a log");
    for key in [COPY_PASSWORD, SHEET, KIT_ASKED] {
        assert_eq!(s.setup.forms.get(key), "", "{key}");
    }
    assert_eq!(s.setup.forms.get(COPY_USER), "reader", "a name is no secret");
}

/// The sheet stays until the first key is made with it: a run that failed can be started again.
#[test]
fn the_sheet_is_forgotten_with_the_first_key() {
    let mut s = crate::tests::windowless();
    let step = KitStep { sheet: printed(), kept: Kept::OnPaper };
    s.setup.kit = Some(step.clone());
    ran(&mut s, KEY_INIT, false);
    ran(&mut s, "setup secrets-set", true);
    assert_eq!(s.setup.kit, Some(step));
    ran(&mut s, KEY_INIT, true);
    assert_eq!(s.setup.kit, None);
}

#[test]
fn the_fields_with_a_key_or_a_password_are_hidden() {
    for key in [COPY_PASSWORD, SHEET, KIT_ASKED] {
        assert!(is_secret_key(key), "{key}");
    }
    assert!(!is_secret_key(COPY_USER));
    let mut forms = SetupForms::default();
    forms.set(SHEET, PRINTED);
    for label in [KEY_INIT, "setup map-key-rotate"] {
        assert_eq!(vars_for(&forms, label), [(azctl::api::SECRET_VAR.to_string(), PRINTED.trim().to_string())]);
    }
    assert!(vars_for(&forms, KIT_MAKE).is_empty());
}

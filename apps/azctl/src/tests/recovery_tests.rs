//! The recovery key of a new secrets identity: shown once in a step of its own, never in a
//! document, the progress panel or a log.

use super::*;
use crate::model::{Body, Parsed};
use crate::runner::{Answer, Call};

const KEY: &str = "AGE-SECRET-KEY-1QQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQ";

fn answer(recovery: bool) -> Answer {
    Answer::SecretsInit(azctl::api::SecretsInit {
        public_key: "age1recipient".to_string(),
        repo: "/home/op/.config/azlin/secrets".to_string(),
        recovery: recovery.then(|| azctl::api::RecoveryKey::new(KEY)),
    })
}

fn words(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn the_confirmed_secrets_init_is_a_typed_call_and_its_plan_stays_a_command_line() {
    assert_eq!(
        Call::of_args(&words(&["secrets", "init", "--local", "--yes"])),
        Some(Call::SecretsInit { local: true })
    );
    assert_eq!(Call::of_args(&words(&["secrets", "init", "--local", "--dry-run"])), None);
    assert_eq!(
        Call::SecretsInit { local: true }.args(),
        words(&["secrets", "init", "--local", "--yes"])
    );
    assert_eq!(Call::SecretsInit { local: false }.command(), "secrets init");
}

#[test]
fn a_new_identity_opens_the_step_and_its_document_holds_no_key() {
    let _words = crate::l10n::in_english();
    let step = RecoveryStep::of_answer(Some(&Ok(answer(true)))).expect("a step for a new key");
    assert_eq!(step.key.expose(), KEY);
    assert_eq!(step.public_key, "age1recipient");
    assert!(!step.stored);
    let parsed = crate::model::of_answer(Ok(answer(true)), Some("trial"), "secrets init");
    let Parsed::Doc(d) = &parsed else {
        panic!("{parsed:?}")
    };
    assert!(matches!(d.body, Body::Action(_)));
    assert!(!format!("{parsed:?}").contains("AGE-SECRET-KEY"), "the document shows the key");
}

#[test]
fn an_identity_that_was_there_already_opens_no_step() {
    assert!(RecoveryStep::of_answer(Some(&Ok(answer(false)))).is_none());
    assert!(RecoveryStep::of_answer(None).is_none());
}

#[test]
fn a_document_of_the_cli_gives_its_key_to_the_step_and_keeps_none() {
    let text = format!(
        r#"{{"contract":1,"command":"secrets init","env":"trial","at":1,"action":"secrets init","dry_run":false,"summary":"secrets repo at /x (recipient age1recipient)","steps":[],"warnings":[],"costs_money":false,"destructive":false,"done":true,"details":{{}},"result":{{"public_key":"age1recipient","repo":"/x","recovery_key":"{KEY}"}}}}"#
    );
    let mut parsed = crate::model::parse(&text, Some(0));
    let step = RecoveryStep::take_from(&mut parsed).expect("the document's key");
    assert_eq!(step.key.expose(), KEY);
    assert_eq!(step.public_key, "age1recipient");
    assert!(!format!("{parsed:?}").contains("AGE-SECRET-KEY"), "the key stayed in the document");
}

#[test]
fn the_step_closes_only_once_the_key_is_stored_and_its_file_is_an_age_identity() {
    let mut step = RecoveryStep::of_answer(Some(&Ok(answer(true)))).unwrap();
    assert!(!step.can_close());
    step.stored = true;
    assert!(step.can_close());
    let file = step.file_text();
    assert!(file.lines().any(|l| l == KEY), "the key on a line of its own: {file}");
    assert!(
        file.lines().filter(|l| *l != KEY).all(|l| l.starts_with('#')),
        "every other line a comment, as age reads identity files: {file}"
    );
    assert!(file.contains("age1recipient"));
    assert!(!format!("{step:?}").contains("AGE-SECRET-KEY"), "Debug shows the key");
}

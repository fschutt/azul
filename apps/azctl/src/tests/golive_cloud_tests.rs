//! Cloud services: the step's status from the Workers' state, the build's words, the address
//! typed.

use super::*;
use crate::golive::StepState;
use azctl::api::WorkerSecret;

fn worker(w: Worker, deployed: bool, stored_unsent: bool) -> WorkerState {
    WorkerState {
        worker: Some(w),
        script: format!("azlin-{}", w.name()),
        deployed: Some(deployed),
        secrets: vec![WorkerSecret {
            key: "control_url".into(),
            var: "CONTROL_URL".into(),
            stored: true,
            at_cloudflare: Some(!stored_unsent),
        }],
        ..WorkerState::default()
    }
}

#[test]
fn the_cloud_services_are_done_when_both_run_with_every_secret_sent() {
    let _words = crate::l10n::in_english();
    assert_eq!(status(None).state, StepState::Unknown);
    let local = WorkersDoc {
        local: true,
        ..WorkersDoc::default()
    };
    assert_eq!(status(Some(&local)).state, StepState::NotNeeded);
    let no_cf = WorkersDoc::default();
    assert_eq!(status(Some(&no_cf)).state, StepState::ToDo);
    let mut d = WorkersDoc {
        env: "trial".into(),
        cloudflare: true,
        workers: vec![worker(Worker::TokenServer, true, false), worker(Worker::Watcher, false, false)],
        ..WorkersDoc::default()
    };
    let st = status(Some(&d));
    assert_eq!(st.state, StepState::ToDo);
    assert!(!st.detail.starts_with("azctl-"), "{}", st.detail);
    d.workers[1] = worker(Worker::Watcher, true, true);
    assert_eq!(status(Some(&d)).state, StepState::ToDo, "a stored secret Cloudflare lacks");
    d.workers[1] = worker(Worker::Watcher, true, false);
    assert_eq!(status(Some(&d)).state, StepState::Done);
}

#[test]
fn the_build_says_whether_the_deployed_one_is_this_computers() {
    let _words = crate::l10n::in_english();
    let mut w = WorkerState::default();
    let none = build_words(&w);
    w.local_build = Some("abc".into());
    let only_here = build_words(&w);
    w.deployed_build = Some("abc".into());
    let same = build_words(&w);
    w.deployed_build = Some("old".into());
    let other = build_words(&w);
    for words in [&none, &only_here, &same, &other] {
        assert!(!words.starts_with("azctl-"), "{words}");
    }
    assert!(same.contains("abc"));
    assert!(other.contains("old") && other.contains("abc"));
    assert_ne!(same, other);
}

#[test]
fn a_workers_address_is_a_dns_name_or_blank_for_its_default() {
    let _words = crate::l10n::in_english();
    assert_eq!(domain_input(""), Ok(String::new()));
    assert_eq!(domain_input("Token.Example.org."), Ok("token.example.org".to_string()));
    assert!(domain_input("https://token.example.org").is_err());
}

/// A1-3: one Save of the Cloudflare form is ONE run for the fields typed (three runs read the
/// same encrypted file at once and the last to replace it kept only its own key); a field is
/// named for the run only when it holds text, the values never travel in the run's words, and
/// the fields it took are the ones to empty once the run reported.
#[test]
fn a1_3_the_cloudflare_save_makes_one_object_of_the_filled_fields() {
    let mut st = golive::State::default();
    st.set(GField::CfToken, "  tok  ");
    st.set(GField::CfZone, "z1");
    let (object, fields) = golive::secrets_object(&st, &CF_KEYS);
    assert_eq!(object.len(), 2, "{object:?}");
    assert_eq!(object[CF_TOKEN_KEY], "tok", "trimmed");
    assert_eq!(object[CF_ZONE_KEY], "z1");
    assert!(!object.contains_key(CF_ACCOUNT_KEY), "an empty field is not sent");
    assert_eq!(fields, vec![GField::CfToken, GField::CfZone]);
    st.set(GField::CfAccount, "acc");
    let (all, all_fields) = golive::secrets_object(&st, &CF_KEYS);
    assert_eq!((all.len(), all_fields.len()), (3, 3));
    let (none, no_fields) = golive::secrets_object(&golive::State::default(), &CF_KEYS);
    assert!(none.is_empty() && no_fields.is_empty(), "nothing typed, nothing to send");
    // the run's words name the file; the three keys are keys of that file; no value is a word
    let call = Call::SecretsSet { file: CF_FILE.to_string() };
    assert_eq!(call.args(), vec!["golive", "secrets-set", "cloudflare"]);
    for (key, _) in CF_KEYS {
        assert!(key.starts_with(&format!("{CF_FILE}.")), "{key}");
    }
    assert!(!call.args().join(" ").contains("tok"));
}

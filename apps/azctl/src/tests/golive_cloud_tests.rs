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
    crate::l10n::in_english();
    assert_eq!(status(None).state, StepState::NeedsAction);
    let local = WorkersDoc {
        local: true,
        ..WorkersDoc::default()
    };
    assert_eq!(status(Some(&local)).state, StepState::NotNeeded);
    let no_cf = WorkersDoc::default();
    assert_eq!(status(Some(&no_cf)).state, StepState::NeedsAction);
    let mut d = WorkersDoc {
        env: "trial".into(),
        cloudflare: true,
        workers: vec![worker(Worker::TokenServer, true, false), worker(Worker::Watcher, false, false)],
        ..WorkersDoc::default()
    };
    let st = status(Some(&d));
    assert_eq!(st.state, StepState::NeedsAction);
    assert!(!st.reason.starts_with("azctl-"), "{}", st.reason);
    d.workers[1] = worker(Worker::Watcher, true, true);
    assert_eq!(status(Some(&d)).state, StepState::NeedsAction, "a stored secret Cloudflare lacks");
    d.workers[1] = worker(Worker::Watcher, true, false);
    assert_eq!(status(Some(&d)).state, StepState::Done);
}

#[test]
fn the_build_says_whether_the_deployed_one_is_this_computers() {
    crate::l10n::in_english();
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
    crate::l10n::in_english();
    assert_eq!(domain_input(""), Ok(String::new()));
    assert_eq!(domain_input("Token.Example.org."), Ok("token.example.org".to_string()));
    assert!(domain_input("https://token.example.org").is_err());
}

//! The Setup page without a window: the checklist's order and words, each line's state read from
//! the setup status, the sub-pages and their screens, how a typed secret reaches azctl, the
//! typed calls' arguments.

use super::calls::{SetupBody, SetupCall};
use super::*;
use crate::l10n::{in_english, t};
use crate::pages::{Filters, Page};

fn status(f: impl FnOnce(&mut azctl::api::SetupDoc)) -> azctl::api::SetupDoc {
    let mut d = azctl::api::SetupDoc {
        env: "trial".to_string(),
        ..azctl::api::SetupDoc::default()
    };
    f(&mut d);
    d
}

#[test]
fn the_checklist_runs_in_the_order_a_new_environment_is_set_up() {
    let ids: Vec<&str> = steps().iter().map(|s| s.id).collect();
    assert_eq!(
        ids,
        vec![
            "control",
            "tables",
            "store",
            "secrets",
            "map-key",
            "release-keys",
            "hardware",
            "image",
            "boot-media",
            "first-server",
            "disk-tests",
            "map",
            "certificates",
            "cloud",
            "dns",
            "prices",
            "payments",
            "alerts",
            "backups",
            "restore-drill",
            "encryption",
            "vouchers",
        ]
    );
}

/// The owner: payments are set up before customers come, so the checklist counts them.
#[test]
fn payments_are_required_before_going_live_and_vouchers_are_not() {
    let all = steps();
    let required = |id: &str| all.iter().find(|s| s.id == id).map(|s| s.required);
    assert_eq!(required("payments"), Some(true));
    assert_eq!(required("alerts"), Some(true));
    assert_eq!(required("encryption"), Some(true));
    assert_eq!(required("vouchers"), Some(false));
}

#[test]
fn every_sub_page_is_a_screen_and_every_line_opens_one_that_exists() {
    let names: Vec<&str> = SECTIONS.iter().map(|s| s.name).collect();
    assert_eq!(names[0], "checklist");
    let screens: Vec<&str> = screens().iter().map(|s| s.id).collect();
    assert_eq!(&names[1..], screens.as_slice(), "one screen per sub-page, in order");
    for st in steps() {
        if let Opens::Screen(id) = st.opens {
            assert!(section_of(id).is_some(), "{} opens {id}, no sub-page", st.id);
        }
    }
    assert_eq!(Page::Setup.sections(), &SECTIONS[..]);
    assert_eq!(Page::named("setup"), Some(Page::Setup));
}

#[test]
fn every_line_and_every_change_has_words_and_a_tooltip_in_a_full_sentence() {
    in_english();
    for st in steps() {
        assert_ne!(t(st.title), st.title, "{} has no name", st.id);
        let help = t(st.help);
        assert_ne!(help, st.help, "{} has no tooltip", st.id);
        assert!(help.ends_with('.'), "{}: {help}", st.id);
    }
    for sc in screens() {
        for a in sc.actions {
            assert!(a.label.starts_with("setup "), "{}", a.label);
            assert_ne!(crate::ui::action_words(a.label), a.label, "{} has no words", a.label);
        }
    }
}

#[test]
fn the_control_database_is_done_once_it_answers_with_a_token() {
    in_english();
    assert_eq!(control_status(None).state, StepState::Unknown);
    let none = status(|_| {});
    assert_eq!(control_status(Some(&none)).state, StepState::ToDo);
    let unreachable = status(|d| {
        d.control.url = Some("libsql://db.example.turso.io".to_string());
        d.control.token = true;
        d.control.reachable = Some(false);
        d.control.problem = Some("connection refused".to_string());
    });
    let st = control_status(Some(&unreachable));
    assert_eq!(st.state, StepState::ToDo);
    assert!(st.detail.contains("connection refused"), "{}", st.detail);
    let ok = status(|d| {
        d.control.url = Some("libsql://db.example.turso.io".to_string());
        d.control.token = true;
        d.control.reachable = Some(true);
    });
    assert_eq!(control_status(Some(&ok)).state, StepState::Done);
}

#[test]
fn the_tables_wait_for_the_database_and_are_done_when_nothing_is_missing() {
    let none = status(|_| {});
    assert_eq!(tables_status(Some(&none)).state, StepState::Waits);
    let empty = status(|d| {
        d.control.reachable = Some(true);
        d.control.tables = Some(false);
    });
    assert_eq!(tables_status(Some(&empty)).state, StepState::ToDo);
    let ready = status(|d| {
        d.control.reachable = Some(true);
        d.control.tables = Some(true);
    });
    assert_eq!(tables_status(Some(&ready)).state, StepState::Done);
}

#[test]
fn the_secrets_store_is_done_only_with_a_key_here_and_the_recovery_key_kept() {
    let none = status(|_| {});
    assert_eq!(store_status(Some(&none), None).state, StepState::ToDo);
    let made = status(|d| {
        d.secrets.repo = Some("/home/op/azlin-secrets".to_string());
        d.secrets.identity = true;
        d.secrets.recipients = 1;
    });
    assert_eq!(store_status(Some(&made), None).state, StepState::ToDo, "the recovery key not confirmed");
    assert_eq!(store_status(Some(&made), Some("2026-10-24")).state, StepState::Done);
    let foreign = status(|d| {
        d.secrets.repo = Some("git@example.com:secrets.git".to_string());
        d.secrets.recipients = 2;
    });
    assert_eq!(store_status(Some(&foreign), Some("2026-10-24")).state, StepState::ToDo, "no key here");
}

#[test]
fn how_many_required_steps_are_done_counts_only_the_required_ones() {
    let all = steps();
    let mut states: Vec<StepStatus> = all.iter().map(|_| StepStatus::unknown("")).collect();
    for (st, x) in all.iter().zip(states.iter_mut()) {
        if st.id == "control" || st.id == "vouchers" {
            *x = StepStatus::done("");
        }
    }
    let (done, required) = progress(&all, &states);
    assert_eq!(done, 1, "vouchers are not required");
    assert_eq!(required, all.iter().filter(|s| s.required).count());
}

#[test]
fn a_typed_secret_reaches_azctl_as_the_runs_variable_and_only_for_its_own_change() {
    let mut forms = SetupForms::default();
    forms.set("control.token", "s3cret-token");
    let with = vars_for(&forms, "setup connect");
    assert_eq!(with, vec![(azctl::api::SECRET_VAR.to_string(), "s3cret-token".to_string())]);
    assert!(vars_for(&forms, "setup schema-apply").is_empty(), "a change without a secret gets none");
    forms.clear("control.token");
    assert!(vars_for(&forms, "setup connect").is_empty(), "an empty field hands nothing over");
}

#[test]
fn the_setup_page_fetches_its_status_and_each_lines_sources_once() {
    let f = Filters::default();
    let v = fetches(&f);
    assert_eq!(v[0].key, STATUS_KEY);
    let mut keys: Vec<&str> = v.iter().map(|x| x.key.as_str()).collect();
    let n = keys.len();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), n, "a slot fetched twice");
    assert!(keys.contains(&"images"), "{keys:?}");
}

#[test]
fn the_setup_status_is_a_typed_call_and_its_arguments_read_back() {
    let args = vec!["setup".to_string(), "status".to_string()];
    let call = crate::runner::Call::of_args(&args).expect("typed");
    assert_eq!(call, crate::runner::Call::Setup(SetupCall::Status));
    assert_eq!(call.args(), args);
    assert_eq!(call.command(), "setup status");
    let doc = serde_json::json!({"env": "trial", "control": {"url": "libsql://x.turso.io", "token": true}});
    match calls::read_body("setup status", doc) {
        Ok(SetupBody::Status(d)) => assert_eq!(d.control.url.as_deref(), Some("libsql://x.turso.io")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_local_test_environment_needs_no_setup() {
    assert!(no_setup("dev"));
    assert!(!no_setup("trial"));
    assert!(!no_setup("live"));
    assert!(!no_setup("staging"));
}

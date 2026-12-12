//! The rows of the drift view: what each state offers the user, and that a kept difference stays
//! quiet until a new one shows.

use crate::{
    admin_model::Install,
    drift::{drift_view, keep, Action, RowState},
    stalwart_plan::{CheckReport, CheckState, StepId},
    words::Words,
};

fn report(state: CheckState, drift: &[&str], missing: &[&str]) -> CheckReport {
    CheckReport { state: Some(state), drift: drift.iter().map(|s| (*s).to_string()).collect(), missing: missing.iter().map(|s| (*s).to_string()).collect() }
}

#[test]
fn each_state_offers_what_it_should() {
    let install = Install::default();
    let rows = drift_view(
        &[
            (StepId::Download, Ok(report(CheckState::Unchanged, &[], &[]))),
            (StepId::Service, Ok(report(CheckState::Needed, &[], &["file:/etc/stalwart/config.json"]))),
            (StepId::Configure, Ok(report(CheckState::Drift, &["listener:https"], &[]))),
            (StepId::Firewall, Err(Words::new("azworkspace-ssh-timeout"))),
        ],
        &install,
    );
    assert_eq!(rows[0].state, RowState::Done);
    assert!(rows[0].actions.is_empty() && rows[0].is_good());
    assert_eq!(rows[1].state, RowState::Needed);
    assert_eq!(rows[1].actions, vec![Action::Apply]);
    assert_eq!(rows[1].lines[0].key, "azworkspace-missing-file");
    assert_eq!(rows[2].state, RowState::Differs);
    assert_eq!(rows[2].actions, vec![Action::PutBack, Action::Keep]);
    assert_eq!(rows[2].lines[0].key, "azworkspace-drift-listener");
    assert_eq!(rows[2].codes, vec!["listener:https"]);
    assert!(matches!(&rows[3].state, RowState::Unknown(w) if w.key == "azworkspace-ssh-timeout"));
    assert_eq!(rows[3].actions, vec![Action::CheckAgain]);
    assert!(!rows[3].is_good());
    assert_eq!(rows[2].title.key, "azworkspace-install-step-configure");
}

#[test]
fn a_look_with_no_state_is_unknown_and_never_good() {
    let rows = drift_view(&[(StepId::Service, Ok(CheckReport::default()))], &Install::default());
    assert!(matches!(rows[0].state, RowState::Unknown(_)));
    assert!(!rows[0].is_good());
}

#[test]
fn keeping_a_difference_quiets_it_and_a_new_one_wakes_it() {
    let mut install = Install::default();
    let first = drift_view(&[(StepId::Service, Ok(report(CheckState::Drift, &["file:/etc/b", "file:/etc/a"], &[])))], &install);
    assert_eq!(first[0].state, RowState::Differs);
    keep(&mut install, &first[0]);
    assert_eq!(install.accepted_for(StepId::Service), ["file:/etc/a", "file:/etc/b"], "sorted");
    let again = drift_view(&[(StepId::Service, Ok(report(CheckState::Drift, &["file:/etc/a", "file:/etc/b"], &[])))], &install);
    assert_eq!(again[0].state, RowState::Kept);
    assert!(again[0].is_good() && again[0].actions.is_empty());
    let more = drift_view(&[(StepId::Service, Ok(report(CheckState::Drift, &["file:/etc/a", "file:/etc/b", "file:/etc/c"], &[])))], &install);
    assert_eq!(more[0].state, RowState::Differs, "a third difference is new");
    // a kept difference of another step does not count
    let other = drift_view(&[(StepId::Configure, Ok(report(CheckState::Drift, &["file:/etc/a"], &[])))], &install);
    assert_eq!(other[0].state, RowState::Differs);
}

#[test]
fn every_button_has_a_label() {
    for action in [Action::Apply, Action::PutBack, Action::Keep, Action::CheckAgain] {
        assert!(action.words().key.starts_with("azworkspace-drift-action-"));
    }
}

#[test]
fn the_saved_install_of_an_older_version_loads_with_nothing_kept() {
    // a file written before `accepted` existed has no such member
    let mut value = serde_json::to_value(Install::default()).unwrap();
    value.as_object_mut().unwrap().remove("accepted");
    let install: Install = serde_json::from_value(value).unwrap();
    assert!(install.accepted.is_empty());
}

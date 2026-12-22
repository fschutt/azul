//! The restore drill's wizard: which server a round runs on, where each row stands, which row's
//! button is offered, and the step's status.

use super::*;
use crate::golive::StepState;
use azctl::api::DrillStepResult;

fn r(step: DrillStep, ok: bool, id: i64) -> DrillStepResult {
    DrillStepResult {
        step,
        at: 0,
        ok,
        detail: format!("{step:?} {ok}"),
        server_id: Some(id),
    }
}

fn state(results: Vec<DrillStepResult>) -> DrillState {
    DrillState {
        env: "trial".into(),
        node: "n1".into(),
        node_id: 1,
        bucket: "drill-20261024-0607".into(),
        results,
        ..DrillState::default()
    }
}

#[test]
fn the_first_round_runs_on_the_stand_in_and_the_second_on_the_server_back() {
    let mut st = state(vec![
        r(DrillStep::Seed, true, 1),
        r(DrillStep::Copy, true, 1),
        r(DrillStep::Turso, true, 1),
    ]);
    assert_eq!(round_id(&st, 0), None, "the server's name still stands for the server itself");
    st.results.push(r(DrillStep::Replace, true, 7));
    assert_eq!(round_id(&st, 0), Some(7));
    assert_eq!(round_id(&st, 1), None);
    assert!(is_next(&st, DrillStep::Restore, 0));
    assert!(!is_next(&st, DrillStep::Restore, 1));
    st.results.push(r(DrillStep::Restore, true, 7));
    st.results.push(r(DrillStep::ReadBack, true, 7));
    assert_eq!(row_mark(&st, DrillStep::ReadBack, 0).0, DrillMark::Passed);
    assert_eq!(row_mark(&st, DrillStep::ReadBack, 1).0, DrillMark::Open);
    assert!(is_next(&st, DrillStep::Back, 1));
    st.results.push(r(DrillStep::Back, true, 9));
    assert_eq!(round_id(&st, 1), Some(9));
    st.results.push(r(DrillStep::Restore, false, 9));
    assert_eq!(row_mark(&st, DrillStep::Restore, 1).0, DrillMark::Failed);
    assert_eq!(row_mark(&st, DrillStep::Restore, 0).0, DrillMark::Passed, "the first round stays passed");
    assert!(is_next(&st, DrillStep::Restore, 1), "a failed restore is run again");
}

#[test]
fn the_rows_follow_the_runbook_and_restore_and_cleanup_are_confirmed_first() {
    assert_eq!(ROWS.len(), 10);
    assert_eq!(ROWS[0].0, DrillStep::Seed);
    assert_eq!(ROWS[9].0, DrillStep::Cleanup);
    assert_eq!(ROWS.iter().filter(|(s, _)| *s == DrillStep::ReadBack).count(), 2);
    assert_eq!(confirmed(DrillStep::Restore), Some(Plan::DrillRestore));
    assert_eq!(confirmed(DrillStep::Cleanup), Some(Plan::DrillCleanup));
    assert_eq!(confirmed(DrillStep::Copy), None);
    let _words = crate::l10n::in_english();
    for (step, _) in ROWS {
        assert!(!t(step_title(step)).starts_with("azctl-"), "{step:?}");
        assert!(!t(step_pass(step)).starts_with("azctl-"), "{step:?}");
    }
}

#[test]
fn the_drill_is_done_once_passed_under_way_or_never_run_needs_action() {
    let _words = crate::l10n::in_english();
    assert_eq!(status(None, "trial").state, StepState::Unknown);
    assert_eq!(status(None, "dev").state, StepState::NotNeeded);
    let never = DrillDoc::default();
    assert_eq!(status(Some(&never), "trial").state, StepState::ToDo);
    let under_way = DrillDoc {
        current: Some(state(vec![r(DrillStep::Seed, true, 1)])),
        ..DrillDoc::default()
    };
    let st = status(Some(&under_way), "trial");
    assert_eq!(st.state, StepState::ToDo);
    assert!(!st.detail.starts_with("azctl-"), "{}", st.detail);
    let mut passed = state(vec![
        r(DrillStep::Seed, true, 1),
        r(DrillStep::Copy, true, 1),
        r(DrillStep::Turso, true, 1),
        r(DrillStep::Replace, true, 7),
        r(DrillStep::Restore, true, 7),
        r(DrillStep::ReadBack, true, 7),
        r(DrillStep::Back, true, 9),
        r(DrillStep::Restore, true, 9),
        r(DrillStep::ReadBack, true, 9),
        r(DrillStep::Cleanup, true, 9),
    ]);
    passed.finished_at = Some(86_400 * 20_000);
    let done = DrillDoc {
        last: Some(passed),
        ..DrillDoc::default()
    };
    assert_eq!(status(Some(&done), "trial").state, StepState::Done);
}

#[test]
fn a_drill_starts_on_one_of_the_registered_servers() {
    let doc = DrillDoc {
        nodes: vec!["n1".into(), "n2".into()],
        ..DrillDoc::default()
    };
    assert_eq!(node_choices(Some(&doc)).len(), 2);
    assert!(node_choices(None).is_empty());
}

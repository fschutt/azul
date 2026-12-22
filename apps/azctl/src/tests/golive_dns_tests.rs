//! DNS: the step's status from the sync's plan.

use super::*;
use crate::golive::StepState;

#[test]
fn dns_is_done_when_the_plan_changes_nothing_and_not_needed_locally() {
    let _words = crate::l10n::in_english();
    assert_eq!(status(None, false).state, StepState::Unknown);
    assert_eq!(status(None, true).state, StepState::NotNeeded);
    let same = ActionDoc {
        dry_run: true,
        ..ActionDoc::default()
    };
    assert_eq!(status(Some(&same), false).state, StepState::Done);
    let differ = ActionDoc {
        dry_run: true,
        steps: vec!["create A s3.example.net 192.0.2.1".into(), "delete A old.example.net".into()],
        ..ActionDoc::default()
    };
    let st = status(Some(&differ), false);
    assert_eq!(st.state, StepState::ToDo);
    assert!(st.detail.contains('2'), "{}", st.detail);
}

use serde_json::{from_value, json, to_value};

use super::*;

#[test]
fn a_question_that_this_azci_does_not_know_is_not_known_and_never_another_one() {
    assert!(matches!(from_value::<Ask>(json!({"t": "dance", "with": 2})).unwrap(), Ask::NotKnown));
    assert!(matches!(from_value::<Ask>(json!({"t": "rights", "more": 1})).unwrap(), Ask::Rights), "a field of later is left out");
    assert!(from_value::<Ask>(json!({"with": 2})).is_err(), "no tag");
    assert!(from_value::<Ask>(json!({"t": "job"})).is_err(), "a job without its envelope");
}

#[test]
fn an_answer_that_this_azci_does_not_know_is_no_yes() {
    for unknown in [json!({"t": "perhaps"}), json!({"t": "started-later", "job": "x"})] {
        let said: Said = from_value(unknown).unwrap();
        assert!(matches!(said, Said::NotKnown));
        assert!(said.instead_of("a pong").contains("does not know"), "{}", said.instead_of("a pong"));
    }
    assert!(Said::NotUnderstood.instead_of("a pong").contains("a pong"));
    assert_eq!(Said::Rejected { why: "it is full".to_string() }.instead_of("a job"), "it is full");
}

#[test]
fn a_word_that_this_azci_does_not_know_is_no_good_end() {
    assert_eq!(from_value::<JobStatus>(json!("splendid")).unwrap(), JobStatus::NotKnown);
    assert_eq!(from_value::<Begun>(json!("a-little")).unwrap(), Begun::NotKnown);
    assert_eq!(from_value::<ListNews>(json!("later")).unwrap(), ListNews::NotKnown);
    assert!(matches!(from_value::<Outputs>(json!({"how": "by-post", "count": 1})).unwrap(), Outputs::NotKnown));
}

#[test]
fn every_word_goes_out_as_it_comes_in() {
    for status in [JobStatus::Running, JobStatus::Passed, JobStatus::Partly, JobStatus::Failed, JobStatus::Cancelled, JobStatus::Lost] {
        assert_eq!(to_value(status).unwrap(), json!(status.word()));
        assert_eq!(from_value::<JobStatus>(json!(status.word())).unwrap(), status);
        assert_eq!(JobStatus::of(crate::job::Status::parse(status.word()).unwrap()), status);
    }
    assert_eq!(to_value(JobStatus::NotStarted).unwrap(), json!("not-started"));
    assert_eq!(from_value::<JobStatus>(json!("not-started")).unwrap(), JobStatus::NotStarted);
    for news in [ListNews::Same, ListNews::Newer, ListNews::LostChange, ListNews::NewerNotKnown, ListNews::Removal, ListNews::Conflict] {
        assert_eq!(from_value::<ListNews>(to_value(news).unwrap()).unwrap(), news);
    }
    let done = to_value(Said::Done { status: JobStatus::Partly, exit: Some(0), seconds: 3, outputs: Outputs::Withheld { count: 2, why: "too large".to_string() } }).unwrap();
    assert_eq!(done, json!({"t": "done", "status": "partly", "exit": 0, "seconds": 3, "outputs": {"how": "withheld", "count": 2, "why": "too large"}}));
}

use azci::job::{Spec, State, Status};
use azul_storage::testing::TempDir;

use super::*;

#[test]
fn a_computer_without_a_store_has_no_runs_and_gets_no_folder() {
    let dir = TempDir::new("runs-real-none");
    let root = dir.path().join("azci");
    let real = AzciRuns::at(root.clone());
    assert_eq!(real.runs(10), Ok(Vec::new()));
    assert!(real.log("k7m-q2xw-9bn", 10).is_err() && real.stop("k7m-q2xw-9bn").is_err());
    assert!(!root.exists(), "a look makes nothing");
}

#[test]
fn a_job_of_azci_is_a_run_with_its_log() {
    let dir = TempDir::new("runs-real-job");
    let root = dir.path().join("azci");
    let store = Store::open_at(root.clone()).expect("a store");
    let job = store.create(&Spec { command: "cargo test".to_string(), ..Spec::default() }).expect("a job");
    job.write_state(&State { exit: Some(101), started_ms: 5_000, ended_ms: 65_000, ..State::new(Status::Failed) }).expect("its state");
    std::fs::write(job.log_path(), "one\ntwo\n").expect("its log");
    let real = AzciRuns::at(root);
    let runs = real.runs(10).unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!((runs[0].title.as_str(), runs[0].state, runs[0].started_at, runs[0].seconds), ("cargo test", RunState::Failed, 5, 60));
    assert_eq!(real.log(&runs[0].code, 4).unwrap(), "two\n");
    assert_eq!(real.steps(&runs[0].code).unwrap(), Vec::new());
}

#[test]
fn every_end_of_azci_has_a_state_of_its_own_and_only_a_pass_is_green() {
    let states: Vec<RunState> = azci::end::Standing::ALL.into_iter().map(state_of).collect();
    assert!(RunState::ALL.iter().all(|state| states.iter().filter(|one| *one == state).count() == 1), "{states:?}");
    for standing in azci::end::Standing::ALL {
        let green = matches!(standing, azci::end::Standing::Passed | azci::end::Standing::Unchanged);
        assert_eq!(state_of(standing).level() == Some(azworkspace_core::monitor::Level::Ok), green, "{standing:?}");
    }
}

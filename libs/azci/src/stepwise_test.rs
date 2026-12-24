use super::*;
use crate::scratch::{Held, Scratch};

fn workspace(name: &str) -> Held<Workspace> {
    let root = Scratch::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/azci-tests")
        .join(format!("stepwise-{name}-{}-{}", std::process::id(), now_ms())));
    let store = Store { root: root.to_path_buf() };
    let job = store.create(&Spec::default()).expect("a job");
    fs::write(job.work().join("generated.txt"), "made by the run").expect("a file of the run");
    let shared = job.make_shared().expect("the shared folders");
    Held::new(Workspace { job, secrets: azlin_secrets::Zeroizing::new(Vec::new()), hosts: Vec::new(), via: None, shared }, root)
}

#[test]
fn a_run_that_passed_loses_its_work_folder_and_keeps_its_state_and_log() {
    let run = workspace("passed");
    run.finish(Status::Passed);
    assert!(!run.job.work().exists() && !run.job.dir.join("shared").exists());
    assert_eq!(run.job.state().status, Status::Passed);
    assert!(run.job.log_path().is_file());
    let why = run.job.work_removed().expect("a reason");
    assert!(why.starts_with("the run is over"), "{why}");
}

#[test]
fn a_run_that_failed_keeps_its_work_folder() {
    let run = workspace("failed");
    run.finish(Status::Failed);
    assert!(run.work().join("generated.txt").is_file());
    assert_eq!(run.job.state().status, Status::Failed);
    assert_eq!(run.job.work_removed(), None);
}

#[test]
fn a_step_that_passed_hands_over_its_files_and_a_step_that_failed_keeps_them() {
    let passed = workspace("step-passed");
    let failed = workspace("step-failed");
    drop_work_of_passed(&passed.job, true, "the step passed; its files are in the workspace");
    drop_work_of_passed(&failed.job, false, "the step passed; its files are in the workspace");
    assert!(!passed.work().exists());
    assert!(failed.work().join("generated.txt").is_file());
    assert_eq!(passed.job.work_removed().as_deref(), Some("the step passed; its files are in the workspace"));
    assert_eq!(failed.job.work_removed(), None);
}

use super::*;
use crate::scratch::{Held, Scratch};
use crate::job::{Spec, State};

const MB: u64 = 1 << 20;

fn store(name: &str) -> Held<Store> {
    let root = Scratch::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/azci-tests")
        .join(format!("retention-{name}-{}-{}", std::process::id(), now_ms())));
    Held::new(Store { root: root.to_path_buf() }, root)
}

/// A job that ended with `status` and has a work folder of `bytes` bytes.
fn job(store: &Store, status: Status, bytes: usize) -> Job {
    let job = store.create(&Spec::default()).expect("a job");
    fs::write(job.work().join("out.bin"), vec![7u8; bytes]).expect("a file of the job");
    job.write_state(&State::new(status)).expect("its state");
    job
}

fn policy(keep_failed: usize, max_mb: u64) -> Policy {
    Policy { keep_failed, max_bytes: max_mb * MB }
}

fn has_work(job: &Job) -> bool {
    job.work().is_dir()
}

#[test]
fn a_sweep_under_both_limits_leaves_every_folder() {
    let store = store("kinds");
    let passed = job(&store, Status::Passed, 1000);
    let failed = job(&store, Status::Failed, 1000);
    let swept = sweep(&store, &policy(3, 100), now_ms());
    assert_eq!(swept, Swept::default());
    assert!(has_work(&passed) && has_work(&failed));
    assert_eq!(swept.line(), None);
}

#[test]
fn only_the_newest_failed_jobs_keep_their_work_folder() {
    let store = store("keep");
    let oldest = job(&store, Status::Failed, 2 * MB as usize);
    let cancelled = job(&store, Status::Cancelled, 2 * MB as usize);
    let passed = job(&store, Status::Passed, 2 * MB as usize);
    let newest = job(&store, Status::Failed, 2 * MB as usize);
    let swept = sweep(&store, &policy(2, 1000), now_ms());
    assert_eq!(swept.folders, 1, "one failed job is older than the newest two");
    assert_eq!(swept.bytes, 2 * MB);
    assert!(!has_work(&oldest), "the oldest failed job lost its folder");
    assert!(has_work(&cancelled) && has_work(&passed) && has_work(&newest));
    // the small files of the removed job stay, and say why the folder is gone
    assert_eq!(oldest.state().status, Status::Failed);
    assert!(oldest.log_path().is_file());
    assert!(oldest.work_removed().expect("a reason").contains("2 failed jobs keep theirs"));
    // a second sweep finds the same state
    assert_eq!(sweep(&store, &policy(2, 1000), now_ms()), Swept::default());
}

#[test]
fn keep_failed_zero_removes_every_failed_folder_and_leaves_the_passed_ones_under_the_maximum() {
    let store = store("zero");
    let failed = job(&store, Status::Failed, 1000);
    let passed = job(&store, Status::Passed, 1000);
    let swept = sweep(&store, &policy(0, 1000), now_ms());
    assert_eq!(swept.folders, 1);
    assert!(!has_work(&failed));
    assert!(has_work(&passed));
}

#[test]
fn over_the_maximum_the_oldest_go_first_and_the_newest_stays() {
    let store = store("cap");
    let first = job(&store, Status::Passed, 3 * MB as usize);
    let second = job(&store, Status::Passed, 3 * MB as usize);
    let third = job(&store, Status::Failed, 3 * MB as usize);
    let newest = job(&store, Status::Passed, 3 * MB as usize);
    let swept = sweep(&store, &policy(3, 7), now_ms());
    assert_eq!(swept.folders, 2, "12 MiB held, 7 MiB allowed: the two oldest go");
    assert_eq!(swept.bytes, 6 * MB);
    assert_eq!(swept.over, Some((12 * MB, 7 * MB)));
    assert!(!has_work(&first) && !has_work(&second));
    assert!(has_work(&third) && has_work(&newest));
    assert!(first.work_removed().expect("a reason").contains("over their maximum"));
    let line = swept.line().expect("a line");
    assert!(line.starts_with("removed 2 job folders of finished runs, 6 MiB"), "{line}");
    assert!(line.contains("held 12 MiB, the maximum is 7 MiB ([jobs] max_mb of ci.toml)"), "{line}");
}

#[test]
fn a_maximum_below_the_newest_folder_leaves_that_folder() {
    let store = store("single");
    let only = job(&store, Status::Failed, 5 * MB as usize);
    let swept = sweep(&store, &policy(3, 1), now_ms());
    assert_eq!(swept.folders, 0);
    assert!(has_work(&only));
}

#[test]
fn a_running_job_and_a_job_that_beats_keep_their_folder() {
    let store = store("running");
    let running = job(&store, Status::Running, 5 * MB as usize);
    running.beat();
    let preparing = store.create(&Spec::default()).expect("a job");
    fs::write(preparing.work().join("x"), "y").expect("a file");
    let swept = sweep(&store, &policy(0, 1), now_ms());
    assert_eq!(swept.folders, 0);
    assert!(has_work(&running) && has_work(&preparing));
}

#[test]
fn a_job_with_a_beat_older_than_half_an_hour_has_ended() {
    let store = store("lost");
    let silent = job(&store, Status::Running, 1000);
    fs::write(silent.dir.join("alive"), (now_ms() - LOST_FOR_MS - 1000).to_string()).expect("an old beat");
    let near = job(&store, Status::Running, 1000);
    fs::write(near.dir.join("alive"), (now_ms() - 60_000).to_string()).expect("a recent beat");
    let swept = sweep(&store, &policy(0, 1000), now_ms());
    assert_eq!(swept.folders, 1, "the job with the old beat counts as lost and keeps zero folders");
    assert!(!has_work(&silent));
    assert!(has_work(&near), "a beat of a minute ago is a job that goes on");
}

#[test]
fn the_size_of_a_folder_is_read_once_and_kept() {
    let store = store("size");
    let one = job(&store, Status::Passed, 1234);
    assert_eq!(one.work_bytes(), 1234);
    fs::write(one.work().join("more.bin"), vec![1u8; 1000]).expect("a file");
    assert_eq!(one.work_bytes(), 1234, "the first answer is in the file work-bytes");
    fs::write(one.dir.join("work-bytes"), "42").expect("a size");
    assert_eq!(one.work_bytes(), 42);
}

#[test]
fn a_removed_work_folder_is_named_when_a_file_of_the_job_is_asked_for() {
    let store = store("named");
    let gone = job(&store, Status::Passed, 10);
    assert!(gone.file("out.bin").is_ok());
    gone.remove_work("the step passed; its files are in the workspace").expect("removed");
    let why = gone.file("out.bin").expect_err("a message");
    assert!(why.contains("its work folder was removed (the step passed; its files are in the workspace)"), "{why}");
    assert!(gone.files().is_empty());
}

#[test]
fn the_sweep_of_a_start_runs_once_a_minute_and_says_what_it_did() {
    let store = store("start");
    let old = job(&store, Status::Failed, 1000);
    let newer = job(&store, Status::Failed, 1000);
    fs::write(store.root.join("ci.toml"), "[jobs]\nkeep_failed = 1\n").expect("settings");
    sweep_at_start(&store);
    assert!(!has_work(&old) && has_work(&newer), "the settings of ci.toml reach the sweep");
    let stamp = fs::read_to_string(store.root.join(STAMP)).expect("the stamp of the sweep");
    assert!(stamp.trim().parse::<u64>().is_ok());
    // inside the minute the sweep waits
    let third = job(&store, Status::Failed, 1000);
    sweep_at_start(&store);
    assert!(has_work(&newer) && has_work(&third));
    fs::write(store.root.join(STAMP), "0").expect("an old stamp");
    sweep_at_start(&store);
    assert!(!has_work(&newer) && has_work(&third));
}

#[test]
fn the_policy_reads_ci_toml_and_brings_values_into_range() {
    let store = store("policy");
    fs::create_dir_all(&store.root).expect("a folder");
    let (defaults, notes) = Policy::load(&store);
    assert_eq!(defaults, Policy { keep_failed: 3, max_bytes: MAX_MB * MB });
    assert!(notes.is_empty());
    fs::write(store.root.join("ci.toml"), "[jobs]\nkeep_failed = 500\nmax_mb = 100\n").expect("settings");
    let (capped, notes) = Policy::load(&store);
    assert_eq!(capped.keep_failed, 100);
    assert_eq!(capped.max_bytes, 512 * MB, "the floor of a maximum is 512 MiB");
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(notes[0].contains("[jobs] keep_failed 500 is over the most, 100"), "{notes:?}");
    assert!(notes[1].contains("[jobs] max_mb"), "{notes:?}");
}

#[test]
fn sizes_are_told_in_mb_and_in_gb() {
    assert_eq!(size_text(300 * MB), "300 MiB");
    assert_eq!(size_text(1181116006), "1.1 GiB");
    let one = Swept { folders: 1, bytes: 2 * MB, over: None };
    assert_eq!(one.line().as_deref(), Some("removed 1 job folder of finished runs, 2 MiB"));
}

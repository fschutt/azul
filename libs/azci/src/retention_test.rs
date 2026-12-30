use super::*;
use crate::scratch::{Held, Scratch};
use crate::job::{Spec, State, Status};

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
    Policy { keep_failed, max_bytes: max_mb * MB, when_full: WhenFull::Evict }
}

/// A job that ended with `status` and has a log of `bytes` bytes and zero work folder.
fn job_with_log(store: &Store, status: Status, bytes: usize, ended_ms: u64) -> Job {
    let job = store.create(&Spec::default()).expect("a job");
    fs::remove_dir(job.work()).expect("the empty work folder goes");
    fs::write(job.log_path(), vec![b'x'; bytes]).expect("a log of the job");
    job.write_state(&State { ended_ms, ..State::new(status) }).expect("its state");
    job
}

fn has_log(job: &Job) -> bool {
    job.log_path().is_file()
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
    assert!(line.starts_with("removed 2 job folders of finished runs, 6.0 MiB"), "{line}");
    assert!(line.contains("held 12.0 MiB, the maximum is 7.0 MiB ([jobs] max_mb of ci.toml)"), "{line}");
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
fn a_low_disk_takes_the_git_packages_that_no_run_uses() {
    let store = store("packages");
    let place = store.root.join("git-packages/one-0123456789abcdef.git");
    fs::create_dir_all(place.join("objects/pack")).expect("a repository");
    fs::write(place.join("objects/pack/a.pack"), vec![7_u8; 1000]).expect("its pack");
    fs::write(place.join("HEAD"), "ref: refs/heads/main\n").expect("its head");
    assert_eq!(free_up(&store, MB), None, "it was used a moment ago");
    let head = fs::OpenOptions::new().append(true).open(place.join("HEAD")).expect("the head");
    head.set_modified(std::time::SystemTime::UNIX_EPOCH).expect("an old time");
    assert!(free_up(&store, MB).is_some_and(|line| line.starts_with("removed git packages, ")));
    assert!(!place.exists());
}

#[test]
fn the_policy_reads_ci_toml_and_brings_values_into_range() {
    let store = store("policy");
    fs::create_dir_all(&store.root).expect("a folder");
    let (defaults, notes) = Policy::load(&store);
    assert_eq!(defaults, Policy { keep_failed: 3, max_bytes: MAX_MB * MB, when_full: WhenFull::Evict });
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
fn sizes_are_told_in_mebibytes_and_gibibytes() {
    let one = Swept { folders: 1, bytes: 2 * MB, ..Swept::default() };
    assert_eq!(one.line().as_deref(), Some("removed 1 job folder of finished runs, 2.0 MiB"));
}

#[test]
fn over_the_maximum_the_logs_go_after_the_folders_and_a_log_that_was_read_goes_last() {
    let store = store("logs-cap");
    let read = job_with_log(&store, Status::Failed, 2 * MB as usize, 0);
    read.pin();
    let second = job_with_log(&store, Status::Passed, 2 * MB as usize, 0);
    let third = job_with_log(&store, Status::Failed, 2 * MB as usize, 0);
    let newest = job_with_log(&store, Status::Passed, 2 * MB as usize, 0);
    // 8 MiB held, 5 MiB allowed: the two logs that nobody read go, the older one that a person read stays
    let swept = sweep(&store, &policy(3, 5), now_ms());
    assert_eq!((swept.folders, swept.logs, swept.log_bytes), (0, 2, 4 * MB));
    assert_eq!(swept.over, Some((8 * MB, 5 * MB)));
    assert!(has_log(&read) && has_log(&newest));
    assert!(!has_log(&second) && !has_log(&third));
    assert!(second.log_removed().expect("a reason").contains("over their maximum ([jobs] max_mb of ci.toml)"));
    assert_eq!(second.state().status, Status::Passed, "the state of the job stays");
    let line = swept.line().expect("a line");
    assert_eq!(line, "removed 2 logs of finished jobs, 4.0 MiB; the folders of finished jobs held 8.0 MiB, the maximum is 5.0 MiB ([jobs] max_mb of ci.toml)");
    // 4 MiB held, 3 MiB allowed: the log that a person read goes now, and the newest job keeps its log
    let swept = sweep(&store, &policy(3, 3), now_ms());
    assert_eq!((swept.logs, swept.log_bytes), (1, 2 * MB));
    assert!(!has_log(&read) && has_log(&newest));
    assert_eq!(sweep(&store, &policy(3, 1), now_ms()).logs, 0, "the newest finished job keeps its log under every maximum");
}

#[test]
fn a_work_folder_goes_before_a_log() {
    let store = store("folder-first");
    let old = job(&store, Status::Passed, 3 * MB as usize);
    fs::write(old.log_path(), vec![b'x'; MB as usize]).expect("a log");
    let newest = job(&store, Status::Passed, 3 * MB as usize);
    fs::write(newest.log_path(), vec![b'x'; MB as usize]).expect("a log");
    let swept = sweep(&store, &policy(3, 6), now_ms());
    assert_eq!((swept.folders, swept.bytes, swept.logs), (1, 3 * MB, 0), "8 MiB held, 6 MiB allowed: the folder of the older job is enough");
    assert!(!has_work(&old) && has_log(&old) && has_work(&newest) && has_log(&newest));
}

#[test]
fn when_full_fail_keeps_the_files_and_refuses_a_new_job() {
    let store = store("fail");
    let first = job(&store, Status::Passed, 3 * MB as usize);
    let second = job(&store, Status::Passed, 3 * MB as usize);
    let refusing = Policy { when_full: WhenFull::Fail, ..policy(3, 4) };
    let swept = sweep(&store, &refusing, now_ms());
    assert_eq!((swept.folders, swept.logs, swept.full), (0, 0, true));
    assert_eq!(swept.over, Some((6 * MB, 4 * MB)));
    assert!(has_work(&first) && has_work(&second));
    let line = swept.line().expect("a line");
    assert_eq!(line, "the folders of finished jobs held 6.0 MiB, the maximum is 4.0 MiB ([jobs] max_mb of ci.toml); [storage] when_full is \"fail\": a new job is refused");
    // the gate of a new job reads ci.toml: the floor of the maximum is 512 MiB, so the kept size of a folder says 600 MiB
    assert_eq!(admit(&store), Ok(()), "the default evicts, so a job starts");
    fs::write(store.root.join("ci.toml"), "[jobs]\nmax_mb = 512\n[storage]\nwhen_full = \"fail\"\n").expect("settings");
    assert_eq!(admit(&store), Ok(()), "6 MiB of 512 MiB");
    fs::write(first.dir.join("work-bytes"), (600 * MB).to_string()).expect("a size");
    let why = admit(&store).expect_err("a refusal");
    assert!(why.contains("hold 603.0 MiB, the maximum is 512.0 MiB") && why.ends_with("[storage] when_full is \"fail\": the job is refused"), "{why}");
    let jobs = store.jobs().len();
    let why = crate::runner::prepare(&store, &Spec::default(), crate::rights::Asked::Judged, |_| Ok(())).expect_err("a refusal");
    assert!(why.contains("the job is refused"), "{why}");
    assert_eq!(store.jobs().len(), jobs, "a refused job makes no folder");
    fs::write(store.root.join("ci.toml"), "[jobs]\nmax_mb = 512\n[storage]\nwhen_full = \"evict\"\n").expect("settings");
    assert!(crate::runner::prepare(&store, &Spec::default(), crate::rights::Asked::Judged, |_| Ok(())).is_ok(), "with evict the job starts");
}

#[test]
fn the_first_start_with_the_rules_of_the_logs_counts_an_old_log_from_that_start() {
    const DAY: u64 = 86_400_000;
    let store = store("first-start");
    // a folder that holds no job yet notes its first start and sweeps nothing
    fs::create_dir_all(&store.root).expect("a folder");
    sweep_at_start(&store);
    let since = store.root.join("logs-kept-since");
    assert!(fs::read_to_string(&since).expect("the note of the first start").trim().parse::<u64>().is_ok());
    assert!(!store.root.join(STAMP).exists());
    // the logs of an older azci: a passed job of yesterday, a failed job of last month
    fs::remove_file(&since).expect("the note goes");
    let passed = job_with_log(&store, Status::Passed, 100, now_ms() - DAY);
    let failed = job_with_log(&store, Status::Failed, 100, now_ms() - 30 * DAY);
    sweep_at_start(&store);
    assert!(has_log(&passed) && has_log(&failed), "the first start removes zero logs");
    let noted: u64 = fs::read_to_string(&since).expect("the note of the first start").trim().parse().expect("a time");
    assert!(now_ms() - noted < 60_000);
    // eleven minutes after the first start the passed log goes
    fs::write(&since, (now_ms() - 11 * 60_000).to_string()).expect("an older first start");
    fs::write(store.root.join(STAMP), "0").expect("an old stamp");
    sweep_at_start(&store);
    assert!(!has_log(&passed) && has_log(&failed));
    assert!(passed.log_removed().expect("a reason").contains("stays 10 minutes ([logs] passed_minutes of ci.toml)"));
    // eight days after it the failed log goes
    fs::write(&since, (now_ms() - 8 * DAY).to_string()).expect("an older first start");
    fs::write(store.root.join(STAMP), "0").expect("an old stamp");
    sweep_at_start(&store);
    assert!(!has_log(&failed));
    assert!(failed.log_removed().expect("a reason").contains("stays 7 days ([logs] failed_days of ci.toml)"));
}

#[test]
fn files_that_a_living_process_still_takes_over_are_left_alone_on_the_fullest_disk() {
    let store = store("held");
    let step = job(&store, Status::Passed, 2 << 20);
    std::thread::sleep(std::time::Duration::from_millis(5));
    let newest = job(&store, Status::Passed, 1);
    let hold = Hold::on(&step);
    assert!(held(&step) && !held(&newest));
    sweep(&store, &policy(0, 0), now_ms());
    assert!(has_work(&step), "the oldest and the largest, and held");
    // the note of a process that is gone holds nothing
    fs::write(newest.dir.join("held"), format!("{} 1-another-start", std::process::id())).unwrap();
    assert!(!held(&newest));
    drop(hold);
    sweep(&store, &policy(0, 0), now_ms());
    assert!(!has_work(&step));
}

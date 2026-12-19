use std::path::PathBuf;

use super::*;
use crate::{
    instance::State,
    testkit::{job, plan, rig, start, test_limits, Rig},
};

fn job_dir(rig: &Rig, name: &str) -> PathBuf {
    let dir = rig.scratch.path().join(name);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn with_jobs(rig: &Rig, dir: &std::path::Path, jobs: Vec<Job>) -> Arc<Instance> {
    let mut plan = plan(rig, 1, "memory_mb = 64, queue_seconds = 1", &format!("AZRUN_FAKE_JOB_DIR = \"{}\"", dir.display()));
    plan.run.jobs = jobs;
    let instance = start(rig, plan);
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    instance
}

fn never() -> bool {
    false
}

#[test]
fn a_job_runs_with_the_environment_of_the_app_but_not_its_port() {
    let rig = rig(test_limits());
    let dir = job_dir(&rig, "env");
    let instance = with_jobs(&rig, &dir, vec![job("env", "env", When::AfterStart, 20)]);
    let result = run_job(&instance, &instance.plan.run.jobs[0], Duration::from_secs(1), &never);
    assert!(result.ok(), "{result:?}");
    let text = std::fs::read_to_string(dir.join("env.txt")).unwrap();
    assert!(text.contains("HOST_SEEN=blog.test\n"), "{text}");
    assert!(text.contains("AZRUN_TEST_SECRET=test-secret-value\n"), "{text}");
    assert!(text.contains("AZRUN_FAKE_APP_PORT=-\n"), "a job has no port: {text}");
    assert!(text.contains("USER=-\n"), "the environment of the runner is not passed on: {text}");
    instance.stop();
}

#[test]
fn run_all_stops_at_the_first_job_that_does_not_end_with_zero() {
    let rig = rig(test_limits());
    let dir = job_dir(&rig, "all");
    let instance = with_jobs(&rig, &dir, vec![job("first", "fail", When::BeforeSwitch, 20), job("second", "ok", When::BeforeSwitch, 20), job("later", "ok", When::AfterStart, 20)]);
    let results = run_all(&instance, &When::BeforeSwitch, Duration::from_secs(1), &never);
    assert_eq!(results.len(), 1, "{results:?}");
    assert_eq!((results[0].name.as_str(), results[0].code, results[0].ok()), ("first", Some(3), false));
    assert!(!dir.join("ok.ran").exists(), "the second job did not start");
    let results = run_all(&instance, &When::AfterStart, Duration::from_secs(1), &never);
    assert!(results.len() == 1 && results[0].ok(), "{results:?}");
    assert!(dir.join("ok.ran").exists());
    instance.stop();
}

#[test]
fn a_job_over_its_time_is_ended_and_says_so() {
    let rig = rig(test_limits());
    let dir = job_dir(&rig, "slow");
    let instance = with_jobs(&rig, &dir, vec![job("slow", "sleep", When::AfterStart, 1)]);
    let began = Instant::now();
    let result = run_job(&instance, &instance.plan.run.jobs[0], Duration::from_secs(1), &never);
    assert!(result.timed_out && !result.ok(), "{result:?}");
    assert!(began.elapsed() < Duration::from_secs(10), "the job was ended at its time, not at the end of its sleep");
    assert!(instance.logs().tail(20).iter().any(|line| line.contains("slow: over its time")), "{:?}", instance.logs().tail(20));
    instance.stop();
}

#[test]
fn a_job_ends_when_it_is_cancelled() {
    let rig = rig(test_limits());
    let dir = job_dir(&rig, "cancel");
    let instance = with_jobs(&rig, &dir, vec![job("slow", "sleep", When::AfterStart, 600)]);
    let began = Instant::now();
    let result = run_job(&instance, &instance.plan.run.jobs[0], Duration::from_secs(1), &|| began.elapsed() > Duration::from_millis(300));
    assert!(!result.ok() && !result.timed_out && result.note.contains("cancelled"), "{result:?}");
    assert!(began.elapsed() < Duration::from_secs(10));
    instance.stop();
}

#[test]
fn a_job_on_an_exclusive_folder_holds_every_place_of_the_gate() {
    let rig = rig(test_limits());
    let dir = job_dir(&rig, "gate");
    let instance = with_jobs(&rig, &dir, vec![job("hold", "hold", When::AfterStart, 20)]);
    assert_eq!(places_of(&instance), instance.gate().total(), "the folder db is exclusive in the test file");
    let running = Arc::clone(&instance);
    let thread = thread::spawn(move || run_job(&running, &running.plan.run.jobs[0], Duration::from_secs(1), &never));
    for _ in 0..200 {
        if dir.join("hold.started").exists() {
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
    assert!(dir.join("hold.started").exists());
    assert_eq!(instance.gate().free(), 0, "no request takes a place while the job runs");
    assert!(instance.gate().acquire(1, 10, Duration::from_millis(50)).is_err(), "a request waits for the job");
    let result = thread.join().unwrap();
    assert!(result.ok(), "{result:?}");
    assert!(dir.join("hold.ended").exists());
    assert_eq!(instance.gate().free(), instance.gate().total());
    instance.stop();
}

#[test]
fn a_job_that_finds_the_gate_taken_is_skipped_with_a_note() {
    let rig = rig(test_limits());
    let dir = job_dir(&rig, "busy");
    let instance = with_jobs(&rig, &dir, vec![job("ok", "ok", When::AfterStart, 1)]);
    let held = instance.gate().acquire(instance.gate().total(), 10, Duration::from_secs(1)).unwrap();
    let result = run_job(&instance, &instance.plan.run.jobs[0], Duration::from_secs(1), &never);
    assert!(result.skipped && !result.ok(), "{result:?}");
    assert!(result.note.contains("gate was not free"), "{result:?}");
    drop(held);
    assert!(!dir.join("ok.ran").exists());
    instance.stop();
}

#[test]
fn the_schedule_runs_after_start_once_and_every_job_on_its_clock_until_it_is_stopped() {
    let rig = rig(test_limits());
    let dir = job_dir(&rig, "clock");
    let instance = with_jobs(&rig, &dir, vec![job("once", "ok", When::AfterStart, 20), job("tick", "append", When::Every(1), 20)]);
    let schedule = Schedule::start(&instance, Duration::from_secs(1));
    let count = || std::fs::read_to_string(dir.join("count.txt")).map_or(0, |text| text.lines().count());
    for _ in 0..200 {
        if count() >= 2 {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(count() >= 2, "the job ran every second: {}", count());
    assert!(dir.join("ok.ran").exists(), "the after-start job ran");
    schedule.stop();
    thread::sleep(Duration::from_millis(1500));
    let after_stop = count();
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(count(), after_stop, "no job starts after the stop");
    assert_eq!(instance.state(), State::Ready);
    instance.stop();
}

#[test]
fn a_host_panic_fails_a_job_whose_engine_ended_with_zero_and_names_the_reason() {
    let reason = crate::host_panic::reason_in("wasmer host panic [0123456789abcdef0123456789abcdef]: panicked at lib/wasix/src/a.rs:1:2: boom", "0123456789abcdef0123456789abcdef");
    let failed = finished("cron".to_string(), Some(0), "exit code 0".to_string(), reason.clone());
    assert!(!failed.ok(), "{failed:?}");
    assert_eq!(failed.code, Some(crate::host_panic::PANIC_EXIT));
    assert_eq!(failed.note, "the engine panicked (host): panicked at lib/wasix/src/a.rs:1:2: boom (exit code 0)");
    let passed = finished("cron".to_string(), Some(0), "exit code 0".to_string(), None);
    assert!(passed.ok(), "{passed:?}");
    assert_eq!(passed.note, "exit code 0");
    let still_failed = finished("cron".to_string(), Some(3), "exit code 3".to_string(), None);
    assert_eq!((still_failed.code, still_failed.ok()), (Some(3), false));
    let both = finished("cron".to_string(), Some(3), "exit code 3".to_string(), reason);
    assert_eq!((both.code, both.ok()), (Some(3), false));
}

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

/// RED when a job goes on or begins while the files of its site are copied to another network, or when a change of the tables is cut for it.
#[test]
fn a_job_ends_when_its_site_goes_to_another_network_and_one_before_a_switch_runs_through() {
    let rig = rig(test_limits());
    let dir = job_dir(&rig, "leaves");
    let instance = with_jobs(&rig, &dir, vec![job("slow", "sleep", When::Every(600), 600), job("tables", "hold", When::BeforeSwitch, 20)]);
    let works = &instance.site.works;
    let run = |at: usize| {
        let running = Arc::clone(&instance);
        let thread = thread::spawn(move || run_job(&running, &running.plan.run.jobs[at], Duration::from_secs(1), &never));
        while works.wait_ended(Duration::ZERO) && !thread.is_finished() {
            thread::sleep(Duration::from_millis(5));
        }
        thread
    };
    let tables = run(1);
    assert_eq!(works.close(), Err("tables".to_string()));
    assert!(tables.join().unwrap().ok() && dir.join("hold.ended").exists());
    let (began, slow) = (Instant::now(), run(0));
    works.close().unwrap();
    let result = slow.join().unwrap();
    assert!(!result.ok() && !result.timed_out && result.note.contains("cancelled"), "{result:?}");
    assert!(works.wait_ended(Duration::ZERO) && began.elapsed() < Duration::from_secs(10));
    let result = run(0).join().unwrap();
    assert!(result.skipped && result.note.contains("copied to another network"), "{result:?}");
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

/// On the test servers of 22 December a WordPress on SQLite answered every request with 500 from the end of the first wp-cron on that made the
/// database longer, and its health check, which opens no database, called it healthy.
#[test]
fn a_job_that_makes_the_database_longer_has_the_app_started_anew_before_the_next_request() {
    let rig = rig(test_limits());
    let dir = job_dir(&rig, "grow");
    let instance = with_jobs(&rig, &dir, vec![job("grow", "grow", When::AfterStart, 20), job("ok", "ok", When::AfterStart, 20), job("before", "grow", When::BeforeSwitch, 20)]);
    let folder = instance.mounts().iter().find(|mount| mount.persist.as_ref().is_some_and(|persist| persist.exclusive)).unwrap().host.clone();
    std::fs::write(folder.join("site.sqlite"), [&b"SQLite format 3\0"[..], &[0u8; 4080]].concat()).unwrap();
    std::fs::write(dir.join("where.txt"), folder.join("site.sqlite").display().to_string()).unwrap();
    let run = |at: usize| assert!(run_job(&instance, &instance.plan.run.jobs[at], Duration::from_secs(1), &never).ok());
    let old = instance.port().unwrap();
    run(1);
    run(2);
    assert_eq!(instance.port(), Some(old), "a job that leaves the length alone, and one before a switch, start nothing");
    let asked = Arc::clone(&instance);
    let waits = thread::spawn(move || {
        while asked.state() != State::Starting {
            thread::sleep(Duration::from_millis(1));
        }
        let _request = asked.enter().expect("it is not sent away while the process is exchanged");
        let _place = asked.gate().acquire(1, 10, Duration::from_secs(30)).unwrap();
        asked.port()
    });
    run(0);
    let new = instance.port().expect("the new process is ready when the job gives its places back");
    assert_ne!(new, old);
    assert_eq!(waits.join().unwrap(), Some(new), "a request that waited for the job goes to the new process");
    assert!(instance.logs().tail(20).iter().any(|line| line.contains("the job grow changed the length of a database")), "{:?}", instance.logs().tail(20));
    instance.stop();
}

/// A job may run every 30 seconds, and one that makes the database longer each time must not count as an app that does not come up.
#[test]
fn an_app_that_is_started_anew_again_and_again_stays_ready_and_one_that_drains_is_left_alone() {
    let rig = rig(test_limits());
    let dir = job_dir(&rig, "often");
    let instance = with_jobs(&rig, &dir, vec![job("grow", "grow", When::AfterStart, 20)]);
    let folder = instance.mounts().iter().find(|mount| mount.persist.as_ref().is_some_and(|persist| persist.exclusive)).unwrap().host.clone();
    std::fs::write(folder.join("site.sqlite"), [&b"SQLite format 3\0"[..], &[0u8; 4080]].concat()).unwrap();
    std::fs::write(dir.join("where.txt"), folder.join("site.sqlite").display().to_string()).unwrap();
    // What a job leaves that is ended in the middle of a write: the new process would wait for it.
    let lock = folder.join("site.sqlite.lock");
    let began = Instant::now();
    for round in 0..6 {
        std::fs::create_dir(&lock).unwrap();
        instance.start_anew("a test", Duration::from_secs(20));
        assert!(instance.state() == State::Ready && !lock.exists(), "round {round}: {:?}", instance.logs().tail(20));
        assert!(run_job(&instance, &instance.plan.run.jobs[0], Duration::from_secs(1), &never).ok());
        assert_eq!(instance.state(), State::Ready, "round {round}: {:?}", instance.logs().tail(20));
    }
    assert!(began.elapsed() < Duration::from_secs(60), "twelve new starts within a minute");
    let request = instance.enter().unwrap();
    instance.drain(20);
    let pid = instance.view()["pid"].clone();
    instance.start_anew("a test", Duration::from_secs(5));
    assert_eq!((instance.state(), instance.view()["pid"].clone()), (State::Draining, pid), "the process that ends the last request goes on");
    drop(request);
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
    let schedule = Schedule::start(&instance, Duration::from_secs(1), None);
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

/// The state of the runner says of each job how its last run ended, and the one before a switch is not among them.
#[test]
fn the_view_says_how_the_last_run_of_each_job_ended() {
    let rig = rig(test_limits());
    let dir = job_dir(&rig, "stand");
    let jobs = vec![job("before", "ok", When::BeforeSwitch, 20), job("bad", "fail", When::Every(1), 20), job("good", "ok", When::Every(1), 20), job("daily", "ok", When::Every(86_400), 20)];
    let instance = with_jobs(&rig, &dir, jobs);
    let stands = || {
        let view = instance.view();
        view["jobs"].as_array().unwrap().iter().map(|row| (row["name"].as_str().unwrap().to_string(), row["last"].as_str().unwrap().to_string(), row["note"].as_str().unwrap().to_string())).collect::<Vec<_>>()
    };
    assert_eq!(stands().iter().map(|(name, last, _)| (name.as_str(), last.as_str())).collect::<Vec<_>>(), [("bad", "not-yet"), ("good", "not-yet"), ("daily", "not-yet")]);
    let schedule = Schedule::start(&instance, Duration::from_secs(1), None);
    let ran = |stands: &[(String, String, String)]| stands[0].1 == "failed" && stands[1].1 == "done";
    for _ in 0..200 {
        if ran(&stands()) {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let seen = stands();
    assert!(ran(&seen) && seen[0].2.contains("exit code 3") && seen[2].1 == "not-yet", "{seen:?}");
    schedule.hold(Duration::from_secs(60));
    for _ in 0..100 {
        if stands()[0].1 == "elsewhere" {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(stands()[0].1, "elsewhere", "another server runs it and says how it ends");
    schedule.stop();
    instance.stop();
}

/// The first job after the start fails, so the second never runs: both are named.
#[test]
fn a_job_that_never_ran_because_the_one_before_it_failed_says_so() {
    let rig = rig(test_limits());
    let dir = job_dir(&rig, "chain");
    let instance = with_jobs(&rig, &dir, vec![job("first", "fail", When::AfterStart, 20), job("second", "ok", When::AfterStart, 20)]);
    let schedule = Schedule::start(&instance, Duration::from_secs(1), None);
    let word = |at: usize| instance.view()["jobs"][at]["last"].as_str().unwrap().to_string();
    for _ in 0..200 {
        if word(1) != "not-yet" {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!((word(0).as_str(), word(1).as_str()), ("failed", "not-started"));
    assert!(!dir.join("ok.ran").exists());
    schedule.stop();
    instance.stop();
}

#[test]
fn a_paused_site_runs_no_job_and_the_ones_after_the_start_run_when_the_pause_is_over() {
    let rig = rig(test_limits());
    let dir = job_dir(&rig, "paused");
    let instance = with_jobs(&rig, &dir, vec![job("once", "ok", When::AfterStart, 20), job("tick", "append", When::Every(1), 20)]);
    let schedule = Schedule::start(&instance, Duration::from_secs(1), Some(Instant::now() + Duration::from_secs(300)));
    let count = || std::fs::read_to_string(dir.join("count.txt")).map_or(0, |text| text.lines().count());
    let until = |what: &str, done: &dyn Fn() -> bool| {
        for _ in 0..200 {
            if done() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("{what}");
    };
    thread::sleep(Duration::from_millis(2500));
    assert!(schedule.is_paused() && count() == 0 && !dir.join("ok.ran").exists(), "nothing ran");
    schedule.pause(None);
    until("the job after the start and the one on a clock run", &|| dir.join("ok.ran").exists() && count() >= 1);
    // a pause while it runs, which nobody says again
    schedule.pause(Some(Instant::now() + Duration::from_secs(4)));
    thread::sleep(Duration::from_millis(500));
    let before = count();
    thread::sleep(Duration::from_millis(2500));
    assert_eq!(count(), before, "no job on a clock runs");
    until("without another word it goes on", &|| count() > before);
    // the time of a pause that was held for another server is another one
    schedule.pause(Some(Instant::now() + Duration::from_secs(300)));
    schedule.hold(Duration::ZERO);
    assert!(schedule.is_paused());
    schedule.stop();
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

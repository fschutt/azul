use super::*;
use crate::{
    limits::Limits,
    testkit::{job, plan_full, rig, runner, test_limits, version_dir, Rig},
};

fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
    for _ in 0..600 {
        if condition() {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}

fn live_version(runner: &Arc<Runner>, rig: &Rig, version: u64, run_extra: &str) -> Arc<Instance> {
    runner.add(plan_full(rig, version, Mode::Live, "memory_mb = 64", run_extra, "")).unwrap();
    let instance = runner.lookup("blog.test", Some(version)).unwrap();
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    wait_until("the version to be live", || runner.state(Some("blog.test")).unwrap()["sites"]["blog.test"]["live"].as_u64() == Some(version));
    instance
}

#[test]
fn a_version_announced_as_live_starts_and_becomes_live_when_it_is_healthy() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    assert_eq!(runner.lookup("blog.test", None).unwrap_err().status, 503, "a site that is not announced");
    let first = live_version(&runner, &rig, 1, "");
    assert_eq!(Arc::as_ptr(&runner.lookup("blog.test", None).unwrap()), Arc::as_ptr(&first));
    let state = runner.state(None).unwrap();
    assert_eq!(state["sites"]["blog.test"]["versions"][0]["state"], "ready");
    assert_eq!(state["sites"]["blog.test"]["gate"]["places"], 1);
    assert_eq!(state["sites"]["blog.test"]["folders"][0]["name"], "db");
    assert_eq!(state["ports"]["leased"], 1);
    assert!(runner.logs("blog.test", 20).unwrap().iter().any(|line| line.contains("v1 announced as live")));
    runner.shutdown();
    assert_eq!(first.state(), State::Stopped);
    assert_eq!(rig.ctx.ports.leased(), 0);
}

#[test]
fn a_new_version_takes_over_and_the_old_one_drains_and_ends() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    let first = live_version(&runner, &rig, 1, "");
    let second = live_version(&runner, &rig, 2, "");
    assert_eq!(Arc::as_ptr(&runner.lookup("blog.test", None).unwrap()), Arc::as_ptr(&second));
    assert!(first.wait_ended(Duration::from_secs(20)), "the old version ended: {:?}", first.state());
    assert_eq!(first.state(), State::Stopped);
    assert!(runner.logs("blog.test", 50).unwrap().iter().any(|line| line.contains("v1 drains")));
    runner.sweep(false, Duration::ZERO);
    assert!(runner.lookup("blog.test", Some(1)).is_err(), "the ended version is forgotten");
    runner.shutdown();
}

/// The disk counts as nearly full here, whatever it has.
#[test]
fn an_app_over_its_quota_ends_when_the_disk_is_nearly_full_and_one_within_it_goes_on() {
    let rig = rig(Limits { stay_free_bytes: u64::MAX / 4, ..test_limits() });
    let runner = runner(&rig);
    let instance = live_version(&runner, &rig, 1, "");
    runner.keep_the_disk_free();
    thread::sleep(Duration::from_millis(300));
    assert_eq!(instance.state(), State::Ready, "its folder db is empty");
    std::fs::write(rig.ctx.home.join("mounts/blog.test/db/log"), vec![0u8; 3 * 1024 * 1024]).unwrap();
    wait_until("the end of the app", || matches!(instance.state(), State::Failed(_)));
    let State::Failed(why) = instance.state() else { panic!("{:?}", instance.state()) };
    assert!(why.contains("the folder db holds 3 MiB, its quota is 1 MiB"), "{why}");
    runner.shutdown();
}

/// With room on the disk the same app is told that its folder is full, and goes on.
#[test]
fn an_app_over_its_quota_goes_on_while_the_disk_has_room() {
    let rig = rig(Limits { stay_free_bytes: 0, ..test_limits() });
    let runner = runner(&rig);
    let instance = live_version(&runner, &rig, 1, "");
    std::fs::write(rig.ctx.home.join("mounts/blog.test/db/log"), vec![0u8; 3 * 1024 * 1024]).unwrap();
    runner.keep_the_disk_free();
    thread::sleep(Duration::from_millis(300));
    assert_eq!(instance.state(), State::Ready);
    runner.shutdown();
}

#[test]
fn a_version_with_overlap_leaves_the_old_one_running() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    let first = live_version(&runner, &rig, 1, "overlap = true");
    let second = live_version(&runner, &rig, 2, "overlap = true");
    thread::sleep(Duration::from_millis(500));
    assert_eq!((first.state(), second.state()), (State::Ready, State::Ready));
    assert!(runner.lookup("blog.test", Some(1)).is_ok(), "the proxy can still ask the old version");
    runner.stop_version("blog.test", 1).unwrap();
    assert!(first.wait_ended(Duration::from_secs(10)));
    runner.shutdown();
}

#[test]
fn a_candidate_waits_for_the_switch_call_and_a_version_that_is_not_ready_is_refused() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    let first = live_version(&runner, &rig, 1, "");
    runner.add(plan_full(&rig, 2, Mode::Candidate, "memory_mb = 64", "", "AZRUN_FAKE_APP_START_DELAY_MS = \"1500\"")).unwrap();
    let candidate = runner.lookup("blog.test", Some(2)).unwrap();
    let error = runner.switch("blog.test", 2).unwrap_err();
    assert_eq!((error.status, error.text.contains("is starting")), (409, true), "{error:?}");
    candidate.wait_ready(Duration::from_secs(30)).unwrap();
    thread::sleep(Duration::from_millis(300));
    assert_eq!(Arc::as_ptr(&runner.lookup("blog.test", None).unwrap()), Arc::as_ptr(&first), "a candidate does not become live by itself");
    runner.switch("blog.test", 2).unwrap();
    assert_eq!(Arc::as_ptr(&runner.lookup("blog.test", None).unwrap()), Arc::as_ptr(&candidate));
    assert_eq!(runner.switch("blog.test", 9).unwrap_err().status, 404);
    assert_eq!(runner.switch("other.test", 1).unwrap_err().status, 404);
    runner.shutdown();
}

#[test]
fn a_job_before_the_switch_that_fails_keeps_the_old_version_live() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    let first = live_version(&runner, &rig, 1, "");
    let dir = rig.scratch.path().join("jobs");
    std::fs::create_dir_all(&dir).unwrap();
    let mut plan = plan_full(&rig, 2, Mode::Candidate, "memory_mb = 64", "", &format!("AZRUN_FAKE_JOB_DIR = \"{}\"", dir.display()));
    plan.run.jobs = vec![job("snapshot", "fail", When::BeforeSwitch, 20)];
    runner.add(plan).unwrap();
    runner.lookup("blog.test", Some(2)).unwrap().wait_ready(Duration::from_secs(30)).unwrap();
    let error = runner.switch("blog.test", 2).unwrap_err();
    assert_eq!(error.status, 424, "{error:?}");
    assert!(error.text.contains("snapshot") && error.text.contains("stays"), "{error:?}");
    assert_eq!(Arc::as_ptr(&runner.lookup("blog.test", None).unwrap()), Arc::as_ptr(&first));
    assert_eq!(first.state(), State::Ready, "the old version was not drained");
    runner.shutdown();
}

#[test]
fn a_before_switch_job_that_ends_with_zero_runs_before_the_flip() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    let _first = live_version(&runner, &rig, 1, "");
    let dir = rig.scratch.path().join("jobs");
    std::fs::create_dir_all(&dir).unwrap();
    let mut plan = plan_full(&rig, 2, Mode::Candidate, "memory_mb = 64", "", &format!("AZRUN_FAKE_JOB_DIR = \"{}\"", dir.display()));
    plan.run.jobs = vec![job("snapshot", "ok", When::BeforeSwitch, 20)];
    runner.add(plan).unwrap();
    runner.lookup("blog.test", Some(2)).unwrap().wait_ready(Duration::from_secs(30)).unwrap();
    runner.switch("blog.test", 2).unwrap();
    assert!(dir.join("ok.ran").exists());
    runner.shutdown();
}

#[test]
fn a_site_that_is_paused_before_its_version_starts_runs_no_job_after_the_start() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    let dir = rig.scratch.path().join("jobs");
    std::fs::create_dir_all(&dir).unwrap();
    runner.pause_jobs("blog.test", 300);
    let mut plan = plan_full(&rig, 1, Mode::Live, "memory_mb = 64", "", &format!("AZRUN_FAKE_JOB_DIR = \"{}\"", dir.display()));
    plan.run.jobs = vec![job("once", "ok", When::AfterStart, 20)];
    runner.add(plan).unwrap();
    runner.lookup("blog.test", Some(1)).unwrap().wait_ready(Duration::from_secs(30)).unwrap();
    thread::sleep(Duration::from_millis(1500));
    assert!(!dir.join("ok.ran").exists(), "it is paused");
    runner.pause_jobs("blog.test", 0);
    wait_until("the job runs when the site goes on", || dir.join("ok.ran").exists());
    runner.shutdown();
}

#[test]
fn announcing_a_version_again_returns_it_and_the_same_number_with_other_files_is_refused() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    let first = live_version(&runner, &rig, 1, "");
    let again = runner.add(plan_full(&rig, 1, Mode::Live, "memory_mb = 64", "", "")).unwrap();
    assert_eq!(again["version"], 1);
    assert_eq!(runner.lookup("blog.test", Some(1)).unwrap().view()["pid"], first.view()["pid"], "the process was not started again");
    let other = version_dir(&rig, 7, "memory_mb = 64", "", "");
    let mut plan = plan_full(&rig, 1, Mode::Live, "memory_mb = 64", "", "");
    plan.dir = other;
    let error = runner.add(plan).unwrap_err();
    assert_eq!(error.status, 409, "{error:?}");
    assert!(error.text.contains("one set of files"), "{error:?}");
    runner.shutdown();
}

#[test]
fn a_site_runs_two_versions_at_most_and_the_runner_as_many_as_its_limit() {
    let rig = rig(Limits { instances: 3, ..test_limits() });
    let runner = runner(&rig);
    live_version(&runner, &rig, 1, "overlap = true");
    live_version(&runner, &rig, 2, "overlap = true");
    let error = runner.add(plan_full(&rig, 3, Mode::Candidate, "memory_mb = 64", "", "")).unwrap_err();
    assert_eq!(error.status, 429, "{error:?}");
    assert!(error.text.contains("already runs 2 versions and the most is 2"), "{error:?}");
    let one = runner.lookup("blog.test", Some(1)).unwrap();
    runner.stop_version("blog.test", 1).unwrap();
    assert!(one.wait_ended(Duration::from_secs(10)));
    runner.add(plan_full(&rig, 3, Mode::Candidate, "memory_mb = 64", "", "")).unwrap();
    runner.shutdown();
}

#[test]
fn stop_and_restart_calls_act_on_one_version() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    let first = live_version(&runner, &rig, 1, "");
    let pid = first.view()["pid"].as_u64().unwrap();
    runner.restart_version("blog.test", 1).unwrap();
    wait_until("the restart", || first.view()["restarts"].as_u64().unwrap_or(0) >= 1 && first.state() == State::Ready);
    assert_ne!(first.view()["pid"].as_u64().unwrap(), pid);
    assert_eq!(runner.restart_version("blog.test", 5).unwrap_err().status, 404);
    runner.stop_version("blog.test", 1).unwrap();
    assert!(first.wait_ended(Duration::from_secs(10)));
    let refusal = runner.lookup("blog.test", None).map(|_| ()).unwrap_err();
    assert_eq!(refusal.status, 503, "no version is live after the stop: {refusal:?}");
    assert_eq!(runner.stop_version("other.test", 1).unwrap_err().status, 404);
    runner.shutdown();
}

#[test]
fn a_preview_runs_on_its_own_copy_and_ends_when_nobody_asks_for_it() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    let live = live_version(&runner, &rig, 1, "");
    std::fs::write(live.mounts().iter().find(|path| path.persist.is_some()).unwrap().host.join("data.txt"), "live data").unwrap();
    runner.add(plan_full(&rig, 2, Mode::Preview, "memory_mb = 64", "", "")).unwrap();
    let preview = runner.lookup("blog.test", Some(2)).unwrap();
    preview.wait_ready(Duration::from_secs(30)).unwrap();
    let folder = crate::mounts::preview_folder(&rig.ctx.home, "blog.test", 2, "db");
    assert_eq!(std::fs::read_to_string(folder.join("data.txt")).unwrap(), "live data", "the preview works on a copy");
    assert_eq!(Arc::as_ptr(&runner.lookup("blog.test", None).unwrap()), Arc::as_ptr(&live), "a preview is not the live version");
    runner.sweep(false, Duration::ZERO);
    assert!(preview.wait_ended(Duration::from_secs(10)), "{:?}", preview.state());
    runner.sweep(false, Duration::ZERO);
    assert!(runner.lookup("blog.test", Some(2)).is_err());
    assert!(!folder.exists(), "the copy is thrown away");
    assert_eq!(live.state(), State::Ready);
    runner.shutdown();
}

/// A machine that starts anew: the proxy announces the live version and right behind it the one of a preview link. The live one is not
/// ready yet, and the preview worked on its database.
#[test]
fn a_preview_beside_a_live_version_that_is_still_starting_gets_its_own_copy() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    let live = crate::mounts::live_folder(&rig.ctx.home, "blog.test", "db", 1, false);
    std::fs::create_dir_all(&live).unwrap();
    std::fs::write(live.join("data.txt"), "from before the restart").unwrap();
    runner.add(plan_full(&rig, 1, Mode::Live, "memory_mb = 64", "", "")).unwrap();
    runner.add(plan_full(&rig, 2, Mode::Preview, "memory_mb = 64", "", "")).unwrap();
    let host = |version: u64| runner.lookup("blog.test", Some(version)).unwrap().mounts().iter().find(|path| path.persist.is_some()).unwrap().host.clone();
    assert_eq!((host(1), host(2)), (live, crate::mounts::preview_folder(&rig.ctx.home, "blog.test", 2, "db")));
    assert_eq!(std::fs::read_to_string(host(2).join("data.txt")).unwrap(), "from before the restart");
    runner.shutdown();
}

/// The persistent folder that a version works on; `None` while the version is not there.
fn folder_of(runner: &Arc<Runner>, version: u64) -> Option<std::path::PathBuf> {
    let instance = runner.lookup("blog.test", Some(version)).ok()?;
    let found = instance.mounts().iter().find(|path| path.persist.is_some()).map(|path| path.host.clone());
    found
}

/// The owner looks at version 2 behind its link and lets it go live, or gives it a share: it worked on the copy of the preview from then on, and
/// what visitors wrote was thrown away with the copy.
#[test]
fn a_preview_that_goes_live_or_gets_a_share_starts_anew_on_the_folders_of_the_site() {
    for way in ["switch", "live", "share"] {
        let rig = rig(test_limits());
        let runner = runner(&rig);
        let first = live_version(&runner, &rig, 1, "");
        let site = folder_of(&runner, 1).unwrap();
        std::fs::write(site.join("data.txt"), "live data").unwrap();
        runner.add(plan_full(&rig, 2, Mode::Preview, "memory_mb = 64", "", "")).unwrap();
        runner.lookup("blog.test", Some(2)).unwrap().wait_ready(Duration::from_secs(30)).unwrap();
        let own = folder_of(&runner, 2).unwrap();
        assert_ne!(own, site);
        std::fs::write(own.join("data.txt"), "tried in the preview").unwrap();
        let view = &runner.state(Some("blog.test")).unwrap()["sites"]["blog.test"]["versions"].clone();
        assert_eq!((view[0]["own_folders"].as_bool(), view[1]["own_folders"].as_bool()), (Some(false), Some(true)), "{view}");
        // Said more than once, as the proxy does.
        for _ in 0..3 {
            match way {
                "switch" => drop(runner.switch("blog.test", 2)),
                "live" => drop(runner.add(plan_full(&rig, 2, Mode::Live, "memory_mb = 64", "", "")).unwrap()),
                _ => drop(runner.add(plan_full(&rig, 2, Mode::Candidate, "memory_mb = 64", "", "")).unwrap()),
            }
        }
        wait_until("version 2 to work on the folders of the site", || folder_of(&runner, 2).as_ref() == Some(&site));
        runner.lookup("blog.test", Some(2)).unwrap().wait_ready(Duration::from_secs(30)).unwrap();
        if way == "share" {
            assert_eq!(first.state(), State::Ready, "the live version stays");
        } else {
            wait_until("version 2 to be live", || runner.state(Some("blog.test")).unwrap()["sites"]["blog.test"]["live"].as_u64() == Some(2));
        }
        assert_eq!(std::fs::read_to_string(site.join("data.txt")).unwrap(), "live data", "{way}: the site keeps its data, and not what was tried");
        wait_until("the copy to be gone", || !own.exists());
        runner.shutdown();
    }
}

/// The other way round: a version that had a share is a preview again (the share is 0, the link is on), and so is the version of an installer
/// when another one has gone live: neither goes on writing into the site.
#[test]
fn a_version_that_is_a_preview_again_leaves_the_folders_of_the_site() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    live_version(&runner, &rig, 1, "");
    let site = folder_of(&runner, 1).unwrap();
    runner.add(plan_full(&rig, 2, Mode::Candidate, "memory_mb = 64", "", "")).unwrap();
    runner.lookup("blog.test", Some(2)).unwrap().wait_ready(Duration::from_secs(30)).unwrap();
    assert_eq!(folder_of(&runner, 2).unwrap(), site);
    runner.add(plan_full(&rig, 2, Mode::Preview, "memory_mb = 64", "", "")).unwrap();
    wait_until("version 2 to have folders of its own", || folder_of(&runner, 2).is_some_and(|folder| folder != site));
    // The live version is never taken from its folders by a call that names it a preview.
    runner.add(plan_full(&rig, 1, Mode::Preview, "memory_mb = 64", "", "")).unwrap();
    assert_eq!(folder_of(&runner, 1).unwrap(), site);
    assert!(!runner.lookup("blog.test", Some(1)).unwrap().is_stopping());
    runner.shutdown();
}

fn site_of(runner: &Arc<Runner>) -> Value {
    runner.state(Some("blog.test")).unwrap()["sites"]["blog.test"].clone()
}

fn entry_of(site: &Value, version: u64) -> Option<Value> {
    site["versions"].as_array().unwrap().iter().find(|entry| entry["version"].as_u64() == Some(version)).cloned()
}

/// As the template of WordPress: a job before the switch that takes a second.
fn plan_with_a_long_job(rig: &Rig, mode: Mode, dir: &std::path::Path) -> Plan {
    let mut plan = plan_full(rig, 2, mode, "memory_mb = 64", "", &format!("AZRUN_FAKE_JOB_DIR = \"{}\"", dir.display()));
    plan.run.jobs = vec![job("count", "append", When::BeforeSwitch, 20), job("snapshot", "hold", When::BeforeSwitch, 20)];
    plan
}

/// The runner switches by itself when a live version is ready, and the proxy, which looks once a second, asks for the switch while the job runs.
/// The second of the two found its own version live, drained it as the old one, and the site was down until the next look.
#[test]
fn a_switch_that_is_asked_for_twice_happens_once_and_leaves_the_version_up() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    live_version(&runner, &rig, 1, "");
    let dir = rig.scratch.path().join("jobs");
    std::fs::create_dir_all(&dir).unwrap();
    runner.add(plan_with_a_long_job(&rig, Mode::Live, &dir)).unwrap();
    let second = runner.lookup("blog.test", Some(2)).unwrap();
    second.wait_ready(Duration::from_secs(30)).unwrap();
    wait_until("the job to run", || dir.join("hold.started").exists());
    assert_eq!(site_of(&runner)["live"], 1, "the old version answers while the job runs");
    runner.switch("blog.test", 2).unwrap();
    assert_eq!(site_of(&runner)["live"], 2, "the call returns when the version is live");
    assert_eq!(std::fs::read_to_string(dir.join("count.txt")).unwrap(), "x\n", "the jobs run once");
    let lives = runner.logs("blog.test", 200).unwrap().iter().filter(|line| line.ends_with("v2 is live")).count();
    assert_eq!(lives, 1, "{:?}", runner.logs("blog.test", 200).unwrap());
    thread::sleep(Duration::from_secs(2));
    assert_eq!((site_of(&runner)["live"].as_u64(), second.state()), (Some(2), State::Ready));
    runner.shutdown();
}

/// RED when a site goes to another network between the jobs of a switch and the switch: the tables would be those of the new version, and the old one would be live.
#[test]
fn a_site_does_not_leave_its_network_in_the_middle_of_a_switch() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    live_version(&runner, &rig, 1, "");
    let dir = rig.scratch.path().join("jobs");
    std::fs::create_dir_all(&dir).unwrap();
    runner.add(plan_with_a_long_job(&rig, Mode::Live, &dir)).unwrap();
    wait_until("the job to run", || dir.join("hold.started").exists());
    assert_eq!(runner.leaves("blog.test", Duration::from_secs(20)), Left::RunsThrough("the switch to v2".to_string()));
    wait_until("the version to be live", || site_of(&runner)["live"] == 2);
    assert!(dir.join("hold.ended").exists());
    wait_until("the site to leave", || runner.leaves("blog.test", Duration::from_secs(20)) == Left::Ended);
    assert_eq!(runner.add(plan_with_a_long_job(&rig, Mode::Live, &dir)).unwrap_err().status, 409);
    runner.stays("blog.test");
    live_version(&runner, &rig, 3, "");
    runner.shutdown();
}

/// The same for a preview that goes live, announced by a proxy that looks again and again.
#[test]
fn a_preview_that_goes_live_stays_up_however_often_the_proxy_asks() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    live_version(&runner, &rig, 1, "");
    let dir = rig.scratch.path().join("jobs");
    std::fs::create_dir_all(&dir).unwrap();
    runner.add(plan_with_a_long_job(&rig, Mode::Preview, &dir)).unwrap();
    runner.lookup("blog.test", Some(2)).unwrap().wait_ready(Duration::from_secs(30)).unwrap();
    wait_until("version 2 to be live", || {
        let site = site_of(&runner);
        assert!(runner.lookup("blog.test", None).is_ok_and(|live| live.state() == State::Ready), "one of the two answers all the time: {site}");
        let have = entry_of(&site, 2);
        let own = have.as_ref().and_then(|entry| entry["own_folders"].as_bool());
        match have.as_ref().and_then(|entry| entry["state"].as_str()) {
            Some("starting" | "ready") if own == Some(true) => drop(runner.add(plan_with_a_long_job(&rig, Mode::Live, &dir))),
            Some("starting" | "draining") => {}
            Some("ready") if site["live"].as_u64() == Some(2) => return true,
            Some("ready") => drop(runner.switch("blog.test", 2)),
            _ => drop(runner.add(plan_with_a_long_job(&rig, Mode::Live, &dir))),
        }
        false
    });
    thread::sleep(Duration::from_secs(2));
    let site = site_of(&runner);
    assert_eq!((site["live"].as_u64(), entry_of(&site, 2).unwrap()["state"].as_str()), (Some(2), Some("ready")), "{site}");
    runner.shutdown();
}

/// The owner calls version 2 live and takes that back before it is ready: it does not go live by itself then.
#[test]
fn a_version_that_is_no_longer_called_live_does_not_go_live_when_it_is_ready() {
    for mode in [Mode::Candidate, Mode::Preview] {
        let rig = rig(test_limits());
        let runner = runner(&rig);
        live_version(&runner, &rig, 1, "");
        let plan = |mode: Mode| plan_full(&rig, 2, mode, "memory_mb = 64", "", "AZRUN_FAKE_APP_START_DELAY_MS = \"700\"");
        runner.add(plan(Mode::Live)).unwrap();
        assert_eq!(site_of(&runner)["wanted_live"], 2);
        runner.add(plan(mode)).unwrap();
        assert!(site_of(&runner)["wanted_live"].is_null());
        wait_until("version 2 to be ready", || entry_of(&site_of(&runner), 2).is_some_and(|entry| entry["state"] == "ready" && entry["own_folders"].as_bool() == Some(mode == Mode::Preview)));
        thread::sleep(Duration::from_millis(500));
        assert_eq!(site_of(&runner)["live"], 1, "{mode:?}");
        runner.shutdown();
    }
}

/// The owner lets a preview go live and takes it back at once: it comes back as the preview it was.
#[test]
fn a_preview_that_goes_live_and_is_a_preview_again_at_once_comes_back_as_one() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    live_version(&runner, &rig, 1, "");
    let plan = |mode: Mode| plan_full(&rig, 2, mode, "memory_mb = 64", "", "");
    runner.add(plan(Mode::Preview)).unwrap();
    let before = runner.lookup("blog.test", Some(2)).unwrap();
    before.wait_ready(Duration::from_secs(30)).unwrap();
    runner.add(plan(Mode::Live)).unwrap();
    runner.add(plan(Mode::Preview)).unwrap();
    assert!(before.wait_ended(Duration::from_secs(30)));
    wait_until("version 2 to be back", || entry_of(&site_of(&runner), 2).is_some_and(|entry| entry["state"] == "ready"));
    let site = site_of(&runner);
    assert_eq!((site["live"].as_u64(), entry_of(&site, 2).unwrap()["own_folders"].as_bool()), (Some(1), Some(true)), "{site}");
    runner.shutdown();
}

/// A version that is stopped by a call while it ends to start anew stays away.
#[test]
fn a_version_that_is_stopped_while_it_starts_anew_does_not_come_back() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    live_version(&runner, &rig, 1, "");
    let plan = |mode: Mode| plan_full(&rig, 2, mode, "memory_mb = 64", "", "");
    runner.add(plan(Mode::Preview)).unwrap();
    let second = runner.lookup("blog.test", Some(2)).unwrap();
    second.wait_ready(Duration::from_secs(30)).unwrap();
    runner.add(plan(Mode::Live)).unwrap();
    let _ = runner.stop_version("blog.test", 2);
    assert!(second.wait_ended(Duration::from_secs(30)));
    let away = || entry_of(&site_of(&runner), 2).is_none_or(|entry| entry["state"] == "stopped");
    wait_until("version 2 to be gone", away);
    thread::sleep(Duration::from_millis(500));
    assert!(away() && site_of(&runner)["live"] == 1, "{}", site_of(&runner));
    runner.shutdown();
}

/// The look of the proxy that sees the new version live stops the one before, which drains already: a request that runs in it comes to its end.
#[test]
fn a_call_that_stops_a_version_that_drains_cuts_no_request_off() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    let first = live_version(&runner, &rig, 1, "");
    let request = first.enter().unwrap();
    live_version(&runner, &rig, 2, "");
    wait_until("version 1 to drain", || first.state() == State::Draining);
    assert_eq!(runner.stop_version("blog.test", 1).unwrap()["state"], "draining");
    thread::sleep(Duration::from_millis(300));
    assert!(!first.is_stopping() && first.state() == State::Draining);
    drop(request);
    assert!(first.wait_ended(Duration::from_secs(20)), "{:?}", first.state());
    runner.shutdown();
}

/// Before there is a live version the installer runs behind a preview link, and what it writes is the site.
#[test]
fn a_preview_of_a_site_that_was_never_live_works_on_the_folders_that_stay() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    runner.add(plan_full(&rig, 1, Mode::Preview, "memory_mb = 64", "", "")).unwrap();
    let preview = runner.lookup("blog.test", Some(1)).unwrap();
    let host = preview.mounts().iter().find(|path| path.persist.is_some()).unwrap().host.clone();
    assert_eq!(host, crate::mounts::live_folder(&rig.ctx.home, "blog.test", "db", 1, false));
    runner.shutdown();
}

/// A preview that a deploy key brought is no version of the site: it gets no folder that the site will live on.
#[test]
fn a_preview_beside_a_site_that_was_never_live_keeps_off_the_folders_that_stay() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    let mut plan = plan_full(&rig, 1, Mode::Preview, "memory_mb = 64", "", "");
    plan.apart = true;
    runner.add(plan).unwrap();
    let preview = runner.lookup("blog.test", Some(1)).unwrap();
    let stays = crate::mounts::live_folder(&rig.ctx.home, "blog.test", "db", 1, false);
    assert!(preview.mounts().iter().all(|path| path.host != stays));
    runner.shutdown();
}

#[test]
fn the_state_and_the_log_of_an_unknown_site_are_404() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    assert_eq!(runner.state(Some("nobody.test")).unwrap_err().status, 404);
    assert_eq!(runner.logs("nobody.test", 5).unwrap_err().status, 404);
    assert_eq!(runner.state(None).unwrap()["sites"], serde_json::json!({}));
    runner.shutdown();
}

#[test]
fn a_folder_that_is_no_version_is_refused_with_a_sentence() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    let dir = rig.scratch.path().join("empty");
    std::fs::create_dir_all(&dir).unwrap();
    let error = runner.announce(&Announce { site: "blog.test".to_string(), version: 1, dir, mode: Mode::Live, secrets: vec![], relay: None, outside: None, apart: false }).unwrap_err();
    assert_eq!(error.status, 400, "{error:?}");
    assert!(error.text.contains("sdt.toml"), "{error:?}");
    runner.shutdown();
}

/// The uploads of a site are some gigabytes, and a preview gets a copy of them. The pages of all sites waited for the copy, and so did the question
/// of systemd whether the runner works.
#[test]
fn while_the_folders_of_a_preview_are_copied_everybody_else_is_served_and_the_preview_is_starting() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    let live = live_version(&runner, &rig, 1, "");
    locked(&runner.sites).get_mut("blog.test").unwrap().copying.insert(2, "/versions/2".into());
    let copying = Copying { runner: &runner, site: "blog.test", version: 2 };
    let view = runner.state(None).unwrap()["sites"]["blog.test"]["versions"].clone();
    assert_eq!((view[0]["state"].as_str(), view[1]["version"].as_u64(), view[1]["state"].as_str()), (Some("ready"), Some(2), Some("starting")));
    assert_eq!(Arc::as_ptr(&runner.lookup("blog.test", None).unwrap()), Arc::as_ptr(&live));
    let visitor = runner.lookup("blog.test", Some(2)).map(|_| ()).unwrap_err();
    assert_eq!((visitor.status, visitor.app), (503, Stands::Starting), "a visitor of the preview waits, as at any start");
    thread::scope(|scope| {
        let stop = scope.spawn(|| runner.stop_version("blog.test", 2));
        thread::sleep(Duration::from_millis(200));
        assert!(!stop.is_finished(), "a call about the preview waits for it");
        drop(copying.over());
        assert_eq!(stop.join().unwrap().unwrap_err().status, 404);
    });
    // A copy that does not come to its end leaves nothing behind.
    std::fs::write(live.mounts().iter().find(|path| path.persist.is_some()).unwrap().host.join("large"), vec![0u8; 2 << 20]).unwrap();
    let error = runner.add(plan_full(&rig, 2, Mode::Preview, "memory_mb = 64", "", "")).unwrap_err();
    assert!(error.status == 500 && error.text.contains("stops here"), "{error:?}");
    assert!(locked(&runner.sites)["blog.test"].copying.is_empty());
    assert!(!rig.ctx.home.join("previews/blog.test/v2").exists(), "what was copied until then takes room on a disk that may be full");
    runner.shutdown();
}

/// The files of a site go to another network while the folders of its preview are copied, which takes minutes. The preview would work here on a site
/// that is somewhere else.
#[test]
fn a_preview_does_not_start_in_a_network_that_its_site_left_while_it_was_copied() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    let live = live_version(&runner, &rig, 1, "");
    let folder = live.mounts().iter().find(|path| path.persist.is_some()).unwrap().host.clone();
    for number in 0..300 {
        std::fs::write(folder.join(format!("{number}.txt")), b"x").unwrap();
    }
    let preview = plan_full(&rig, 2, Mode::Preview, "memory_mb = 64", "", "");
    let error = thread::scope(|scope| {
        let start = scope.spawn(|| runner.add(preview));
        loop {
            let sites = locked(&runner.sites);
            if sites["blog.test"].copying.contains_key(&2) {
                // While this lock is held the copy is not over for the runner.
                locked(&runner.leaving).insert("blog.test".to_string());
                break;
            }
            drop(sites);
            assert!(!start.is_finished(), "the copy was over before anybody saw it");
            thread::yield_now();
        }
        start.join().unwrap().unwrap_err()
    });
    assert_eq!(error.status, 409, "{error:?}");
    assert!(!rig.ctx.home.join("previews/blog.test/v2").exists(), "nothing of the copy stays");
    assert!(!locked(&runner.sites)["blog.test"].versions.contains_key(&2));
    runner.shutdown();
}

#[test]
fn no_files_come_to_a_site_while_a_preview_is_copied_from_its_folders() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    let live = live_version(&runner, &rig, 1, "");
    runner.stop_version("blog.test", 1).unwrap();
    assert!(live.wait_ended(Duration::from_secs(20)));
    locked(&runner.sites).get_mut("blog.test").unwrap().copying.insert(2, "/versions/2".into());
    assert!(!runner.keeps_out("blog.test") && locked(&runner.leaving).is_empty());
    locked(&runner.sites).get_mut("blog.test").unwrap().copying.clear();
    assert!(runner.keeps_out("blog.test"));
    runner.shutdown();
}

#[test]
fn a_version_that_gets_no_place_is_refused_before_anything_is_copied_for_it() {
    let rig = rig(Limits { instances: 1, ..test_limits() });
    let runner = runner(&rig);
    let live = live_version(&runner, &rig, 1, "");
    let error = runner.add(plan_full(&rig, 2, Mode::Preview, "memory_mb = 64", "", "")).unwrap_err();
    assert!(error.status == 429 && error.text.contains("runs 1 versions"), "{error:?}");
    assert!(!rig.ctx.home.join("previews").exists());
    assert!(live.is_running());
    runner.shutdown();
}

#[test]
fn a_place_counts_from_the_moment_it_is_taken_until_it_is_given_back() {
    let census = crate::instance::Census::default();
    let first = census.place(1, |taken| taken).unwrap();
    assert_eq!(census.place(1, |taken| taken).map(drop), Err(1), "a version that is about to start counts");
    drop(first);
    let second = census.place(1, |taken| taken).unwrap();
    assert_eq!(second.start(|| Err("it does not start")).err(), Some("it does not start"));
    assert!(census.place(1, |taken| taken).is_ok());
}

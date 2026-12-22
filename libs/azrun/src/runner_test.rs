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
    let error = runner.announce(&Announce { site: "blog.test".to_string(), version: 1, dir, mode: Mode::Live, secrets: vec![], relay_socket: None }).unwrap_err();
    assert_eq!(error.status, 400, "{error:?}");
    assert!(error.text.contains("sdt.toml"), "{error:?}");
    runner.shutdown();
}

/// Review: a preview beside a live version (it has a copy) is made the live one, as the proxy does at 100 percent (`switch`, the state is ready).
#[test]
fn review_a_preview_that_goes_live_works_on_the_live_folders() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    let first = live_version(&runner, &rig, 1, "");
    let folder = first.mounts().iter().find(|path| path.persist.is_some()).unwrap().host.clone();
    std::fs::write(folder.join("data.txt"), "live data").unwrap();
    runner.add(plan_full(&rig, 2, Mode::Preview, "memory_mb = 64", "", "")).unwrap();
    runner.lookup("blog.test", Some(2)).unwrap().wait_ready(Duration::from_secs(30)).unwrap();
    runner.switch("blog.test", 2).unwrap();
    std::thread::sleep(Duration::from_secs(3));
    let live = runner.lookup("blog.test", None).unwrap();
    let host = live.mounts().iter().find(|path| path.persist.is_some()).unwrap().host.clone();
    println!("REVIEW switch: version {} is live in the runner and writes to {}", live.plan.version, host.display());
    runner.shutdown();
    assert_eq!(host, folder);
}

/// Review: the same version announced as a candidate (a share) while its preview runs.
#[test]
fn review_a_preview_that_gets_a_share_works_on_the_live_folders() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    let first = live_version(&runner, &rig, 1, "");
    let folder = first.mounts().iter().find(|path| path.persist.is_some()).unwrap().host.clone();
    runner.add(plan_full(&rig, 2, Mode::Preview, "memory_mb = 64", "", "")).unwrap();
    runner.lookup("blog.test", Some(2)).unwrap().wait_ready(Duration::from_secs(30)).unwrap();
    runner.add(plan_full(&rig, 2, Mode::Candidate, "memory_mb = 64", "", "")).unwrap();
    let shared = runner.lookup("blog.test", Some(2)).unwrap();
    let host = shared.mounts().iter().find(|path| path.persist.is_some()).unwrap().host.clone();
    println!("REVIEW share: version 2 answers its share and writes to {}", host.display());
    runner.shutdown();
    assert_eq!(host, folder);
}

fn review_plan(rig: &Rig, version: u64, mode: Mode, dir: &std::path::Path) -> crate::plan::Plan {
    let mut plan = plan_full(rig, version, mode, "memory_mb = 64", "", &format!("AZRUN_FAKE_JOB_DIR = \"{}\"", dir.display()));
    // As the db-snapshot of the WordPress template: a job before the switch that takes a second.
    plan.run.jobs = vec![job("snapshot", "hold", When::BeforeSwitch, 20)];
    plan
}

fn review_report(runner: &Arc<Runner>, what: &str) -> (Option<u64>, String) {
    let state = runner.state(Some("blog.test")).unwrap();
    let site = &state["sites"]["blog.test"];
    let version = site["versions"].as_array().unwrap().iter().find(|entry| entry["version"] == 2).map_or("gone".to_string(), |entry| entry["state"].as_str().unwrap().to_string());
    println!("REVIEW {what}: live={} version 2 is {version}", site["live"]);
    (site["live"].as_u64(), version)
}

/// The runner switches by itself when a live version is ready, and the proxy, which looks once a second, asks for the switch while the job runs.
#[test]
fn review_a_switch_asked_while_the_first_one_runs_its_job_leaves_the_version_up() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    live_version(&runner, &rig, 1, "");
    let dir = rig.scratch.path().join("jobs");
    std::fs::create_dir_all(&dir).unwrap();
    runner.add(review_plan(&rig, 2, Mode::Live, &dir)).unwrap();
    runner.lookup("blog.test", Some(2)).unwrap().wait_ready(Duration::from_secs(30)).unwrap();
    wait_until("the job to run", || dir.join("hold.started").exists());
    println!("REVIEW second switch: {:?}", runner.switch("blog.test", 2).map(|_| "ok").map_err(|error| error.text));
    review_report(&runner, "right after both switches");
    std::thread::sleep(Duration::from_secs(4));
    let after = review_report(&runner, "four seconds later");
    for line in runner.logs("blog.test", 40).unwrap().iter().filter(|line| line.contains("drain") || line.contains("live")) { println!("REVIEW log {line}"); }
    runner.shutdown();
    assert_eq!(after, (Some(2), "ready".to_string()));
}

/// The preview that goes live, announced by a proxy that looks again and again, as `pass` does.
#[test]
fn review_a_preview_that_goes_live_under_a_proxy_that_asks_again_stays_up() {
    let rig = rig(test_limits());
    let runner = runner(&rig);
    live_version(&runner, &rig, 1, "");
    let dir = rig.scratch.path().join("jobs");
    std::fs::create_dir_all(&dir).unwrap();
    runner.add(review_plan(&rig, 2, Mode::Preview, &dir)).unwrap();
    runner.lookup("blog.test", Some(2)).unwrap().wait_ready(Duration::from_secs(30)).unwrap();
    for _ in 0..200 {
        let state = runner.state(Some("blog.test")).unwrap();
        let site = &state["sites"]["blog.test"];
        let have = site["versions"].as_array().unwrap().iter().find(|entry| entry["version"] == 2).cloned();
        let word = have.as_ref().and_then(|entry| entry["state"].as_str().map(str::to_string));
        let own = have.as_ref().and_then(|entry| entry["own_folders"].as_bool());
        match word.as_deref() {
            Some("starting" | "ready") if own == Some(true) => drop(runner.add(review_plan(&rig, 2, Mode::Live, &dir))),
            Some("starting" | "draining") => {}
            Some("ready") => {
                if site["live"].as_u64() == Some(2) { break; }
                drop(runner.switch("blog.test", 2));
            }
            _ => drop(runner.add(review_plan(&rig, 2, Mode::Live, &dir))),
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    review_report(&runner, "the proxy sees version 2 live");
    std::thread::sleep(Duration::from_secs(4));
    let after = review_report(&runner, "four seconds later");
    for line in runner.logs("blog.test", 60).unwrap().iter().filter(|line| line.contains("drain") || line.contains("live") || line.contains("anew")) { println!("REVIEW log {line}"); }
    runner.shutdown();
    assert_eq!(after, (Some(2), "ready".to_string()));
}

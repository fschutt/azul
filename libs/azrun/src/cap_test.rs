use super::*;
use crate::{
    instance::State,
    testkit::{plan, rig, start, test_limits, with_caps, Scratch},
};

fn limits(memory_mb: u64, site_memory_mb: Option<u64>) -> RunLimits {
    RunLimits { memory_mb, site_memory_mb, ..RunLimits::default() }
}

#[test]
fn a_cap_never_lies_below_the_gentle_limit_that_it_stands_behind() {
    for memory in [64, 512, 1024, 4096] {
        for site in [None, Some(512), Some(4096), Some(40_000)] {
            for service in [None, Some(900), Some(8000), Some(60_000)] {
                let of = Allowance::of(&limits(memory, site), service);
                assert!(of.process < of.process_cap && of.process_cap <= of.start_cap, "{of:?}");
                assert_eq!(of.site, site.into_iter().chain(service).min(), "{of:?}");
                assert_eq!(of.app_cap.is_some(), of.site.is_some(), "{of:?}");
                if let (Some(gentle), Some(cap)) = (of.site, of.app_cap) {
                    assert!(cap >= gentle && cap >= of.start_cap, "{of:?}");
                    assert!(service.is_none_or(|service| cap <= service.max(of.start_cap)), "one app never takes what all may take: {of:?}");
                }
            }
        }
    }
    assert_eq!(Allowance::of(&limits(1024, Some(4096)), Some(17_694)), Allowance { process: 1024, process_cap: 1536, start_cap: 1536, site: Some(4096), app_cap: Some(6144) });
}

#[test]
fn every_standing_has_a_word_of_its_own_and_says_whether_the_cap_is_in_force() {
    for standing in Standing::ALL {
        assert_eq!(Standing::of_word(standing.word()), Some(standing));
        assert_eq!(standing.sentence().to_lowercase().starts_with("not in force"), standing != Standing::InForce);
    }
    assert_eq!(Standing::of_word("in force"), None);
}

#[test]
fn a_runner_that_no_service_or_an_older_one_started_has_no_caps() {
    let of = |set: &[(&str, &str)]| {
        let set: Vec<(String, String)> = set.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect();
        let (caps, refused) = Caps::take(&|name| set.iter().find(|(known, _)| known == name).map(|(_, value)| value.clone()));
        assert!(refused.is_none() && caps.app(&caps.allowance(&limits(64, None))).unwrap().is_none());
        caps.standing()
    };
    assert_eq!([of(&[]), of(&[("INVOCATION_ID", "ab")]), of(&[("INVOCATION_ID", "ab"), ("AZRUN_UNIT", "2")])], [Standing::ByHand, Standing::OlderUnit, Standing::OlderUnit]);
}

#[test]
fn the_group_of_the_service_is_made_ready_and_what_an_earlier_run_left_is_gone() {
    let scratch = Scratch::new("cap");
    let home = scratch.path();
    assert_eq!(prepare(home).unwrap_err().0, Standing::NoGroups);
    fs::write(home.join("cgroup.controllers"), "cpu pids\n").unwrap();
    assert_eq!(prepare(home).unwrap_err().0, Standing::NoController);
    fs::write(home.join("cgroup.controllers"), "cpu memory pids\n").unwrap();
    for left in ["app-3/p-1", "app-3/p-2", "job-4", "other"] {
        fs::create_dir_all(home.join(left)).unwrap();
    }
    prepare(home).unwrap();
    assert!(!home.join("app-3").exists() && !home.join("job-4").exists() && home.join("other").exists());
    assert_eq!((fs::read_to_string(home.join("runner/cgroup.procs")).unwrap(), fs::read_to_string(home.join("cgroup.subtree_control")).unwrap()), ("0".to_string(), "+memory".to_string()));
}

#[cfg(unix)]
#[test]
fn the_reason_of_an_end_is_the_cap_that_was_reached() {
    use std::os::unix::process::ExitStatusExt;
    let scratch = Scratch::new("cap");
    let caps = Caps::at(scratch.path().to_path_buf(), Some(4096));
    let app = caps.app(&caps.allowance(&limits(1024, None))).unwrap().unwrap();
    let write = |file: &str, text: &str| fs::write(scratch.path().join("app-0").join(file), text).unwrap();
    assert_eq!(fs::read_to_string(scratch.path().join("app-0/memory.max")).unwrap(), (4096_u64 << 20).to_string());
    write("memory.events.local", "low 0\noom 2\noom_kill 0\n");
    let process = app.process(1536).unwrap();
    assert_eq!([("memory.max", (1536_u64 << 20).to_string()), ("memory.oom.group", "1".to_string())].map(|(file, text)| fs::read_to_string(process.dir.join(file)).unwrap() == text), [true, true]);
    let killed = Some(ExitStatus::from_raw(9));
    assert_eq!(process.how(killed), End::Status(ExitStatus::from_raw(9)), "a signal of somebody else");
    write("p-0/memory.events", "low 0\nmax 9\noom 0\noom_kill 0\noom_group_kill 0\n");
    assert_eq!((process.how(killed), process.how(None)), (End::Status(ExitStatus::from_raw(9)), End::NotKnown));
    write("p-0/memory.events", "oom 0\noom_kill 1\noom_group_kill 1\n");
    assert_eq!(process.how(killed), End::ServerMemory, "the app had reached its cap before this process began, and not since");
    write("memory.events.local", "oom 3\noom_kill 0\n");
    assert_eq!(process.how(killed), End::AppCap { cap_mib: 4096 });
    write("p-0/memory.events", "oom 1\noom_kill 1\n");
    assert_eq!(process.how(killed), End::OwnCap { cap_mib: 1536 });
    let job = caps.job(&caps.allowance(&limits(64, None))).unwrap().unwrap();
    fs::write(job.dir.join("memory.events"), "oom 1\noom_kill 2\n").unwrap();
    assert_eq!(job.how(killed), End::OwnCap { cap_mib: START_MIB });
}

#[test]
fn the_cap_of_the_start_goes_down_when_the_process_holds_less_than_the_usual_one() {
    let scratch = Scratch::new("cap");
    let group = group_of_a_process(scratch.path().join("p"), 1536).unwrap();
    fs::write(scratch.path().join("p/memory.stat"), format!("anon {}\nfile 5000000000\n", 800_u64 << 20)).unwrap();
    assert_eq!((group.narrow(768).unwrap(), group.cap_mib()), (Narrowed::HoldsMore, 1536));
    assert_eq!((group.narrow(1024).unwrap(), group.cap_mib()), (Narrowed::Done, 1024));
    assert_eq!(fs::read_to_string(scratch.path().join("p/memory.max")).unwrap(), (1024_u64 << 20).to_string());
    assert_eq!((group.narrow(2048).unwrap(), group.cap_mib()), (Narrowed::Done, 1024), "never up");
}

#[cfg(unix)]
#[test]
fn an_app_that_its_cap_ended_says_so_in_the_log_and_in_the_state_and_starts_anew() {
    let mut rig = rig(test_limits());
    let home = with_caps(&mut rig);
    let instance = start(&rig, plan(&rig, 1, "memory_mb = 64", ""));
    let soon = |what: &str, condition: &dyn Fn() -> bool| {
        for _ in 0..600 {
            if condition() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("timed out waiting for {what}");
    };
    soon("the group", &|| fs::write(home.join("app-0/p-0/memory.stat"), "anon 1048576\n").is_ok());
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    soon("the usual cap", &|| instance.view()["cap_mib"] == 96);
    assert_eq!((instance.view()["app_cap_mib"].as_u64(), instance.view()["ends_by_a_cap"].as_u64()), (Some(4096), Some(0)));
    fs::write(home.join("app-0/p-0/memory.events"), "oom 1\noom_kill 1\n").unwrap();
    sys::signal_group(u32::try_from(instance.view()["pid"].as_u64().unwrap()).unwrap(), true);
    soon("the next process", &|| instance.view()["restarts"] == 1 && instance.state() == State::Ready);
    let view = instance.view();
    let said = "it took more memory than its cap of 96 MiB, and the system ended it";
    assert_eq!((view["ends_by_a_cap"].as_u64(), view["last_end"].as_str()), (Some(1), Some(said)), "{view}");
    assert!(rig.site.logs.tail(50).iter().any(|line| line.contains(said)), "{:?}", rig.site.logs.tail(50));
    instance.stop();
    assert!(instance.wait_ended(Duration::from_secs(20)));
}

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
            for service in [None, Some(900), Some(1105), Some(8000), Some(60_000)] {
                for processors in [1, 4, 64] {
                    let of = Allowance::of(&limits(memory, site), service, processors);
                    assert!(of.process <= of.process_cap && of.process_cap <= of.start_cap, "{of:?}");
                    assert_eq!((of.site, of.app_cap.is_some()), (site.into_iter().chain(service).min(), of.site.is_some()), "{of:?}");
                    if let (Some(gentle), Some(cap)) = (of.site, of.app_cap) {
                        assert!(cap >= gentle && cap >= of.start_cap, "{of:?}");
                    }
                    // A cap above what all apps may take would never act.
                    assert!(service.is_none_or(|service| of.app_cap.into_iter().chain([of.start_cap]).all(|cap| cap <= service.max(memory))), "{of:?}");
                }
            }
        }
    }
    assert_eq!(Allowance::of(&limits(1024, Some(4096)), Some(17_694), 4), Allowance { process: 1024, process_cap: 1536, start_cap: 1536, site: Some(4096), app_cap: Some(6144) });
    assert_eq!(Allowance::of(&limits(512, None), Some(17_694), 16).start_cap, 3072, "a thread for each processor compiles");
}

#[test]
fn a_runner_that_a_person_started_has_no_caps() {
    let of = |set: &[(&str, &str)]| {
        let set: Vec<(String, String)> = set.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect();
        let (caps, refused) = Caps::take(&|name| set.iter().find(|(known, _)| known == name).map(|(_, value)| value.clone()));
        let mut app = None;
        let place = caps.process(&mut app, &caps.allowance(&limits(64, None)), 96, &|why| panic!("{why}"));
        assert!(refused.is_none() && app.is_none() && matches!(place, Place::NoCaps));
        caps.standing()
    };
    assert_eq!(of(&[]), Standing::ByHand);
}

#[test]
fn the_group_of_the_service_is_made_ready_and_what_an_earlier_run_left_is_gone() {
    let scratch = Scratch::new("cap");
    let home = scratch.path();
    assert_eq!(prepare(home).unwrap_err().0, Standing::NoGroups);
    fs::write(home.join("cgroup.controllers"), "cpu pids\n").unwrap();
    assert_eq!(prepare(home).unwrap_err().0, Standing::NoController);
    fs::write(home.join("cgroup.controllers"), "cpu memory pids\n").unwrap();
    for left in ["app-3/p-1", "app-3/p-2", "job-4", "functions-5", "other"] {
        fs::create_dir_all(home.join(left)).unwrap();
    }
    prepare(home).unwrap();
    assert!(!home.join("app-3").exists() && !home.join("job-4").exists() && !home.join("functions-5").exists() && home.join("other").exists());
    assert_eq!((fs::read_to_string(home.join("runner/cgroup.procs")).unwrap(), fs::read_to_string(home.join("cgroup.subtree_control")).unwrap()), ("0".to_string(), "+memory".to_string()));
}

#[cfg(unix)]
#[test]
fn the_reason_of_an_end_is_the_limit_that_was_met() {
    use std::os::unix::process::ExitStatusExt;
    let scratch = Scratch::new("cap");
    let write = |file: &str, text: &str| fs::write(scratch.path().join(file), text).unwrap();
    let read = |file: &str| fs::read_to_string(scratch.path().join(file)).unwrap();
    let caps = Caps::at(scratch.path().to_path_buf(), 4096);
    let allowance = caps.allowance(&limits(1024, None));
    let mut app = None;
    drop(caps.process(&mut app, &allowance, 1536, &|why| panic!("{why}")));
    write("memory.events.local", "oom 7\n");
    write("app-0/memory.events.local", "low 0\noom 2\noom_kill 0\n");
    let process = caps.process(&mut app, &allowance, 1536, &|why| panic!("{why}"));
    assert_eq!([read("app-0/memory.max"), read("app-0/p-1/memory.max"), read("app-0/p-1/memory.oom.group")], [(4096_u64 << 20).to_string(), (1536_u64 << 20).to_string(), "1".to_string()]);
    let killed = Some(ExitStatus::from_raw(9));
    let signal = End::Status(ExitStatus::from_raw(9));
    assert_eq!(process.how(killed), End::CauseNotRead(killed), "nothing can be read");
    write("app-0/p-1/memory.events", "low 0\nmax 9\noom 0\noom_kill 0\noom_group_kill 0\n");
    assert_eq!((process.how(killed), process.how(None)), (signal, End::NotKnown), "a signal of somebody else");
    write("app-0/p-1/memory.events", "oom 0\noom_kill 1\noom_group_kill 1\n");
    assert_eq!(process.how(killed), End::ServerMemory, "both limits above it were met before this process began, and not since");
    write("memory.events.local", "oom 8\n");
    assert_eq!(process.how(killed), End::AllAppsCap { cap_mib: 4096 });
    write("app-0/memory.events.local", "oom 3\noom_kill 0\n");
    assert_eq!(process.how(killed), End::AppCap { cap_mib: 4096 });
    write("app-0/p-1/memory.events", "oom 1\noom_kill 1\n");
    assert_eq!(process.how(killed), End::OwnCap { cap_mib: 1536 });
    // A limit that was met while the process stayed is not what ends it later.
    write("app-0/p-1/memory.events", "oom 0\noom_kill 0\n");
    process.is_there();
    write("app-0/p-1/memory.events", "oom 0\noom_kill 1\n");
    process.is_there();
    assert_eq!(process.how(killed), End::ServerMemory);
    write("app-0/memory.events.local", "oom 4\n");
    process.is_there();
    assert_eq!(process.how(killed), End::AppCap { cap_mib: 4096 }, "the system has ended it already: nothing is noted any more");
    let job = caps.job(&caps.allowance(&limits(64, None)), &|why| panic!("{why}"));
    let of_the_job = fs::read_dir(scratch.path()).unwrap().flatten().find(|entry| entry.file_name().to_str().unwrap().starts_with(JOB)).unwrap().path();
    fs::write(of_the_job.join("memory.events"), "oom 1\noom_kill 2\n").unwrap();
    assert_eq!(job.how(killed), End::OwnCap { cap_mib: 1536 });
}

#[test]
fn a_process_that_the_system_refuses_a_group_runs_and_the_state_says_so_until_it_ends() {
    let scratch = Scratch::new("cap");
    let caps = Caps::at(scratch.path().join("nowhere"), 4096);
    let allowance = caps.allowance(&limits(64, None));
    let refused = Mutex::new(Vec::new());
    let mut app = None;
    let place = caps.process(&mut app, &allowance, 96, &|why| refused.lock().unwrap().push(why.to_string()));
    assert!(matches!(place, Place::Without(_)) && refused.lock().unwrap()[0].starts_with("the next process runs without its memory cap: "));
    assert_eq!((caps.standing(), place.cap_mib()), (Standing::SomeWithout, None));
    drop(place);
    assert_eq!(caps.standing(), Standing::InForce);
    // The next start tries again.
    fs::create_dir(scratch.path().join("nowhere")).unwrap();
    assert_eq!(caps.process(&mut app, &allowance, 96, &|why| panic!("{why}")).cap_mib(), Some(96));
}

#[test]
fn the_state_says_when_a_process_could_not_go_up_to_its_cap() {
    let scratch = Scratch::new("cap");
    let mut caps = Caps::at(scratch.path().to_path_buf(), 4096);
    // What an earlier run left, and could not be removed.
    fs::create_dir(scratch.path().join("app-0")).unwrap();
    let (allowance, mut app) = (caps.allowance(&limits(1024, None)), None);
    let holds = |dir: &str, mib: u64| fs::write(scratch.path().join(dir).join("memory.stat"), format!("anon {}\n", mib << 20)).unwrap();
    let one = |caps: &Caps, app: &mut Option<AppGroup>| caps.process(app, &allowance, 1536, &|why| panic!("{why}"));
    assert_eq!(caps.standing(), Standing::InForce, "no app is there");
    let first = one(&caps, &mut app);
    assert!(app.as_ref().unwrap().dir.ends_with("app-1"), "a number that is taken is passed over");
    assert_eq!(caps.standing(), Standing::NotMeasured, "nothing can be read yet");
    holds("app-1/p-0", 450);
    holds("app-1", 450);
    holds("", 450 + 2560);
    assert_eq!(caps.standing(), Standing::InForce, "1536 and 2560 are what all may hold");
    holds("", 450 + 2561);
    assert_eq!(caps.standing(), Standing::LittleRoom, "the others leave less than its cap");
    // The other processes of the same app take the room as well.
    let second = one(&caps, &mut app);
    holds("app-1/p-1", 1200);
    holds("app-1", 450 + 1200);
    holds("", 450 + 1200 + 1300);
    assert_eq!(caps.standing(), Standing::InForce);
    holds("", 450 + 1200 + 1361);
    assert_eq!(caps.standing(), Standing::LittleRoom);
    drop(second);
    holds("app-1", 450);
    holds("", 1000);
    assert_eq!(caps.standing(), Standing::InForce);
    caps.free_mib = || Some(1000);
    assert_eq!(caps.standing(), Standing::LittleRoom, "the server itself has less than the 1086 that are left to the cap");
    caps.free_mib = || None;
    assert_eq!(caps.standing(), Standing::NotMeasured);
    drop(first);
    assert_eq!(caps.standing(), Standing::InForce);
}

#[test]
fn the_server_functions_have_one_cap_that_ends_one_sandbox_and_each_end_is_told_once() {
    let scratch = Scratch::new("cap");
    let write = |file: &str, text: &str| fs::write(scratch.path().join(file), text).unwrap();
    let read = |file: &str| fs::read_to_string(scratch.path().join(file)).unwrap();
    assert_eq!(Caps::at(scratch.path().to_path_buf(), 2048).functions_mib(), 1536, "the compiler needs more than half of a small service");
    let caps = Caps::at(scratch.path().to_path_buf(), 8192);
    let place = caps.functions(&|why| panic!("{why}"));
    write("functions-0/memory.events.local", "oom 0\n");
    write("memory.events.local", "oom 1\n");
    // The host of another package is in the same group, below the same cap.
    let other = caps.functions(&|why| panic!("{why}"));
    assert_eq!((place.cap_mib(), read("functions-0/memory.max"), read("functions-0/p-1/memory.oom.group")), (Some(4096), (4096_u64 << 20).to_string(), "0".to_string()));
    write("functions-0/p-1/memory.events", "oom 0\noom_kill 0\n");
    other.is_there();
    assert_eq!(other.one_ended_for_memory(), None);
    write("functions-0/p-1/memory.events", "oom 1\noom_kill 2\n");
    let cap = Some(End::FunctionsCap { cap_mib: 4096 });
    assert_eq!([other.one_ended_for_memory(), other.one_ended_for_memory(), other.one_ended_for_memory()], [cap, cap, None], "two that ended together");
    assert_eq!(other.how(None), End::NotKnown, "the host itself ends later, for another reason");
    write("functions-0/memory.events.local", "oom 1\n");
    write("functions-0/p-1/memory.events", "oom 1\noom_kill 3\n");
    assert_eq!([other.one_ended_for_memory(), other.one_ended_for_memory()], [cap, None], "all hosts together met it");
    write("memory.events.local", "oom 2\n");
    write("functions-0/p-1/memory.events", "oom 1\noom_kill 4\n");
    assert_eq!([other.one_ended_for_memory(), other.one_ended_for_memory()], [Some(End::AllAppsCap { cap_mib: 8192 }), None]);
    write("functions-0/p-1/memory.events", "oom 1\noom_kill 5\n");
    assert_eq!(other.one_ended_for_memory(), Some(End::ServerMemory), "no limit was met again");
}

#[test]
fn the_program_of_one_site_has_a_cap_of_its_own_below_the_one_of_all() {
    let scratch = Scratch::new("cap");
    let write = |file: &str, text: &str| fs::write(scratch.path().join(file), text).unwrap();
    let read = |file: &str| fs::read_to_string(scratch.path().join(file)).unwrap();
    let caps = Caps::at(scratch.path().to_path_buf(), 16_384);
    let never = &|why: &str| panic!("{why}");
    let php = caps.functions(never);
    let (one, other) = (caps.functions_of_one_site(caps.one_site_mib(), never), caps.functions_of_one_site(768, never));
    assert_eq!([php.cap_mib(), one.cap_mib(), other.cap_mib()], [Some(8192), Some(2048), Some(768)]);
    assert_eq!([read("functions-0/memory.max"), read("functions-0/p-1/memory.max")], [(8192_u64 << 20).to_string(), (2048_u64 << 20).to_string()]);
    write("functions-0/memory.events.local", "oom 0\n");
    write("memory.events.local", "oom 0\n");
    for host in 0..3 {
        write(&format!("functions-0/p-{host}/memory.events"), "oom 0\noom_kill 0\n");
    }
    write("functions-0/p-1/memory.events", "oom 1\noom_kill 1\n");
    assert_eq!(one.one_ended_for_memory(), Some(End::OwnCap { cap_mib: 2048 }));
    assert_eq!([php.one_ended_for_memory(), other.one_ended_for_memory()], [None, None], "the others notice nothing");
    // A small server gives one site no more than all functions have.
    assert_eq!(Caps::at(scratch.path().to_path_buf(), 512).one_site_mib(), 512);
}

#[test]
fn the_cap_of_the_start_goes_down_when_the_process_holds_less_than_the_usual_one() {
    let scratch = Scratch::new("cap");
    let group = Place::Capped(group_of_a_process(scratch.path().join("p"), 1536, 512, Ends::Together, Vec::new()).unwrap());
    fs::write(scratch.path().join("p/memory.stat"), format!("anon {}\nfile 5000000000\n", 800_u64 << 20)).unwrap();
    assert_eq!((group.narrow(768).unwrap(), group.cap_mib()), (Narrowed::HoldsMore, Some(1536)));
    assert_eq!((group.narrow(1024).unwrap(), group.cap_mib()), (Narrowed::Done, Some(1024)));
    assert_eq!(fs::read_to_string(scratch.path().join("p/memory.max")).unwrap(), (1024_u64 << 20).to_string());
    assert_eq!((group.narrow(2048).unwrap(), group.cap_mib()), (Narrowed::Done, Some(1024)), "never up");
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
    assert_eq!(fs::read_to_string(home.join("app-0/p-0/cgroup.procs")).unwrap(), "0", "the process went into its group before its program began");
    assert_eq!((instance.view()["app_cap_mib"].as_u64(), instance.view()["ends_for_memory"].as_u64()), (Some(4096), Some(0)));
    fs::write(home.join("app-0/p-0/memory.events"), "oom 1\noom_kill 1\n").unwrap();
    sys::signal_group(u32::try_from(instance.view()["pid"].as_u64().unwrap()).unwrap(), true);
    soon("the next process", &|| instance.view()["restarts"] == 1 && instance.state() == State::Ready);
    let view = instance.view();
    let said = "it took more memory than its cap of 96 MiB, and the system ended it";
    assert_eq!((view["ends_for_memory"].as_u64(), view["last_end"].as_str()), (Some(1), Some(said)), "{view}");
    assert!(rig.site.logs.tail(50).iter().any(|line| line.contains(said)), "{:?}", rig.site.logs.tail(50));
    instance.stop();
    assert!(instance.wait_ended(Duration::from_secs(20)));
}

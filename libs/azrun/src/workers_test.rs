use super::*;
use crate::{
    instance::{Reached, State, Wish},
    limits::Limits,
    mounts,
    testkit::{plan, rig, test_limits, Rig},
};

fn limits() -> Limits {
    Limits { workers: 3, worker_rest_seconds: 2, room_mb: 0, ..test_limits() }
}

fn start(rig: &Rig, many: bool) -> Arc<Instance> {
    start_with(rig, many, "memory_mb = 1024")
}

fn start_with(rig: &Rig, many: bool, words: &str) -> Arc<Instance> {
    start_version(rig, 1, many, words, "")
}

fn start_version(rig: &Rig, version: u64, many: bool, words: &str, env: &str) -> Arc<Instance> {
    let plan = plan(rig, version, words, env);
    let paths = mounts::prepare(&rig.ctx.home, &plan, false, 10_000).unwrap();
    let instance = Instance::start_as(plan, &rig.ctx, &rig.site, paths, many).unwrap();
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    instance
}

fn soon(what: &str, mut condition: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(30);
    while !condition() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

/// Takes the place of one request and its process, as the forwarder does.
fn request(instance: &Arc<Instance>) -> Option<(crate::gate::Permit, Reached)> {
    let permit = instance.gate().acquire(1, 100, Duration::from_secs(30)).ok()?;
    let reached = instance.reach(Instant::now() + Duration::from_secs(30))?;
    Some((permit, reached))
}

/// A request that waits until it is served, on a thread of its own.
fn ask(instance: &Arc<Instance>) -> thread::JoinHandle<()> {
    let instance = Arc::clone(instance);
    thread::spawn(move || drop(request(&instance)))
}

/// Whether this machine has fewer processors than a test needs: the test says so to who runs it.
fn has_fewer_than(processors: usize) -> bool {
    let have = thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    if have >= processors {
        return false;
    }
    if let Some(list) = std::env::var_os("AZ_LEFT_OUT") {
        writeln!(std::fs::OpenOptions::new().append(true).open(list).unwrap(), "a test of the workers\t{have} processors, it needs {processors}").unwrap();
    }
    true
}

fn stop(instance: &Arc<Instance>) {
    instance.stop();
    assert!(instance.wait_ended(Duration::from_secs(20)));
}

#[test]
fn requests_that_wait_get_workers_up_to_the_limit_each_with_a_process_of_its_own_and_they_end_when_nothing_is_to_do() {
    let rig = rig(limits());
    if has_fewer_than(3) {
        return;
    }
    let instance = start(&rig, true);
    let asks: Vec<_> = (0..4)
        .map(|_| {
            let instance = Arc::clone(&instance);
            thread::spawn(move || request(&instance).unwrap())
        })
        .collect();
    soon("two workers at work", || instance.workers.view().iter().filter(|worker| worker["works"] == true).count() == 2);
    thread::sleep(Duration::from_millis(700));
    assert_eq!((instance.workers.view().len(), instance.gate().waiting(), instance.gate().total()), (2, 1, 3), "three processes at most, and the fourth request waits");
    // Any of the four can be the one that waits: it gets its process when the others are done.
    let (done, waits): (Vec<_>, Vec<_>) = asks.into_iter().partition(thread::JoinHandle::is_finished);
    assert_eq!((done.len(), waits.len()), (3, 1));
    let held: Vec<_> = done.into_iter().map(|ask| ask.join().unwrap()).collect();
    let mut ports: Vec<u16> = held.iter().map(|(_, reached)| reached.port()).collect();
    drop(held);
    for ask in waits {
        drop(ask.join().unwrap());
    }
    ports.sort_unstable();
    ports.dedup();
    assert_eq!(ports.len(), 3, "each request had a process for itself: {ports:?}");
    soon("the end of the workers", || instance.workers.view().is_empty());
    assert_eq!((instance.gate().total(), instance.state()), (1, State::Ready), "the first process stays");
    stop(&instance);
    assert_eq!(rig.ctx.ports.leased(), 0);
}

#[test]
fn an_app_that_may_have_no_workers_has_one_process_however_many_wait() {
    let rig = rig(limits());
    let instance = start(&rig, false);
    let held = request(&instance).unwrap();
    let other = {
        let instance = Arc::clone(&instance);
        thread::spawn(move || drop(request(&instance)))
    };
    soon("the other request in the queue", || instance.gate().waiting() == 1);
    thread::sleep(Duration::from_millis(800));
    assert_eq!((instance.workers.view().len(), instance.gate().total()), (0, 1));
    drop(held);
    other.join().unwrap();
    stop(&instance);
}

#[test]
fn a_process_that_refuses_the_connection_is_passed_over_the_first_one_as_well_as_a_worker() {
    let rig = rig(Limits { worker_rest_seconds: 600, ..limits() });
    if has_fewer_than(2) {
        return;
    }
    let instance = start(&rig, true);
    let (first, second) = (request(&instance).unwrap(), request(&instance).unwrap());
    let old = instance.view()["pid"].clone();
    drop((first, second));
    let first = instance.reach(Instant::now()).unwrap();
    instance.refuses(&first);
    assert!(instance.port().is_none(), "nobody else goes there");
    let worker = instance.reach(Instant::now()).unwrap();
    assert_ne!(worker.port(), first.port(), "the worker takes the request at once");
    drop(first);
    soon("the next first process", || instance.state() == State::Ready && instance.view()["pid"] != old);
    instance.refuses(&worker);
    drop(worker);
    soon("the end of the worker", || instance.workers.view().is_empty());
    assert_eq!((instance.view()["restarts"].as_u64(), instance.state()), (Some(1), State::Ready), "the first process stays then");
    stop(&instance);
}

#[test]
fn a_worker_over_its_time_ends_alone_and_the_version_ends_with_all_its_processes() {
    let rig = rig(Limits { worker_rest_seconds: 600, ..limits() });
    if has_fewer_than(2) {
        return;
    }
    let instance = start(&rig, true);
    let first = request(&instance).unwrap();
    let (place, second) = request(&instance).unwrap();
    assert_ne!(first.1.port(), second.port());
    let pid = instance.view()["pid"].clone();
    instance.over_time(&second);
    drop((second, place));
    soon("the end of the worker", || instance.workers.view().is_empty());
    assert_eq!((&instance.view()["pid"], instance.view()["restarts"].as_u64()), (&pid, Some(0)), "the first process goes on");
    // One more request, one more worker; then the version stops.
    let third = request(&instance).unwrap();
    let worker = u32::try_from(instance.workers.view()[0]["pid"].as_u64().unwrap()).unwrap();
    drop((first, third));
    stop(&instance);
    assert!(crate::leftover::started_at(worker).is_none(), "no process outlives its version");
    assert_eq!((instance.workers.view().len(), instance.gate().total(), rig.ctx.ports.leased()), (0, 1, 0));
}

#[cfg(unix)]
#[test]
fn a_worker_that_a_cap_ended_says_so_and_the_first_process_goes_on() {
    let mut rig = rig(Limits { worker_rest_seconds: 600, ..limits() });
    if has_fewer_than(2) {
        return;
    }
    let home = crate::testkit::with_caps(&mut rig);
    let instance = start(&rig, true);
    // As the kernel has it from the start: what the worker finds here when it begins is not why it ends.
    std::fs::write(home.join("app-0/memory.events.local"), "oom 0\n").unwrap();
    let first = request(&instance).unwrap();
    let second = request(&instance).unwrap();
    let (pid, worker) = (instance.view()["pid"].clone(), instance.workers.view()[0]["pid"].as_u64().unwrap());
    std::fs::write(home.join("app-0/memory.events.local"), "oom 1\n").unwrap();
    std::fs::write(home.join("app-0/p-1/memory.events"), "oom 0\noom_kill 1\n").unwrap();
    crate::sys::signal_group(u32::try_from(worker).unwrap(), true);
    soon("the end of the worker", || instance.workers.view().is_empty());
    let log = rig.site.logs.tail(50);
    assert!(log.iter().any(|line| line.contains("all processes of the app together took more memory than their cap of 4096 MiB")), "{log:?}");
    let view = instance.view();
    assert_eq!((view["ends_for_memory"].as_u64(), &view["pid"], view["restarts"].as_u64()), (Some(1), &pid, Some(0)));
    drop((first, second));
    stop(&instance);
}

#[test]
fn while_the_first_process_is_exchanged_a_worker_answers() {
    let rig = rig(Limits { worker_rest_seconds: 600, ..limits() });
    if has_fewer_than(2) {
        return;
    }
    let instance = start(&rig, true);
    let first = request(&instance).unwrap();
    drop(request(&instance).unwrap());
    let first_port = first.1.port();
    instance.restart(Wish::Ordered);
    drop(first);
    soon("the exchange", || instance.port() != Some(first_port));
    assert_eq!(instance.stands(), crate::stands::Stands::Started, "nobody waits for a start while a worker is there");
    let (_place, reached) = request(&instance).unwrap();
    assert!(instance.admit().is_ok());
    assert_ne!(reached.port(), first_port);
    drop((_place, reached));
    stop(&instance);
}

/// Two apps share the memory: the one with the most processes gives back, one at a time, and the first process of each stays.
#[test]
fn the_app_with_the_most_workers_gives_one_back_when_another_needs_the_memory() {
    let crews = Crews::default();
    let (rich, poor) = (Arc::new(Workers::default()), Arc::new(Workers::default()));
    crews.join(&rich);
    crews.join(&poor);
    for port in 1..=3 {
        let id = rich.enter(port, 128).unwrap();
        rich.with(id, |worker| worker.ready = true);
    }
    let id = poor.enter(9, 128).unwrap();
    poor.with(id, |worker| worker.ready = true);
    assert_eq!(crews.give_back(3, Why::AnotherAppNeedsMemory), GivesBack::Nobody, "nobody has more than three");
    assert_eq!(crews.give_back(2, Why::AnotherAppNeedsMemory), GivesBack::One);
    assert_eq!((rich.count(), poor.count()), (2, 1));
    assert_eq!(rich.lock().list[2].leaves, Some((Why::AnotherAppNeedsMemory, When::AfterItsAnswer)), "the last one ends");
    assert_eq!(crews.give_back(1, Why::AnotherAppNeedsMemory), GivesBack::OnTheWay, "one at a time");
    rich.gone(3, Why::AnotherAppNeedsMemory);
    assert_eq!(crews.give_back(1, Why::AnotherAppNeedsMemory), GivesBack::One);
    assert!(!rich.wants_more(5, 8), "it does not take back at once what it gave");
    drop(rich);
    crews.join(&poor);
    assert_eq!(crews.all.lock().unwrap().len(), 2, "an app that is gone is forgotten");
}

/// The number of the site for all its processes holds, however much the server has.
#[test]
fn a_site_gets_no_more_processes_than_its_own_memory_allows() {
    let rig = rig(limits());
    let instance = start_with(&rig, true, "memory_mb = 256, site_memory_mb = 256");
    let held = request(&instance).unwrap();
    let other = {
        let instance = Arc::clone(&instance);
        thread::spawn(move || drop(request(&instance)))
    };
    soon("the other request in the queue", || instance.gate().waiting() == 1);
    thread::sleep(Duration::from_millis(900));
    assert_eq!(instance.workers.view().len(), 0, "one more process needs 256 MiB at least: {}", instance.view());
    drop(held);
    other.join().unwrap();
    assert!(instance.view()["held_mib"].as_u64().unwrap() < 256);
    stop(&instance);
}

#[test]
fn what_ends_at_once_is_not_put_off_and_a_start_that_failed_makes_the_next_one_wait() {
    let workers = Workers::default();
    let id = workers.enter(1, 128).unwrap();
    workers.with(id, |worker| {
        worker.leave(Why::SiteMemory, When::AfterItsAnswer);
        worker.leave(Why::RequestOverTime, When::AtOnce);
        worker.leave(Why::OwnMemory { held_mib: 2, limit_mib: 1 }, When::AfterItsAnswer);
        worker.leave(Why::VersionStops, When::AtOnce);
    });
    assert_eq!(workers.lock().list[0].leaves, Some((Why::RequestOverTime, When::AtOnce)));
    workers.gone(id, Why::RequestOverTime);
    assert!(workers.lock().not_before.is_none());
    for (why, was_ready, waits) in [(Why::Ended(End::NotKnown), true, false), (Why::Ended(End::NotKnown), false, true), (Why::NeverHealthy, false, true), (Why::NotStarted, false, true), (Why::NothingToDo, true, false)] {
        assert_eq!(why.is_no_start(was_ready), waits, "{why} {was_ready}");
    }
}

/// The request that waited is still in the queue for a moment when its worker is ready: that is no reason for one more.
#[test]
fn a_worker_that_is_ready_is_used_before_the_next_one_starts() {
    let workers = Workers::default();
    assert!(!workers.wants_more(1, 8), "it waits since now");
    thread::sleep(WAITED + Duration::from_millis(50));
    assert!(workers.wants_more(1, 8));
    let id = workers.enter(1, 128).unwrap();
    assert!(!workers.wants_more(1, 8), "one is starting");
    workers.comes_up(id);
    assert!(!workers.wants_more(1, 8));
    thread::sleep(WAITED + Duration::from_millis(50));
    assert!(workers.wants_more(1, 8), "it waited on, although one more came");
}

/// Live and preview, or a version that ends beside the one that follows it.
#[test]
fn who_waits_for_one_version_starts_no_process_of_another() {
    let rig = rig(Limits { worker_rest_seconds: 600, ..limits() });
    if has_fewer_than(2) {
        return;
    }
    let (live, preview) = (start(&rig, true), start_version(&rig, 2, true, "memory_mb = 1024", ""));
    let held = request(&live).unwrap();
    let second = request(&live).unwrap();
    assert_ne!(held.1.port(), second.1.port());
    let third = ask(&live);
    soon("the third request in the queue", || live.gate().waiting() == 1);
    thread::sleep(Duration::from_millis(700));
    assert_eq!((preview.workers.view().len(), preview.gate().total(), preview.gate().free(), preview.gate().waiting()), (0, 1, 1, 0));
    assert!(live.gate().total() >= 2);
    drop((held, second));
    third.join().unwrap();
    stop(&preview);
    stop(&live);
    assert_eq!(rig.ctx.ports.leased(), 0);
}

#[test]
fn a_version_that_drains_starts_no_more_processes() {
    let rig = rig(limits());
    let instance = start(&rig, true);
    let (in_flight, held) = (instance.admit().unwrap_or_else(|refusal| panic!("{}", refusal.text)), request(&instance).unwrap());
    instance.drain(20);
    let other = ask(&instance);
    soon("the other request in the queue", || instance.gate().waiting() == 1);
    thread::sleep(Duration::from_millis(900));
    assert_eq!((instance.state(), instance.workers.view().len()), (State::Draining, 0));
    drop(held);
    // It was let in before the drain, so it still gets its answer.
    let began = Instant::now();
    other.join().unwrap();
    assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
    drop(in_flight);
    assert!(instance.wait_ended(Duration::from_secs(20)));
}

/// The next version has the SQLite file open by then.
#[test]
fn who_waits_for_a_version_without_workers_gets_no_answer_of_it_after_the_switch() {
    let rig = rig(limits());
    let instance = start(&rig, false);
    let (in_flight, held) = (instance.admit().unwrap_or_else(|refusal| panic!("{}", refusal.text)), request(&instance).unwrap());
    let waits = Arc::clone(&instance);
    let other = thread::spawn(move || request(&waits).is_some());
    soon("the other request in the queue", || instance.gate().waiting() == 1);
    instance.drain(20);
    drop(held);
    assert!(!other.join().unwrap(), "it asks another server, or once more");
    drop(in_flight);
    assert!(instance.wait_ended(Duration::from_secs(20)));
}

#[test]
fn a_version_that_drains_sends_nobody_to_a_process_that_does_not_answer_yet() {
    let rig = rig(limits());
    let instance = start_version(&rig, 1, true, "memory_mb = 1024", "AZRUN_FAKE_APP_START_DELAY_MS = \"1500\"\n");
    let in_flight = instance.admit().unwrap_or_else(|refusal| panic!("{}", refusal.text));
    let before = instance.view()["pid"].clone();
    instance.restart(Wish::Ordered);
    soon("the new process", || instance.view()["pid"].is_number() && instance.view()["pid"] != before);
    instance.drain(30);
    assert_eq!((instance.state(), instance.port()), (State::Draining, None));
    soon("its answer", || instance.port().is_some());
    assert_eq!(instance.state(), State::Draining, "it still ends");
    drop(in_flight);
    assert!(instance.wait_ended(Duration::from_secs(20)));
    assert_eq!(instance.port(), None);
}

#[test]
fn the_connections_of_all_versions_of_a_site_count_together() {
    let rig = rig(limits());
    let one = rig.site.connect(1).unwrap();
    assert!(rig.site.connect(1).is_none() && rig.site.with_gate(crate::gate::Gate::new(1)).connect(1).is_none());
    drop(one);
    assert!(rig.site.connect(1).is_some());
}

/// An app that allows two requests at the same moment has a place for the second one, and one process.
#[test]
fn a_request_that_has_its_place_and_no_process_gets_a_worker() {
    let mut rig = rig(limits());
    rig.site = Arc::new(rig.site.with_gate(crate::gate::Gate::new(2)));
    if has_fewer_than(2) {
        return;
    }
    let instance = start(&rig, true);
    let first = request(&instance).unwrap();
    let second = request(&instance).unwrap();
    assert_ne!(first.1.port(), second.1.port());
    assert_eq!(instance.workers.lock().in_need, 0);
    drop((first, second));
    stop(&instance);
}

/// A look at what a worker is told wakes nobody: two that did would look without a pause.
#[test]
fn workers_at_rest_do_not_wake_each_other() {
    let rig = rig(Limits { worker_rest_seconds: 600, ..limits() });
    if has_fewer_than(3) {
        return;
    }
    let instance = start(&rig, true);
    let held: Vec<_> = (0..3).map(|_| request(&instance).unwrap()).collect();
    drop(held);
    assert_eq!(instance.workers.view().len(), 2);
    let (until, mut woken) = (Instant::now() + Duration::from_secs(1), 0);
    while let Some(left) = until.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) {
        instance.workers.nap(left);
        woken += 1;
    }
    assert!(woken < 10, "{woken} times in a second");
    stop(&instance);
}

/// Its first page has no end, and the version stops: the process goes with it.
#[test]
fn a_worker_that_makes_its_first_page_ends_with_the_version() {
    let rig = rig(Limits { worker_rest_seconds: 600, ..limits() });
    if has_fewer_than(2) {
        return;
    }
    let flags = rig.scratch.path().join("flags");
    std::fs::create_dir_all(&flags).unwrap();
    std::fs::write(flags.join("front-without-end"), "").unwrap();
    let instance = start_version(&rig, 1, true, "memory_mb = 1024", &format!("AZRUN_FAKE_APP_FLAGS = \"{}\"", flags.display()));
    let held = request(&instance).unwrap();
    let other = ask(&instance);
    soon("the process of the worker", || instance.workers.view().first().is_some_and(|worker| !worker["pid"].is_null()));
    // It answers the health check at once and is at its first page then.
    thread::sleep(Duration::from_secs(1));
    let worker = instance.workers.view()[0].clone();
    assert_eq!(worker["ready"], false);
    let began = Instant::now();
    instance.stop();
    assert!(instance.wait_ended(Duration::from_secs(20)));
    assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
    assert!(crate::leftover::started_at(u32::try_from(worker["pid"].as_u64().unwrap()).unwrap()).is_none());
    assert_eq!((instance.workers.view().len(), rig.ctx.ports.leased()), (0, 0));
    drop(held);
    other.join().unwrap();
}

/// `site_memory_mb` is the number of the site: what a preview holds counts for the live version too.
#[test]
fn the_memory_of_a_site_is_the_one_of_all_its_versions() {
    let rig = rig(limits());
    let (live, preview) = (start(&rig, false), start_version(&rig, 2, true, "memory_mb = 1024", ""));
    let alone = preview.held_mib(preview.first_kib());
    assert!(alone > 0);
    let both = live.site.held_mib(&live, 100 * 1024);
    assert!(both >= 100 + alone / 2 && both < 100 + alone * 4, "{both} MiB, the preview {alone}");
    stop(&preview);
    assert_eq!(live.site.held_mib(&live, 100 * 1024), 100, "a version that has ended holds nothing");
    stop(&live);
}

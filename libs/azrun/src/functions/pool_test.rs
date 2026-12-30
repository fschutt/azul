use std::{collections::HashSet, path::PathBuf, sync::atomic::{AtomicUsize, Ordering}};

use serde_json::json;

use super::{super::{direct::Direct, guest::{self, set}}, *};
use crate::{limits::Limits, sys, testkit::Scratch};

struct Rig {
    pools: Arc<Pools>,
    logs: Arc<Logs>,
    dir: Scratch,
}

impl Rig {
    fn new(limits: PoolLimits) -> Rig {
        Rig::beside(limits, &Arc::default())
    }

    /// The pools of one network of a machine whose other pools are in `together`.
    fn beside(limits: PoolLimits, together: &Arc<Together>) -> Rig {
        Rig { pools: Pools::start(limits, Arc::new(Direct::new()), together), logs: Logs::open(None, &Limits::default()), dir: Scratch::new("pool") }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn announce(&self, set: FunctionSet) {
        self.pools.announce(set, &self.logs).unwrap();
    }

    fn with(limits: PoolLimits) -> Rig {
        let rig = Rig::new(limits);
        rig.announce(set("shop.test", 1, rig.dir.path()));
        rig
    }

    fn call(&self, input: &Value) -> Result<Value, Failure> {
        self.call_of("shop.test", 1, input, Duration::from_secs(30)).map(|done| done.answer)
    }

    fn call_of(&self, site: &str, version: u64, input: &Value, wait: Duration) -> Result<Done, Failure> {
        self.pools.call(&Call { site, version, name: "test.run", input, identity: &json!({ "sub": "u7" }), hook: None, until: Instant::now() + wait })
    }

    /// Waits until a version has as many sandboxes standing by.
    fn until_ready(&self, site: &str, version: u64, count: u64) {
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            let view = self.pools.view(Some(site));
            let ready = view["sites"][site]["versions"].as_array().and_then(|list| list.iter().find(|one| one["version"] == version)).map_or(0, |one| one["ready"].as_u64().unwrap());
            if ready >= count {
                return;
            }
            assert!(Instant::now() < until, "{view}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn log(&self) -> String {
        self.logs.tail(1000).join("\n")
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.pools.shutdown();
    }
}

fn patient() -> PoolLimits {
    // The machines of the tests are busy: a start may take long, and that is not what is tested.
    PoolLimits { queue_wait: Duration::from_secs(60), start_wait: Duration::from_secs(60), ..PoolLimits::default() }
}

#[test]
fn a_call_finds_a_sandbox_that_stands_by_and_gets_its_answer() {
    let rig = Rig::with(patient());
    rig.until_ready("shop.test", 1, 1);
    let done = rig.call_of("shop.test", 1, &json!({ "do": "echo", "cart_id": 7 }), Duration::from_secs(30)).unwrap();
    assert!(!done.cold);
    let answer = &done.answer;
    assert_eq!(answer["input"]["cart_id"], 7);
    assert_eq!(answer["identity"]["sub"], "u7");
    assert_eq!(answer["secret_is"], 18);
}

#[test]
fn nothing_of_a_call_is_there_for_the_next_one() {
    let rig = Rig::with(patient());
    let first = rig.call(&json!({ "do": "leave", "value": 99 })).unwrap();
    for _ in 0..5 {
        let next = rig.call(&json!({ "do": "seen" })).unwrap();
        assert_eq!(next["seen"], 0);
        assert_ne!(next["pid"], first["pid"]);
    }
}

#[test]
fn two_hundred_calls_at_once_get_their_own_answer_each_from_a_process_of_its_own() {
    let limits = PoolLimits { queue: 1000, sandboxes: 12, ..patient() };
    let rig = Rig::with(limits);
    let most = AtomicUsize::new(0);
    let over = AtomicUsize::new(0);
    let pids: Vec<Value> = thread::scope(|scope| {
        let calls: Vec<_> = (0..200u64)
            .map(|number| {
                let rig = &rig;
                scope.spawn(move || {
                    let answer = rig.call_of("shop.test", 1, &json!({ "do": "echo", "number": number }), Duration::from_secs(120)).unwrap();
                    let answer = &answer.answer;
                    assert_eq!(answer["input"]["number"], number);
                    answer["pid"].clone()
                })
            })
            .collect();
        let watch = scope.spawn(|| {
            while over.load(Ordering::SeqCst) == 0 {
                let alive = rig.pools.view(None)["alive"].as_u64().unwrap() as usize;
                most.fetch_max(alive, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(2));
            }
        });
        let pids = calls.into_iter().map(|call| call.join().unwrap()).collect();
        over.store(1, Ordering::SeqCst);
        watch.join().unwrap();
        pids
    });
    // No process served two calls. A number may come back when its process is gone, which takes the system longer than this test.
    assert_eq!(pids.iter().map(ToString::to_string).collect::<HashSet<_>>().len(), 200);
    assert!(most.load(Ordering::SeqCst) <= 12, "{most:?} sandboxes at once");
}

#[test]
fn a_full_queue_and_a_long_wait_say_when_to_come_back() {
    let limits = PoolLimits { running_per_site: 1, queue: 1, queue_wait: Duration::from_secs(2), ..patient() };
    let rig = Rig::with(limits);
    rig.until_ready("shop.test", 1, 1);
    thread::scope(|scope| {
        let gate = Arc::clone(&rig.pools.lock().gates["shop.test"]);
        let until = |what: &str, is_so: &dyn Fn() -> bool| {
            let end = Instant::now() + Duration::from_secs(60);
            while !is_so() {
                assert!(Instant::now() < end, "{what}");
                thread::sleep(Duration::from_millis(5));
            }
        };
        let slow = scope.spawn(|| rig.call(&json!({ "do": "slow", "ms": 4000 })));
        until("the first one runs", &|| gate.free() == 0);
        let waits = scope.spawn(|| rig.call(&json!({ "do": "echo" })));
        until("the second one waits", &|| gate.waiting() == 1);
        // the whole time of the queue is the answer of a full one, given at once. Whoever has waited is told a second
        assert!(matches!(rig.call(&json!({ "do": "echo" })), Err(Failure::Busy { retry_after_s: 2 })));
        assert!(matches!(waits.join().unwrap(), Err(Failure::Busy { retry_after_s: 1 })));
        assert!(slow.join().unwrap().is_ok());
    });
}

fn note_of(rig: &Rig) -> Vec<u32> {
    std::fs::read_to_string(rig.file("note")).unwrap_or_default().lines().map(|line| line.parse().unwrap()).collect()
}

fn wait_gone(pid: u32) {
    let until = Instant::now() + Duration::from_secs(5);
    while sys::alive(pid) {
        assert!(Instant::now() < until, "the process {pid} is still there");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_function_that_never_ends_is_ended_and_its_process_with_it() {
    let rig = Rig::new(patient());
    let mut set = set("shop.test", 1, rig.dir.path());
    set.functions[0].time_ms = 300;
    rig.announce(set);
    rig.until_ready("shop.test", 1, 1);
    let began = Instant::now();
    assert_eq!(rig.call(&json!({ "do": "hang", "note": rig.file("note") })), Err(Failure::Timeout));
    assert!(began.elapsed() < Duration::from_secs(3), "{:?}", began.elapsed());
    wait_gone(note_of(&rig)[0]);
    // The place is free again.
    assert!(rig.call(&json!({ "do": "echo" })).is_ok());
}

#[test]
fn a_call_that_ended_without_an_answer_is_not_tried_again() {
    let rig = Rig::with(patient());
    rig.until_ready("shop.test", 1, 1);
    assert!(matches!(rig.call(&json!({ "do": "die", "note": rig.file("note") })), Err(Failure::Failed(why)) if why.contains("without an answer")));
    assert_eq!(note_of(&rig).len(), 1, "a payment is not started twice");
}

#[cfg(target_os = "linux")]
#[test]
fn a_function_that_takes_more_memory_than_it_may_is_ended() {
    let rig = Rig::with(patient());
    assert_eq!(rig.call(&json!({ "do": "eat", "note": rig.file("note") })), Err(Failure::Memory));
    wait_gone(note_of(&rig)[0]);
}

#[test]
fn a_secret_is_neither_in_an_answer_nor_in_the_log() {
    let rig = Rig::with(patient());
    assert_eq!(rig.call(&json!({ "do": "tell the secret" })), Err(Failure::Secret));
    assert!(matches!(rig.call(&json!({ "do": "print" })), Err(Failure::Failed(why)) if why.contains("no answer")));
    assert!(matches!(rig.call(&json!({ "do": "error" })), Err(Failure::Failed(why)) if why.contains("key *** refused") && why.contains("pay.php:7")));
    assert!(rig.log().contains("refused"), "{}", rig.log());
    assert!(!rig.log().contains("sk-test"), "{}", rig.log());
}

#[test]
fn an_answer_over_its_limit_and_a_no_are_told_apart() {
    let rig = Rig::with(patient());
    assert_eq!(rig.call(&json!({ "do": "too much" })), Err(Failure::TooLarge));
    assert_eq!(rig.call(&json!({ "do": "no" })), Err(Failure::No("The cart is empty.".to_string())));
}

#[test]
fn a_webhook_gets_the_raw_bytes_and_its_headers() {
    let rig = Rig::with(patient());
    let body: Vec<u8> = (0..=255u8).collect();
    let call = Call { site: "shop.test", version: 1, name: "test.hook", input: &json!({}), identity: &json!({}), hook: Some((&json!({ "x-signature": "t=1,v1=ab" }), &body)), until: Instant::now() + Duration::from_secs(60) };
    let done = rig.pools.call(&call).unwrap();
    assert_eq!(done.answer, json!({ "status": 202, "type": "t=1,v1=ab" }));
    assert_eq!(done.body, body);
}

#[test]
fn what_a_program_does_after_its_answer_is_done_and_keeps_nobody_waiting() {
    let rig = Rig::with(patient());
    rig.until_ready("shop.test", 1, 1);
    rig.call(&json!({ "do": "after", "after": rig.file("note") })).unwrap();
    assert!(note_of(&rig).is_empty(), "the answer came before the rest of the program ran");
    let until = Instant::now() + Duration::from_secs(5);
    while note_of(&rig).is_empty() {
        assert!(Instant::now() < until, "the program was ended before it was through");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_site_whose_code_does_not_load_says_so_and_is_tried_again() {
    let rig = Rig::new(patient());
    let broken = rig.file("broken");
    std::fs::write(&broken, "").unwrap();
    let mut set = set("shop.test", 1, rig.dir.path());
    set.env.push(("BROKEN_WHILE".to_string(), broken.display().to_string()));
    rig.announce(set);
    assert!(matches!(rig.call(&json!({ "do": "echo" })), Err(Failure::Failed(why)) if why.contains("no sandbox can be started")));
    assert!(rig.log().contains("the site has an error in its code"), "{}", rig.log());
    std::fs::remove_file(&broken).unwrap();
    rig.until_ready("shop.test", 1, 1);
    assert!(rig.call(&json!({ "do": "echo" })).is_ok());
}

#[test]
fn a_site_whose_code_hangs_does_not_keep_the_others_from_starting() {
    let rig = Rig::new(PoolLimits { starts_at_once: 1, ..patient() });
    let mut hangs = set("hangs.test", 1, rig.dir.path());
    hangs.env.push(("START_MS".to_string(), "30000".to_string()));
    rig.announce(hangs);
    thread::sleep(Duration::from_millis(300));
    rig.announce(set("shop.test", 1, rig.dir.path()));
    let began = Instant::now();
    assert!(rig.call(&json!({ "do": "echo" })).is_ok());
    assert!(began.elapsed() < Duration::from_secs(15), "{:?}", began.elapsed());
}

#[test]
fn an_old_and_a_new_version_answer_side_by_side_until_the_old_one_is_stopped() {
    let rig = Rig::with(patient());
    let version = |number: u64| rig.call_of("shop.test", number, &json!({ "do": "echo" }), Duration::from_secs(60)).map(|done| done.answer["version"].clone());
    assert_eq!(version(1).unwrap(), "v1");
    rig.announce(set("shop.test", 2, rig.dir.path()));
    rig.until_ready("shop.test", 2, 1);
    assert_eq!((version(1).unwrap(), version(2).unwrap()), (json!("v1"), json!("v2")));
    thread::scope(|scope| {
        let runs = scope.spawn(|| rig.call_of("shop.test", 1, &json!({ "do": "slow", "ms": 800 }), Duration::from_secs(60)));
        thread::sleep(Duration::from_millis(400));
        assert!(rig.pools.stop("shop.test", 1));
        assert!(runs.join().unwrap().is_ok(), "a call that runs goes on to its end");
    });
    assert_eq!(version(1), Err(Failure::Gone));
    assert_eq!(version(2).unwrap(), "v2");
}

#[test]
fn only_the_live_version_has_sandboxes_that_stand_by() {
    let rig = Rig::with(patient());
    rig.until_ready("shop.test", 1, 1);
    rig.announce(set("shop.test", 2, rig.dir.path()));
    rig.until_ready("shop.test", 2, 1);
    assert!(rig.call(&json!({ "do": "echo" })).is_ok());
    thread::sleep(Duration::from_millis(700));
    let view = rig.pools.view(Some("shop.test"));
    let old = view["sites"]["shop.test"]["versions"].as_array().unwrap().iter().find(|one| one["version"] == 1).unwrap().clone();
    assert_eq!((old["live"].clone(), old["ready"].clone(), old["starting"].clone()), (json!(false), json!(0), json!(0)), "{view}");
}

#[test]
fn a_new_secret_reaches_the_next_call() {
    let rig = Rig::with(patient());
    rig.until_ready("shop.test", 1, 1);
    let mut changed = set("shop.test", 1, rig.dir.path());
    changed.secrets[0].1 = "another-secret-value".to_string();
    rig.announce(changed);
    assert_eq!(rig.call(&json!({ "do": "echo" })).unwrap()["secret_is"], 20);
}

#[test]
fn a_call_takes_the_place_of_a_sandbox_that_nobody_asked_for() {
    let rig = Rig::with(PoolLimits { sandboxes: 1, ..patient() });
    rig.until_ready("shop.test", 1, 1);
    rig.announce(set("other.test", 1, rig.dir.path()));
    assert!(rig.call_of("other.test", 1, &json!({ "do": "echo" }), Duration::from_secs(60)).is_ok());
    assert!(rig.call(&json!({ "do": "echo" })).is_ok());
}

/// A server went into another network, and the sites of both have functions. RED when each network has the whole cap for itself, so that the machine runs twice as
/// many sandboxes as it has memory for, or when a call of the one waits in vain because the sandboxes of the other stand by.
#[test]
fn two_networks_share_the_places_of_the_machine() {
    let together = Arc::default();
    let limits = PoolLimits { sandboxes: 2, ahead: 1, ..patient() };
    let (first, second) = (Rig::beside(limits.clone(), &together), Rig::beside(limits, &together));
    for site in ["one.test", "two.test"] {
        first.announce(set(site, 1, first.dir.path()));
        first.until_ready(site, 1, 1);
    }
    second.announce(set("shop.test", 1, second.dir.path()));
    let all = || first.pools.view(None)["alive"].as_u64().unwrap() + second.pools.view(None)["alive"].as_u64().unwrap();
    // Longer than two looks of a keeper.
    thread::sleep(Duration::from_millis(1200));
    assert_eq!(all(), 2, "the second one starts none ahead");
    assert!(second.call_of("shop.test", 1, &json!({ "do": "echo" }), Duration::from_secs(60)).is_ok(), "a call gets a place");
    assert!(first.call_of("one.test", 1, &json!({ "do": "echo" }), Duration::from_secs(60)).is_ok(), "also one of the first network after it");
    // The places of a network that ended are free.
    first.pools.shutdown();
    second.announce(set("blog.test", 1, second.dir.path()));
    second.until_ready("shop.test", 1, 1);
    second.until_ready("blog.test", 1, 1);
    assert_eq!(together.lock().alive.len(), 1);
}

/// Two calls of another network wait: one came before the call of this one, one after it. RED when a network takes a free place that is for a call that came first.
#[test]
fn a_free_place_is_for_the_call_that_came_first() {
    let together: Arc<Together> = Arc::default();
    let rig = Rig::beside(PoolLimits { sandboxes: 1, ahead: 1, ..patient() }, &together);
    let echo = |wait: u64| rig.call_of("shop.test", 1, &json!({ "do": "echo" }), Duration::from_millis(wait));
    // Other pools that never look: their calls wait as long as the test wants. The first one stands there before a sandbox could be started ahead.
    let other = ("other.test".to_string(), 1);
    let first = together.queue(u64::MAX, &other);
    rig.announce(set("shop.test", 1, rig.dir.path()));
    assert!(matches!(echo(1500), Err(Failure::Busy { .. })), "the place is for the call that waits already");
    thread::scope(|scope| {
        let waits = scope.spawn(|| echo(60_000));
        let until = Instant::now() + Duration::from_secs(60);
        while together.lock().queue.len() < 2 {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(5));
        }
        let _later = together.queue(u64::MAX, &other);
        drop(first);
        assert!(waits.join().unwrap().is_ok(), "nobody is before it any more");
    });
    assert!(together.lock().queue.is_empty());
}

/// RED when a network whose calls come without a pause keeps the only place, or when the one that was there first gets it each time.
#[test]
fn three_networks_with_calls_without_a_pause_share_one_place() {
    let together = Arc::default();
    let limits = PoolLimits { sandboxes: 1, ahead: 1, ..patient() };
    let rigs = [(); 3].map(|()| Rig::beside(limits.clone(), &together));
    for rig in &rigs {
        rig.announce(set("shop.test", 1, rig.dir.path()));
    }
    let answered = [(); 3].map(|()| AtomicUsize::new(0));
    thread::scope(|scope| {
        let until = Instant::now() + Duration::from_secs(60);
        let all_have = || answered.iter().all(|count| count.load(Ordering::SeqCst) >= 3);
        for (rig, count) in rigs.iter().zip(&answered) {
            for _ in 0..2 {
                scope.spawn(move || {
                    while !all_have() && Instant::now() < until {
                        if rig.call_of("shop.test", 1, &json!({ "do": "echo" }), Duration::from_secs(60)).is_ok() {
                            count.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                });
            }
        }
    });
    assert!(answered.iter().all(|count| count.load(Ordering::SeqCst) >= 3), "{answered:?}");
}

/// RED when a call that comes while others wait takes the sandbox that was started for the first of them.
#[test]
fn a_new_call_does_not_go_before_the_ones_that_wait() {
    let together: Arc<Together> = Arc::default();
    let key = ("shop.test".to_string(), 1);
    let (first, second) = (together.queue(1, &key), together.queue(1, &key));
    let _elsewhere = together.queue(2, &key);
    assert_eq!([Some(&first), Some(&second), None].map(|ticket| together.before(1, &key, ticket)), [0, 1, 2]);
    drop(first);
    assert_eq!([Some(&second), None].map(|ticket| together.before(1, &key, ticket)), [0, 1]);
}

#[test]
fn a_call_for_something_that_is_not_there_is_told_so() {
    let rig = Rig::with(patient());
    assert_eq!(rig.call_of("nobody.test", 1, &json!({}), Duration::from_secs(1)), Err(Failure::Gone));
    assert_eq!(rig.call_of("shop.test", 9, &json!({}), Duration::from_secs(1)), Err(Failure::Gone));
    let call = Call { site: "shop.test", version: 1, name: "test.other", input: &json!({}), identity: &json!({}), hook: None, until: Instant::now() };
    assert_eq!(rig.pools.call(&call), Err(Failure::Gone));
}

#[test]
fn a_shutdown_ends_every_process() {
    let rig = Rig::with(patient());
    rig.call(&json!({ "do": "echo", "note": rig.file("note") })).unwrap();
    rig.until_ready("shop.test", 1, 1);
    rig.pools.shutdown();
    let pid = note_of(&rig)[0];
    wait_gone(pid);
    assert_eq!(rig.pools.view(None)["alive"], 0);
    assert_eq!(rig.call(&json!({ "do": "echo" })), Err(Failure::Gone));
}

#[test]
fn many_calls_make_more_sandboxes_stand_by_and_quiet_makes_them_fewer() {
    let set = Arc::new(guest::set("shop.test", 1, std::path::Path::new("/nowhere")));
    let mut entry = Entry { set, id: String::new(), logs: Logs::open(None, &Limits::default()), ready: VecDeque::new(), starting: Vec::new(), wanted: 0, recent: VecDeque::new(), last_call: None, trouble: None, start_ms: 400, counts: Counts::default() };
    let now = Instant::now();
    assert_eq!(entry.ahead(now, 3), 1);
    // Three calls a second, and a start takes 0.4 seconds.
    entry.recent.extend(std::iter::repeat_n(now, 30));
    assert_eq!(entry.ahead(now, 8), 4);
    assert_eq!(entry.ahead(now, 3), 3);
    assert_eq!(entry.ahead(now + RECENT, 3), 1);
}

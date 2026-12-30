use std::{collections::HashSet, path::PathBuf, sync::atomic::{AtomicUsize, Ordering}};

use serde_json::json;

use super::{
    super::{
        direct::Direct,
        guest::{self, set, set_of, Of, BOTH},
    },
    *,
};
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
        Rig::of(Of::Tools, limits)
    }

    fn of(of: Of, limits: PoolLimits) -> Rig {
        let rig = Rig::new(limits);
        rig.announce(set_of(of, "shop.test", 1, rig.dir.path()));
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

/// Runs a test for PHP and for a program that the site brings.
fn for_both(test: impl Fn(Of, Rig)) {
    for of in BOTH {
        println!("{of:?}");
        test(of, Rig::of(of, patient()));
    }
}

fn patient() -> PoolLimits {
    // The machines of the tests are busy: a start may take long, and that is not what is tested.
    PoolLimits { queue_wait: Duration::from_secs(60), start_wait: Duration::from_secs(60), ..PoolLimits::default() }
}

#[test]
fn a_call_finds_a_sandbox_that_stands_by_and_gets_its_answer() {
    for_both(|_, rig| {
        rig.until_ready("shop.test", 1, 1);
        let done = rig.call_of("shop.test", 1, &json!({ "do": "echo", "cart_id": 7 }), Duration::from_secs(30)).unwrap();
        assert!(!done.cold);
        let answer = &done.answer;
        assert_eq!(answer["input"]["cart_id"], 7);
        assert_eq!(answer["identity"]["sub"], "u7");
        assert_eq!(answer["secret_is"], 18);
    });
}

#[test]
fn nothing_of_a_call_is_there_for_the_next_one() {
    for_both(|_, rig| {
        let first = rig.call(&json!({ "do": "leave", "value": 99 })).unwrap();
        for _ in 0..5 {
            let next = rig.call(&json!({ "do": "seen" })).unwrap();
            assert_eq!(next["seen"], 0);
            assert_ne!(next["pid"], first["pid"]);
        }
    });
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
    for_both(|_, rig| {
        rig.until_ready("shop.test", 1, 1);
        assert!(matches!(rig.call(&json!({ "do": "die", "note": rig.file("note") })), Err(Failure::Failed(why)) if why.contains("without an answer")));
        assert_eq!(note_of(&rig).len(), 1, "a payment is not started twice");
    });
}

#[cfg(target_os = "linux")]
#[test]
fn a_function_that_takes_more_memory_than_it_may_is_ended() {
    for_both(|_, rig| {
        assert_eq!(rig.call(&json!({ "do": "eat", "note": rig.file("note") })), Err(Failure::Memory));
        wait_gone(note_of(&rig)[0]);
    });
}

#[test]
fn a_secret_is_neither_in_an_answer_nor_in_the_log() {
    for_both(|_, rig| {
        assert_eq!(rig.call(&json!({ "do": "tell the secret" })), Err(Failure::Secret));
        assert!(matches!(rig.call(&json!({ "do": "print" })), Err(Failure::Failed(why)) if why.contains("no answer")));
        assert!(matches!(rig.call(&json!({ "do": "error" })), Err(Failure::Failed(why)) if why.contains("key *** refused") && why.contains("pay.php:7")));
        assert!(rig.log().contains("refused"), "{}", rig.log());
        assert!(!rig.log().contains("sk-test"), "{}", rig.log());
    });
}

#[test]
fn an_answer_over_its_limit_and_a_no_are_told_apart() {
    for_both(|_, rig| {
        assert_eq!(rig.call(&json!({ "do": "too much" })), Err(Failure::TooLarge));
        assert_eq!(rig.call(&json!({ "do": "no" })), Err(Failure::No("The cart is empty.".to_string())));
    });
}

#[test]
fn a_webhook_gets_the_raw_bytes_and_its_headers() {
    for_both(|of, rig| {
        let body: Vec<u8> = (0..=255u8).collect();
        let call = Call { site: "shop.test", version: 1, name: "test.hook", input: &json!({}), identity: &json!({}), hook: Some((&json!({ "x-signature": "t=1,v1=ab" }), &body)), until: Instant::now() + Duration::from_secs(60) };
        let done = rig.pools.call(&call).unwrap();
        let names = match of {
            Of::Tools => Value::Null,
            Of::TheSite => json!(["HOOK_KEY"]),
        };
        assert_eq!(done.answer, json!({ "status": 202, "type": "t=1,v1=ab", "names": names }));
        assert_eq!(done.body, body);
    });
}

#[test]
fn what_a_program_does_after_its_answer_is_done_and_keeps_nobody_waiting() {
    for_both(|_, rig| {
        rig.until_ready("shop.test", 1, 1);
        rig.call(&json!({ "do": "after", "after": rig.file("note") })).unwrap();
        assert!(note_of(&rig).is_empty(), "the answer came before the rest of the program ran");
        let until = Instant::now() + Duration::from_secs(5);
        while note_of(&rig).is_empty() {
            assert!(Instant::now() < until, "the program was ended before it was through");
            thread::sleep(Duration::from_millis(10));
        }
    });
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
    for_both(|of, rig| {
        let version = |number: u64| rig.call_of("shop.test", number, &json!({ "do": "echo" }), Duration::from_secs(60)).map(|done| done.answer["version"].clone());
        assert_eq!(version(1).unwrap(), "v1");
        rig.announce(set_of(of, "shop.test", 2, rig.dir.path()));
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
    });
}

#[test]
fn only_the_live_version_has_sandboxes_that_stand_by() {
    for_both(|of, rig| {
        rig.until_ready("shop.test", 1, 1);
        rig.announce(set_of(of, "shop.test", 2, rig.dir.path()));
        rig.until_ready("shop.test", 2, 1);
        assert!(rig.call(&json!({ "do": "echo" })).is_ok());
        thread::sleep(Duration::from_millis(700));
        let view = rig.pools.view(Some("shop.test"));
        let old = view["sites"]["shop.test"]["versions"].as_array().unwrap().iter().find(|one| one["version"] == 1).unwrap().clone();
        assert_eq!((old["live"].clone(), old["ready"].clone(), old["starting"].clone()), (json!(false), json!(0), json!(0)), "{view}");
    });
}

#[test]
fn a_new_secret_reaches_the_next_call() {
    for_both(|of, rig| {
        rig.until_ready("shop.test", 1, 1);
        let mut changed = set_of(of, "shop.test", 1, rig.dir.path());
        changed.secrets[0].1 = "another-secret-value".to_string();
        rig.announce(changed);
        assert_eq!(rig.call(&json!({ "do": "echo" })).unwrap()["secret_is"], 20);
    });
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
    for_both(|_, rig| {
        assert_eq!(rig.call_of("nobody.test", 1, &json!({}), Duration::from_secs(1)), Err(Failure::Gone));
        assert_eq!(rig.call_of("shop.test", 9, &json!({}), Duration::from_secs(1)), Err(Failure::Gone));
        let call = Call { site: "shop.test", version: 1, name: "test.other", input: &json!({}), identity: &json!({}), hook: None, until: Instant::now() };
        assert_eq!(rig.pools.call(&call), Err(Failure::Gone));
    });
}

#[test]
fn a_shutdown_ends_every_process() {
    for_both(|_, rig| {
        rig.call(&json!({ "do": "echo", "note": rig.file("note") })).unwrap();
        rig.until_ready("shop.test", 1, 1);
        rig.pools.shutdown();
        let pid = note_of(&rig)[0];
        wait_gone(pid);
        assert_eq!(rig.pools.view(None)["alive"], 0);
        assert_eq!(rig.call(&json!({ "do": "echo" })), Err(Failure::Gone));
    });
}

#[test]
fn many_calls_make_more_sandboxes_stand_by_and_quiet_makes_them_fewer() {
    let set = Arc::new(guest::set("shop.test", 1, std::path::Path::new("/nowhere")));
    let mut entry = Entry { start_ms: 400, ..Entry::new(set, String::new(), Logs::open(None, &Limits::default())) };
    let now = Instant::now();
    assert_eq!(entry.ahead(now, 3), 1);
    // Three calls a second, and a start takes 0.4 seconds.
    entry.recent.extend(std::iter::repeat_n(now, 30));
    assert_eq!(entry.ahead(now, 8), 4);
    assert_eq!(entry.ahead(now, 3), 3);
    assert_eq!(entry.ahead(now + RECENT, 3), 1);
}

#[test]
fn a_function_gets_only_its_own_variables() {
    let rig = Rig::of(Of::TheSite, patient());
    rig.until_ready("shop.test", 1, 1);
    // `test.hook` holds HOOK_KEY, and nothing of it is here: not its name, and not in what the program had before its call.
    let seen = rig.call(&json!({ "do": "variables" })).unwrap();
    assert_eq!(seen, json!({ "names": ["PAY_KEY"], "first_frame": ["functions", "site", "version"], "has_secrets": [false, false] }));
}

/// Fails each start with the same reason, counts the starts and the versions that are over.
struct Refusing {
    why: NoStart,
    starts: AtomicUsize,
    over: std::sync::Mutex<Vec<(String, u64)>>,
}

impl Start for Refusing {
    fn start(&self, _: &Arc<FunctionSet>, _: &Arc<Logs>) -> Result<Box<dyn Cell>, NoStart> {
        panic!("a sandbox starts before its program is ready")
    }

    fn make_ready(&self, _: &Arc<FunctionSet>) -> Result<(), NoStart> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        // As long as a compiler works at least: the calls that wait meanwhile ask for no second one.
        thread::sleep(Duration::from_millis(100));
        Err(self.why.clone())
    }

    fn over(&self, site: &str, version: u64) -> Later {
        self.over.lock().unwrap().push((site.to_string(), version));
        None
    }
}

/// Calls a version of whose program no sandbox starts, twenty times at once and then once more. Gives the last answer, the starts and the log.
fn call_without_a_program(why: NoStart) -> (Failure, usize, String) {
    let starter = Arc::new(Refusing { why, starts: AtomicUsize::new(0), over: Default::default() });
    let pools = Pools::start(patient(), Arc::clone(&starter) as Arc<dyn Start>, &Arc::default());
    let rig = Rig { pools, logs: Logs::open(None, &Limits::default()), dir: Scratch::new("pool") };
    rig.announce(set_of(Of::TheSite, "shop.test", 1, rig.dir.path()));
    thread::scope(|scope| {
        for _ in 0..20 {
            scope.spawn(|| rig.call(&json!({ "do": "echo" })).unwrap_err());
        }
    });
    thread::sleep(Duration::from_millis(1200));
    let last = rig.call(&json!({ "do": "echo" })).unwrap_err();
    let starts = starter.starts.load(Ordering::SeqCst);
    assert!(starter.over.lock().unwrap().is_empty());
    rig.pools.stop("shop.test", 1);
    assert_eq!(*starter.over.lock().unwrap(), [("shop.test".to_string(), 1)], "whoever kept something for the version hears of its end");
    (last, starts, rig.log())
}

#[test]
fn a_program_over_a_limit_of_the_server_is_not_compiled_again_for_an_hour() {
    let (last, starts, log) = call_without_a_program(NoStart::OverLimit("compiling server/own.wasm took longer than the 60 seconds".to_string()));
    assert!(matches!(last, Failure::Busy { retry_after_s: 3000..=3600 }), "{last:?}");
    assert_eq!(starts, 1, "{log}");
    assert!(log.contains("longer than the 60 seconds") && log.contains("in 60 minutes"), "{log}");
}

/// A compiler that ends without a word is no proof against the program. It is tried again, but each try costs a processor, so the pauses grow fast.
#[test]
fn a_program_that_was_not_compiled_is_tried_again_after_pauses_that_grow_to_an_hour() {
    let (last, starts, log) = call_without_a_program(NoStart::Failed("server/own.wasm was not compiled: signal 11".to_string()));
    assert!(matches!(last, Failure::Busy { .. } | Failure::Failed(_)), "{last:?}");
    assert!(starts >= 2 && log.contains("the next try is in 1 seconds") && log.contains("the next try is in 4 seconds"), "{starts} {log}");
    assert!(PROGRAM_TRIES.windows(2).all(|pair| pair[0] < pair[1]) && PROGRAM_TRIES.last() == Some(&3600));
}

#[test]
fn a_broken_program_is_an_error_with_its_name_and_no_loop_of_starts() {
    let (last, starts, log) = call_without_a_program(NoStart::Broken("server/own.wasm cannot run: it has no start".to_string()));
    assert!(matches!(&last, Failure::Failed(why) if why.contains("server/own.wasm")), "{last:?}");
    assert_eq!(starts, 1, "{log}");
    assert!(log.contains("server/own.wasm"), "{log}");
}

#[test]
fn a_start_that_failed_for_another_reason_is_tried_again() {
    let (last, starts, log) = call_without_a_program(NoStart::Failed("the disk is full".to_string()));
    assert!(matches!(&last, Failure::Failed(why) if why.contains("the disk is full")), "{last:?}");
    assert!(starts >= 2, "{starts} {log}");
}

/// Has a compiler that begins when the test lets it.
struct Waits {
    direct: Direct,
    begins: Mutex<bool>,
    changed: Condvar,
}

impl Waits {
    fn begin(&self) {
        *self.begins.lock().unwrap() = true;
        self.changed.notify_all();
    }
}

impl Start for Waits {
    fn start(&self, set: &Arc<FunctionSet>, logs: &Arc<Logs>) -> Result<Box<dyn Cell>, NoStart> {
        self.direct.start(set, logs)
    }

    fn make_ready(&self, set: &Arc<FunctionSet>) -> Result<(), NoStart> {
        match &set.runtime {
            Runtime::FromTools { .. } => panic!("a package has nothing to compile for one site"),
            Runtime::OfTheSite { .. } => drop(self.changed.wait_while(self.begins.lock().unwrap(), |begins| !*begins).unwrap()),
        }
        Ok(())
    }
}

/// Waits until `count` calls of `version` wait.
fn until_waiting(rig: &Rig, version: u64, count: u64) {
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        let view = rig.pools.view(Some("shop.test"));
        let one = view["sites"]["shop.test"]["versions"].as_array().unwrap().iter().find(|one| one["version"] == version).unwrap().clone();
        if one["waiting"] == count {
            return;
        }
        assert!(Instant::now() < until, "{view}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// Somebody opens a preview whose program is not compiled yet, and calls it more often than calls of the site may run. The shop itself goes on.
#[test]
fn calls_that_wait_for_a_program_take_no_place_from_the_version_that_is_ready() {
    let starter = Arc::new(Waits { direct: Direct::new(), begins: Mutex::new(false), changed: Condvar::new() });
    let limits = PoolLimits { running_per_site: 2, queue: 3, ..patient() };
    let rig = Rig { pools: Pools::start(limits, Arc::clone(&starter) as Arc<dyn Start>, &Arc::default()), logs: Logs::open(None, &Limits::default()), dir: Scratch::new("pool") };
    rig.announce(set_of(Of::Tools, "shop.test", 1, rig.dir.path()));
    let mut preview = set_of(Of::TheSite, "shop.test", 2, &rig.dir.path().join("preview"));
    preview.live = false;
    preview.functions.iter_mut().for_each(|function| function.time_ms = 60_000);
    rig.announce(preview);
    rig.until_ready("shop.test", 1, 1);
    let echo = json!({ "do": "echo" });
    thread::scope(|scope| {
        let wait: Vec<_> = (0..3).map(|_| scope.spawn(|| rig.call_of("shop.test", 2, &echo, Duration::from_secs(60)))).collect();
        until_waiting(&rig, 2, 3);
        // As many wait as may: the next one is told at once to come back.
        assert_eq!(rig.call_of("shop.test", 2, &echo, Duration::from_secs(60)), Err(Failure::Busy { retry_after_s: PROGRAM_AGAIN_S }));
        assert!(wait.iter().all(|call| !call.is_finished()), "it did not wait for the ones before it");
        let live = rig.call_of("shop.test", 1, &echo, Duration::from_secs(20));
        starter.begin();
        assert!(live.is_ok(), "{live:?}");
        for call in wait {
            assert!(call.join().unwrap().unwrap().cold);
        }
    });
}

/// Starts sandboxes of which the test says how long the processors worked for them, and how many end when they are ready.
struct Made {
    direct: Direct,
    spent: Mutex<Spent>,
    ends: Mutex<(usize, Ended)>,
    starts: AtomicUsize,
}

struct MadeCell {
    cell: Box<dyn Cell>,
    made: Arc<Made>,
    ended: Option<Ended>,
}

impl Made {
    fn new(spent: Spent) -> Arc<Made> {
        Arc::new(Made { direct: Direct::new(), spent: Mutex::new(spent), ends: Mutex::new((0, Ended::ByItself(String::new()))), starts: AtomicUsize::new(0) })
    }

    /// The next `count` sandboxes end this way.
    fn end(&self, count: usize, how: fn(String) -> Ended) {
        *self.ends.lock().unwrap() = (count, how("exit code 0".to_string()));
    }

    fn starts(&self) -> usize {
        self.starts.load(Ordering::SeqCst)
    }

    /// A runner with one site, whose version is not announced yet.
    fn rig(self: &Arc<Made>) -> Rig {
        Rig { pools: Pools::start(patient(), Arc::new(Starter(Arc::clone(self))), &Arc::default()), logs: Logs::open(None, &Limits::default()), dir: Scratch::new("pool") }
    }
}

struct Starter(Arc<Made>);

impl Start for Starter {
    fn start(&self, set: &Arc<FunctionSet>, logs: &Arc<Logs>) -> Result<Box<dyn Cell>, NoStart> {
        let cell = self.0.direct.start(set, logs)?;
        self.0.starts.fetch_add(1, Ordering::SeqCst);
        let mut ends = self.0.ends.lock().unwrap();
        let ended = (ends.0 > 0).then(|| ends.1.clone());
        ends.0 = ends.0.saturating_sub(1);
        Ok(Box::new(MadeCell { cell, made: Arc::clone(&self.0), ended }))
    }
}

impl Cell for MadeCell {
    fn stream(&self) -> &UnixStream {
        self.cell.stream()
    }

    fn grant(&mut self, function: &Function) -> Result<(), String> {
        self.cell.grant(function)
    }

    fn ended(&mut self) -> Option<Ended> {
        self.ended.clone().or_else(|| self.cell.ended())
    }

    fn kill(&mut self) {
        self.cell.kill();
    }

    fn grown_kib(&self) -> Option<u64> {
        self.cell.grown_kib()
    }

    fn spent(&self) -> Spent {
        *self.made.spent.lock().unwrap()
    }

    fn name(&self) -> String {
        self.cell.name()
    }
}

impl Rig {
    fn ready(&self) -> u64 {
        self.pools.view(Some("shop.test"))["sites"]["shop.test"]["versions"][0]["ready"].as_u64().unwrap()
    }

    fn until(&self, what: &str, is_so: impl Fn() -> bool) {
        let until = Instant::now() + Duration::from_secs(60);
        while !is_so() {
            assert!(Instant::now() < until, "{what}: {} {}", self.pools.view(None), self.log());
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Longer than the keeper sleeps, twice: what it would do it has done.
const KEEPER: Duration = Duration::from_millis(1200);

/// A program could use the sandbox that waits for a call to compute for itself, on every server and all day.
#[test]
fn a_sandbox_that_computes_while_nobody_calls_it_is_ended_and_no_other_one_stands_by() {
    // The start of a program takes time too. It counts for all sandboxes together, and not for this one.
    let start = Duration::from_secs(4);
    let made = Made::new(Spent::Known(start));
    let rig = made.rig();
    rig.announce(set("shop.test", 1, rig.dir.path()));
    rig.until_ready("shop.test", 1, 1);
    *made.spent.lock().unwrap() = Spent::Known(start + STANDS_BY_MAY);
    thread::sleep(KEEPER);
    assert!(rig.ready() == 1 && !rig.log().contains("while nobody called it"), "{}", rig.log());
    *made.spent.lock().unwrap() = Spent::Known(start + STANDS_BY_MAY + Duration::from_millis(10));
    rig.until("it is ended", || rig.ready() == 0);
    assert!(rig.log().contains("computed for 1010 ms while nobody called it"), "{}", rig.log());
    // The site goes on: a call has a sandbox started for it, and none stands by after that.
    assert!(rig.call_of("shop.test", 1, &json!({ "do": "echo" }), Duration::from_secs(60)).unwrap().cold);
    thread::sleep(KEEPER);
    assert_eq!((rig.ready(), made.starts()), (0, 2), "{}", rig.log());
}

/// A program computes before it says that it is ready, which no limit for the time after that sees.
#[test]
fn a_program_that_computes_before_it_is_ready_has_no_second_sandbox_that_nobody_called() {
    let made = Made::new(Spent::Known(UNASKED_MAY + Duration::from_secs(1)));
    let rig = made.rig();
    rig.announce(set("shop.test", 1, rig.dir.path()));
    rig.until("the log names the time", || rig.log().contains("the processors worked 31000 ms for sandboxes that nobody called"));
    // The one that is there may answer a call. After it none is started.
    assert!(rig.call(&json!({ "do": "echo" })).is_ok());
    thread::sleep(KEEPER);
    assert_eq!((rig.ready(), made.starts()), (0, 1), "{}", rig.log());
}

/// A program says that it is ready and ends. The next one would do the same, all day and without one call.
#[test]
fn sandboxes_that_end_by_themselves_before_a_call_are_not_replaced_for_ever() {
    let made = Made::new(Spent::Known(Duration::ZERO));
    made.end(usize::MAX, Ended::ByItself);
    let rig = made.rig();
    rig.announce(set("shop.test", 1, rig.dir.path()));
    rig.until("the log says it", || rig.log().contains("3 sandboxes in a row ended by themselves before a call came: none stands by"));
    thread::sleep(KEEPER);
    assert_eq!(made.starts(), 3, "{}", rig.log());
    // One start for a call, and not one after the other for as long as it waits.
    assert!(matches!(rig.call(&json!({ "do": "echo" })), Err(Failure::Failed(why)) if why.contains("4 sandboxes in a row")), "{}", rig.log());
    assert_eq!(made.starts(), 4, "{}", rig.log());
}

/// The engine that serves all sites with PHP may end because of one of them. The others keep the sandboxes that stand by.
#[test]
fn sandboxes_that_end_because_of_others_are_replaced() {
    let made = Made::new(Spent::Known(Duration::ZERO));
    made.end(8, Ended::ByOthers);
    let rig = made.rig();
    rig.announce(set("shop.test", 1, rig.dir.path()));
    rig.until_ready("shop.test", 1, 1);
    rig.until("eight have ended", || made.starts() == 9);
    thread::sleep(KEEPER);
    assert!(rig.ready() == 1 && !rig.log().contains("none stands by"), "{}", rig.log());
}

#[test]
fn an_answered_call_begins_the_count_of_the_ends_anew() {
    let made = Made::new(Spent::Known(Duration::ZERO));
    made.end(2, Ended::ByItself);
    let rig = made.rig();
    rig.announce(set("shop.test", 1, rig.dir.path()));
    // Two end, the third one stands by and gets the call; the fourth one stands by.
    rig.until("the third one stands by", || made.starts() == 3 && rig.ready() == 1);
    assert!(rig.call(&json!({ "do": "echo" })).is_ok());
    rig.until("the fourth one stands by", || made.starts() == 4 && rig.ready() == 1);
    made.end(2, Ended::ByItself);
    assert!(rig.call(&json!({ "do": "echo" })).is_ok());
    rig.until("the seventh one stands by", || made.starts() == 7 && rig.ready() == 1);
    thread::sleep(KEEPER);
    assert!(rig.ready() == 1 && !rig.log().contains("none stands by"), "{}", rig.log());
}

/// "Not known" is not "nothing": a sandbox of which nobody can say what it does does not stand by.
#[test]
fn a_sandbox_that_cannot_be_measured_does_not_stand_by() {
    for spent in [Spent::NotKnown, Spent::Gone] {
        let made = Made::new(spent);
        let rig = made.rig();
        rig.announce(set("shop.test", 1, rig.dir.path()));
        rig.until("the log says it", || rig.log().contains("cannot measure what a sandbox computes"));
        thread::sleep(KEEPER);
        assert_eq!((rig.ready(), made.starts()), (0, 1), "{spent:?} {}", rig.log());
        assert!(rig.call(&json!({ "do": "echo" })).is_ok(), "{spent:?}");
    }
}

/// The runner had too many files open for a moment. That says nothing about the programs, and all sites would lose their sandboxes.
#[test]
fn one_look_that_failed_ends_no_sandbox() {
    let spent = Arc::new(Mutex::new(Spent::NotKnown));
    let mut spare = Spare::new(Box::new(Prints { stream: UnixStream::pair().unwrap().0, spent: Arc::clone(&spent), looks: AtomicUsize::new(0), ended: None }), Duration::ZERO);
    let since = spare.since;
    let mut look = |said: Spent, after_s: u64| {
        *spent.lock().unwrap() = said;
        spare.look(since + Duration::from_secs(after_s))
    };
    // Three bad moments, a minute apart, and between them the system said it.
    for at in [60, 120, 180] {
        assert!(matches!(look(Spent::NotKnown, at), Look::Rests), "{at}");
        assert!(matches!(look(Spent::NotKnown, at + MEASURED_WITHIN.as_secs()), Look::Rests), "{at}");
        assert!(matches!(look(Spent::Known(Duration::ZERO), at + 3), Look::Rests), "{at}");
    }
    assert!(matches!(look(Spent::NotKnown, 600), Look::Rests));
    assert!(matches!(look(Spent::NotKnown, 603), Look::NotMeasured));
}

/// A program of which the test writes the output, and which counts how often somebody asks for its time.
struct Prints {
    stream: UnixStream,
    spent: Arc<Mutex<Spent>>,
    looks: AtomicUsize,
    ended: Option<Ended>,
}

impl Cell for Prints {
    fn stream(&self) -> &UnixStream {
        &self.stream
    }

    fn grant(&mut self, _: &Function) -> Result<(), String> {
        Ok(())
    }

    fn ended(&mut self) -> Option<Ended> {
        self.ended.clone()
    }

    fn kill(&mut self) {}

    fn grown_kib(&self) -> Option<u64> {
        None
    }

    fn spent(&self) -> Spent {
        self.looks.fetch_add(1, Ordering::SeqCst);
        *self.spent.lock().unwrap()
    }

    fn name(&self) -> String {
        "prints".to_string()
    }
}

/// A call may find a sandbox that ended before the keeper has seen it.
#[test]
fn a_sandbox_that_ended_counts_also_when_a_call_finds_it() {
    let limits = PoolLimits::default();
    // Nobody starts its keeper.
    let pools = Pools { limits, starter: Arc::new(Direct::new()), together: Arc::default(), number: 1, state: Mutex::new(State::default()), changed: Condvar::new() };
    let mut entry = Entry::new(Arc::new(set("shop.test", 1, std::path::Path::new("/nowhere"))), String::new(), Logs::open(None, &Limits::default()));
    let cell = Prints { stream: UnixStream::pair().unwrap().0, spent: Arc::new(Mutex::new(Spent::Gone)), looks: AtomicUsize::new(0), ended: Some(Ended::ByItself("exit code 0".to_string())) };
    entry.ready.push_back(Spare::new(Box::new(cell), Duration::from_secs(2)));
    let key: Key = ("shop.test".to_string(), 1);
    pools.lock().sets.insert(key.clone(), entry);
    assert!(pools.take(&key, Instant::now()).is_err());
    let unasked = pools.lock().sets[&key].unasked;
    assert_eq!((unasked.ends, unasked.worked), (1, Duration::from_secs(2)));
}

/// The runner would open a file of the system for each byte, and the time for it counts for nobody.
#[test]
fn the_system_is_not_asked_for_each_byte_that_a_program_prints() {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let program = thread::spawn(move || {
        let mut out = theirs.try_clone().unwrap();
        out.write_all(&vec![b'x'; frame::MOST_NOISE]).unwrap();
        out.write_all(frame::MAGIC).unwrap();
        frame::write(&mut out, Kind::Ready, b"").unwrap();
        // The other end stays open until everything is read.
        theirs
    });
    let mut cell = Prints { stream: ours, spent: Arc::new(Mutex::new(Spent::Known(Duration::from_millis(70)))), looks: AtomicUsize::new(0), ended: None };
    let (worked, began) = (AtomicU64::new(0), Instant::now());
    let dir = Scratch::new("pool");
    prepare(&mut cell, &set("shop.test", 1, dir.path()), &Logs::open(None, &Limits::default()), began + Duration::from_secs(60), &worked).unwrap();
    let most = began.elapsed().as_millis() / LOOK_EVERY.as_millis() + 2;
    let looks = cell.looks.load(Ordering::SeqCst);
    assert!(looks as u128 <= most && worked.load(Ordering::SeqCst) == 70, "{looks} looks, at most {most}");
    drop(program.join().unwrap());
}

#[test]
fn after_an_hour_sandboxes_may_stand_by_again() {
    let mut entry = Entry::new(Arc::new(guest::set("shop.test", 1, std::path::Path::new("/nowhere"))), String::new(), Logs::open(None, &Limits::default()));
    let now = Instant::now();
    entry.went_unasked(1, UNASKED_MAY + Duration::from_secs(1), None);
    entry.judge(1, now);
    assert_eq!(entry.ahead(now, 3), 0);
    entry.judge(1, now + UNASKED_FOR - Duration::from_secs(1));
    assert_eq!(entry.ahead(now, 3), 0);
    entry.judge(1, now + UNASKED_FOR);
    assert_eq!((entry.ahead(now, 3), entry.unasked.worked), (1, Duration::ZERO));
}

/// Has a host that never starts, although the compiler said that all is well.
struct NoHost {
    compiled: AtomicUsize,
    starts: AtomicUsize,
}

impl Start for NoHost {
    fn start(&self, _: &Arc<FunctionSet>, _: &Arc<Logs>) -> Result<Box<dyn Cell>, NoStart> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        Err(NoStart::NotMade("the compiled program is damaged".to_string()))
    }

    fn make_ready(&self, _: &Arc<FunctionSet>) -> Result<(), NoStart> {
        self.compiled.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[test]
fn a_program_that_the_host_cannot_load_is_compiled_again_after_the_pauses_of_a_compiler() {
    let starter = Arc::new(NoHost { compiled: AtomicUsize::new(0), starts: AtomicUsize::new(0) });
    let rig = Rig { pools: Pools::start(patient(), Arc::clone(&starter) as Arc<dyn Start>, &Arc::default()), logs: Logs::open(None, &Limits::default()), dir: Scratch::new("pool") };
    rig.announce(set_of(Of::TheSite, "shop.test", 1, rig.dir.path()));
    rig.until("the second pause is longer", || rig.log().contains("the next try is in 4 seconds"));
    assert_eq!((starter.compiled.load(Ordering::SeqCst), starter.starts.load(Ordering::SeqCst)), (2, 2), "{}", rig.log());
}

/// The call of the first network waits for the compiler, which may take minutes. It stands in no queue for the one place that there is.
#[test]
fn a_call_that_waits_for_its_program_holds_no_place_of_another_network() {
    let together: Arc<Together> = Arc::default();
    let limits = || PoolLimits { sandboxes: 1, ..patient() };
    let starter = Arc::new(Waits { direct: Direct::new(), begins: Mutex::new(false), changed: Condvar::new() });
    let first = Rig { pools: Pools::start(limits(), Arc::clone(&starter) as Arc<dyn Start>, &together), logs: Logs::open(None, &Limits::default()), dir: Scratch::new("pool") };
    first.announce(set_of(Of::TheSite, "shop.test", 1, first.dir.path()));
    let second = Rig::beside(limits(), &together);
    second.announce(set("other.test", 1, second.dir.path()));
    thread::scope(|scope| {
        let waits = scope.spawn(|| first.call(&json!({ "do": "echo" })));
        until_waiting(&first, 1, 1);
        // It would wait for as long as the compiler of the first one, which this test does not let begin.
        assert!(second.call_of("other.test", 1, &json!({ "do": "echo" }), Duration::from_secs(20)).is_ok(), "{}", second.log());
        assert!(!waits.is_finished(), "{}", first.log());
        starter.begin();
        assert!(waits.join().unwrap().is_ok(), "{}", first.log());
    });
}

/// Its host does not come, and `at_once` starts wait for it.
struct OneHost {
    at_once: usize,
    waiting: Mutex<usize>,
    changed: Condvar,
}

impl Start for OneHost {
    fn start(&self, _: &Arc<FunctionSet>, _: &Arc<Logs>) -> Result<Box<dyn Cell>, NoStart> {
        let mut waiting = self.waiting.lock().unwrap();
        *waiting += 1;
        self.changed.notify_all();
        drop(self.changed.wait_while(waiting, |waiting| *waiting < self.at_once).unwrap());
        Err(NoStart::NotMade("the host did not come".to_string()))
    }
}

/// One event, and not one for each start that waited: the site would have no functions for an hour.
#[test]
fn a_host_that_did_not_come_is_one_failure_for_all_who_waited_for_it() {
    let starter = Arc::new(OneHost { at_once: 4, waiting: Mutex::new(0), changed: Condvar::new() });
    let rig = Rig { pools: Pools::start(patient(), Arc::clone(&starter) as Arc<dyn Start>, &Arc::default()), logs: Logs::open(None, &Limits::default()), dir: Scratch::new("pool") };
    rig.announce(set_of(Of::TheSite, "shop.test", 1, rig.dir.path()));
    thread::scope(|scope| {
        let calls: Vec<_> = (0..4).map(|_| scope.spawn(|| rig.call(&json!({ "do": "echo" })))).collect();
        for call in calls {
            assert!(matches!(call.join().unwrap(), Err(Failure::Failed(why)) if why.contains("the host did not come")), "{}", rig.log());
        }
    });
    // The other three have ended by then too.
    thread::sleep(KEEPER);
    let said: Vec<String> = rig.logs.tail(1000).into_iter().filter(|line| line.contains("the host did not come")).collect();
    assert!(!said.is_empty() && said[0].contains("the next try is in 1 seconds"), "{said:?}");
    assert!(!rig.log().contains("the next try is in 60 seconds"), "{said:?}");
}

/// Its first start lasts until the test lets it go on, and fails then.
struct FailsLate {
    direct: Direct,
    began: AtomicUsize,
    goes_on: Mutex<bool>,
    changed: Condvar,
}

impl Start for FailsLate {
    fn start(&self, set: &Arc<FunctionSet>, logs: &Arc<Logs>) -> Result<Box<dyn Cell>, NoStart> {
        if self.began.fetch_add(1, Ordering::SeqCst) > 0 {
            return self.direct.start(set, logs);
        }
        drop(self.changed.wait_while(self.goes_on.lock().unwrap(), |goes_on| !*goes_on).unwrap());
        Err(NoStart::Broken("the old one has no start".to_string()))
    }
}

/// "Broken" is not tried again until the site has another program. It has another one by now.
#[test]
fn what_a_late_start_says_of_the_old_program_is_not_noted_for_the_new_one() {
    let starter = Arc::new(FailsLate { direct: Direct::new(), began: AtomicUsize::new(0), goes_on: Mutex::new(false), changed: Condvar::new() });
    let rig = Rig { pools: Pools::start(patient(), Arc::clone(&starter) as Arc<dyn Start>, &Arc::default()), logs: Logs::open(None, &Limits::default()), dir: Scratch::new("pool") };
    rig.announce(set("shop.test", 1, rig.dir.path()));
    rig.until("the first start has begun", || starter.began.load(Ordering::SeqCst) == 1);
    let mut new = set("shop.test", 1, rig.dir.path());
    new.env.push(("NEW".to_string(), "1".to_string()));
    rig.announce(new);
    *starter.goes_on.lock().unwrap() = true;
    starter.changed.notify_all();
    rig.until_ready("shop.test", 1, 1);
    // The old start has ended by then too.
    thread::sleep(KEEPER);
    assert!(rig.call(&json!({ "do": "echo" })).is_ok(), "{}", rig.log());
    assert!(!rig.log().contains("the old one has no start"), "{}", rig.log());
}

#[test]
fn after_a_restart_a_call_waits_for_its_program() {
    let starter = Arc::new(Waits { direct: Direct::new(), begins: Mutex::new(false), changed: Condvar::new() });
    // Two sandboxes for all sites, and five sites that wait for the compiler.
    let limits = PoolLimits { sandboxes: 2, queue_wait: Duration::from_millis(50), ..patient() };
    let rig = Rig { pools: Pools::start(limits, Arc::clone(&starter) as Arc<dyn Start>, &Arc::default()), logs: Logs::open(None, &Limits::default()), dir: Scratch::new("pool") };
    for site in ["a.test", "b.test", "c.test", "d.test", "shop.test"] {
        let mut set = set_of(Of::TheSite, site, 1, &rig.dir.path().join(site));
        set.functions.iter_mut().for_each(|function| function.time_ms = if site == "a.test" { 400 } else { 30_000 });
        rig.announce(set);
    }
    // The others notice nothing: a site without a program of its own gets its sandbox.
    rig.announce(set_of(Of::Tools, "php.test", 1, rig.dir.path()));
    rig.until_ready("php.test", 1, 1);
    assert!(rig.call_of("php.test", 1, &json!({ "do": "echo" }), Duration::from_secs(60)).is_ok());
    // A call waits as long as its function may run, and longer than one that waits for its turn. Then it is told to come back.
    let began = Instant::now();
    let early = rig.call_of("a.test", 1, &json!({ "do": "echo" }), Duration::from_secs(60));
    assert_eq!(early, Err(Failure::Busy { retry_after_s: PROGRAM_AGAIN_S }));
    assert!((Duration::from_millis(400)..Duration::from_secs(20)).contains(&began.elapsed()), "{:?}", began.elapsed());
    thread::scope(|scope| {
        let waits = scope.spawn(|| rig.call_of("shop.test", 1, &json!({ "do": "echo" }), Duration::from_secs(60)));
        thread::sleep(Duration::from_millis(300));
        assert!(!waits.is_finished());
        starter.begin();
        assert!(waits.join().unwrap().unwrap().cold);
    });
}

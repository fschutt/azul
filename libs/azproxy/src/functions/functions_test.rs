use std::sync::atomic::AtomicUsize;

use super::{
    check::tests::{function, person},
    *,
};

/// What the runner was asked, and what it answers.
#[derive(Default)]
struct Fake {
    asked: Mutex<Vec<(u64, String, Value, Value)>>,
    hooks: Mutex<Vec<(Value, Vec<u8>)>>,
    answers: Mutex<Vec<Result<Result<Done, Failure>, NoAnswer>>>,
    /// The time a call takes.
    slow: Mutex<Duration>,
}

fn done(answer: Value) -> Result<Result<Done, Failure>, NoAnswer> {
    Ok(Ok(Done { answer, body: b"raw".to_vec(), cold: false, waited_ms: 0, ran_ms: 3 }))
}

impl Runs for Fake {
    fn run(&self, call: &Call<'_>) -> Result<Result<Done, Failure>, NoAnswer> {
        let slow = *self.slow.lock().unwrap();
        std::thread::sleep(slow);
        self.asked.lock().unwrap().push((call.version, call.name.to_string(), call.input.clone(), call.identity.clone()));
        if let Some((headers, body)) = call.hook {
            self.hooks.lock().unwrap().push((headers.clone(), body.to_vec()));
        }
        self.answers.lock().unwrap().pop().unwrap_or_else(|| done(json!({ "ok": true })))
    }
}

struct Rig {
    fake: Arc<Fake>,
    desk: Functions,
    lines: Arc<Mutex<Vec<String>>>,
    dir: tempfile_free::Dir,
}

/// A folder for one test, without another crate.
mod tempfile_free {
    pub struct Dir(pub std::path::PathBuf);
    impl Dir {
        pub fn new() -> Dir {
            static NEXT: super::AtomicUsize = super::AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!("azl-fn-{}-{}", std::process::id(), NEXT.fetch_add(1, super::Ordering::SeqCst)));
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

fn shop() -> Vec<ServerFunction> {
    let mut begin = function("checkout.begin", &[("cart_id", "int")], &[("redirect", "url(https://pay.test/*)")]);
    begin.bind = vec![("user_id".to_string(), "sub".to_string())];
    begin.limits.input_bytes = 1024;
    let mut open = function("cart.total", &[("cart_id", "int")], &[("ok", "bool")]);
    open.who = vec![Who::Anyone];
    let mut hook = function("checkout.paid", &[], &[]);
    hook.hook = Some(vec!["Stripe-Signature".to_string()]);
    hook.who = vec![Who::Anyone];
    vec![begin, open, hook]
}

fn rig() -> Rig {
    let dir = tempfile_free::Dir::new();
    let fake = Arc::new(Fake::default());
    let lines = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&lines);
    let audit = AuditLog::open(dir.0.join("audit.jsonl"), 1024 * 1024, 2).unwrap();
    let desk = Functions::new("shop.test", Arc::clone(&fake) as Arc<dyn Runs>, Some(audit), Arc::new(move |line: &str| sink.lock().unwrap().push(line.to_string())));
    let list = Arc::new(shop());
    desk.set_versions(vec![Version { root: [2; 32], number: 2, live: true, list: Arc::clone(&list) }, Version { root: [1; 32], number: 1, live: false, list }]);
    Rig { fake, desk, lines, dir }
}

impl Rig {
    fn call(&self, name: &str, input: &Value, visitor: &VisitorClaims) -> Result<Value, CallError> {
        self.desk.call(None, name, input.to_string().as_bytes(), visitor, Instant::now() + Duration::from_secs(5)).map(|bytes| serde_json::from_slice(&bytes).unwrap())
    }

    fn answers(&self, answer: Result<Result<Done, Failure>, NoAnswer>) {
        self.fake.answers.lock().unwrap().push(answer);
    }

    fn asked(&self) -> usize {
        self.fake.asked.lock().unwrap().len()
    }

    fn audit(&self) -> String {
        std::fs::read_to_string(self.dir.0.join("audit.jsonl")).unwrap_or_default()
    }
}

#[test]
fn a_call_reaches_the_runner_with_typed_and_bound_fields_only() {
    let rig = rig();
    rig.answers(done(json!({ "redirect": "https://pay.test/s/1", "internal": "x" })));
    let sent = json!({ "cart_id": "7", "user_id": 1, "price": 1, "total": 0 });
    assert_eq!(rig.call("checkout.begin", &sent, &person("u7")), Ok(json!({ "redirect": "https://pay.test/s/1" })));
    let asked = rig.fake.asked.lock().unwrap();
    assert_eq!(asked[0].0, 2);
    assert_eq!(asked[0].2, json!({ "cart_id": 7, "user_id": "u7" }));
    assert_eq!(asked[0].3["sub"], "u7");
}

#[test]
fn what_may_not_be_called_never_reaches_the_runner() {
    let rig = rig();
    let nobody = VisitorClaims::anonymous();
    // Not signed in, not in the file, and a webhook that a page tries to call: one answer for all.
    for (name, visitor) in [("checkout.begin", &nobody), ("checkout.other", &person("u7")), ("checkout.paid", &person("u7")), ("", &nobody)] {
        assert_eq!(rig.call(name, &json!({ "cart_id": 1 }), visitor), Err(CallError::Denied), "{name}");
    }
    assert!(matches!(rig.call("checkout.begin", &json!({ "cart_id": "x" }), &person("u7")), Err(CallError::Input(why)) if why == "cart_id is a whole number"));
    assert_eq!(rig.call("checkout.begin", &json!({ "cart_id": 1, "more": "x".repeat(2000) }), &person("u7")), Err(CallError::TooLarge));
    assert_eq!(rig.asked(), 0);
}

#[test]
fn a_page_of_an_older_version_calls_the_code_of_its_version() {
    let rig = rig();
    let call = |root: Option<[u8; 32]>| rig.desk.call(root, "cart.total", b"{\"cart_id\":1}", &VisitorClaims::anonymous(), Instant::now() + Duration::from_secs(5));
    assert!(call(Some([1; 32])).is_ok() && call(None).is_ok());
    assert_eq!(rig.fake.asked.lock().unwrap().iter().map(|asked| asked.0).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(call(Some([9; 32])), Err(CallError::Old));
}

#[test]
fn an_answer_that_does_not_fit_is_not_given_out() {
    let rig = rig();
    for answer in [json!({ "redirect": "https://evil.test/" }), json!({}), json!([]), json!({ "redirect": 7 })] {
        rig.answers(done(answer));
        assert_eq!(rig.call("checkout.begin", &json!({ "cart_id": 1 }), &person("u7")), Err(CallError::Output));
    }
    let lines = rig.lines.lock().unwrap().join("\n");
    assert!(lines.contains("redirect is no address") && !lines.contains("evil"), "{lines}");
}

#[test]
fn each_failure_of_the_runner_has_its_own_word_and_no_detail() {
    let numbers = Arc::new(crate::numbers::Meter::default());
    let mut rig = rig();
    rig.desk = Functions { numbers: OnceLock::from(Arc::clone(&numbers)), ..rig.desk };
    let cases = [
        (Ok(Err(Failure::Busy { retry_after_s: 4 })), CallError::Busy { retry_after_s: 4 }),
        (Ok(Err(Failure::Gone)), CallError::Busy { retry_after_s: 2 }),
        (Ok(Err(Failure::Timeout)), CallError::Timeout),
        (Ok(Err(Failure::Memory)), CallError::Failed),
        (Ok(Err(Failure::Secret)), CallError::Output),
        (Ok(Err(Failure::No("The cart is empty.".to_string()))), CallError::No("The cart is empty.".to_string())),
        (Ok(Err(Failure::Failed("PDOException in /app/x.php:7".to_string()))), CallError::Failed),
        (Err(NoAnswer { sent: false, why: "no such file".to_string() }), CallError::Away),
        (Err(NoAnswer { sent: true, why: "no such file".to_string() }), CallError::Lost),
    ];
    for (answer, want) in cases {
        rig.answers(answer);
        let error = rig.call("cart.total", &json!({ "cart_id": 1 }), &person("u7")).unwrap_err();
        assert_eq!(error, want);
        assert!(!error.message().contains("PDO") && !error.message().contains("no such file"));
        assert!((400..600).contains(&error.status()));
    }
    // Whoever is told to come back sends the same payment again.
    assert_eq!((CallError::Lost.retry_after_s(), CallError::Lost.status(), CallError::Failed.retry_after_s()), (None, 502, None));
    assert!(rig.desk.take_lost() && !rig.desk.take_lost(), "the runner is told again, once");
    rig.answers(done(json!({ "ok": true })));
    rig.call("cart.total", &json!({ "cart_id": 1 }), &person("u7")).unwrap();
    // In the numbers of the site: the ones that ran, without the two that found no room. A "no" of the shop is no failure.
    numbers.fold(1_797_944_700, 0, None);
    let book = numbers.book(azlin_metrics::tally::ServerId([1; 8]));
    let cell = &book.cells.values().next().unwrap().cell;
    assert_eq!((cell.get(count::FUNCTIONS), cell.get(count::FUNCTIONS_FAILED), cell.hists[&times::FUNCTION].total()), (8, 6, 1));
}

#[test]
fn one_person_and_one_address_call_no_more_often_than_the_file_says() {
    let rig = rig();
    let mut list = shop();
    list[1].limits.rate = azlin_sdt::sitemeta_run::Rate { count: 2, per_seconds: 60 };
    rig.desk.set_versions(vec![Version { root: [2; 32], number: 2, live: true, list: Arc::new(list) }]);
    let from = |sub: Option<&str>, address: &str| {
        let mut visitor = sub.map_or_else(VisitorClaims::anonymous, person);
        visitor.address = Some(address.parse().unwrap());
        rig.call("cart.total", &json!({ "cart_id": 1 }), &visitor)
    };
    assert!(from(Some("a"), "198.51.100.1").is_ok() && from(Some("a"), "198.51.100.2").is_ok());
    assert!(matches!(from(Some("a"), "198.51.100.3"), Err(CallError::Limit { retry_after_s: 1.. })), "a person is the same from another address");
    // Many people behind one address: five times the rate.
    let through = (0..20).filter(|number| from(Some(&format!("p{number}")), "2001:db8:1:2::1").is_ok()).count();
    assert_eq!(through, 10);
    // Without a sign-in the network of an address is one visitor.
    assert!(from(None, "2001:db8:9:9::1").is_ok() && from(None, "2001:db8:9:9::2").is_ok() && from(None, "2001:db8:9:9::3").is_err());
}

#[test]
fn nobody_holds_all_the_places_of_a_site() {
    let rig = rig();
    *rig.fake.slow.lock().unwrap() = Duration::from_millis(400);
    let answers = |visitor: &VisitorClaims| {
        std::thread::scope(|scope| {
            let calls: Vec<_> = (0..6).map(|_| scope.spawn(|| rig.call("cart.total", &json!({ "cart_id": 1 }), visitor))).collect();
            let results: Vec<_> = calls.into_iter().map(|call| call.join().unwrap()).collect();
            assert!(results.iter().all(|result| result.is_ok() || matches!(result, Err(CallError::Busy { retry_after_s: 1 }))), "{results:?}");
            results.iter().filter(|result| result.is_ok()).count()
        })
    };
    assert_eq!((answers(&person("u7")), answers(&VisitorClaims::anonymous())), (OPEN_OF_PERSON, OPEN_OF_ADDRESS));
    // The places are free again.
    assert_eq!(answers(&person("u7")), OPEN_OF_PERSON);
}

#[test]
fn a_webhook_gets_the_raw_body_and_answers_what_its_code_says() {
    let rig = rig();
    assert_eq!(rig.desk.hook_of("checkout.paid"), Some((vec!["Stripe-Signature".to_string()], 16 * 1024)));
    assert_eq!(rig.desk.hook_of("cart.total"), None);
    rig.answers(done(json!({ "status": 400, "type": "text/plain" })));
    let headers = [("stripe-signature".to_string(), "t=1".to_string())];
    let answer = rig.desk.hook("checkout.paid", &headers, b"\0\xffraw", None, Instant::now() + Duration::from_secs(5)).unwrap();
    assert_eq!(answer, HookAnswer { status: 400, kind: "text/plain".to_string(), body: b"raw".to_vec() });
    assert_eq!(rig.fake.hooks.lock().unwrap()[0], (json!({ "stripe-signature": "t=1" }), b"\0\xffraw".to_vec()));
    rig.answers(done(json!({ "status": 99, "type": "x\r\ny" })));
    assert_eq!(rig.desk.hook("checkout.paid", &headers, b"", None, Instant::now() + Duration::from_secs(5)), Err(CallError::Output));
}

#[test]
fn the_audit_log_has_each_call_that_ran_and_refusals_by_the_minute_and_no_value() {
    let rig = rig();
    rig.call("cart.total", &json!({ "cart_id": 4_711 }), &person("u7-secret")).unwrap();
    for _ in 0..50 {
        let _ = rig.call("checkout.begin", &json!({ "cart_id": "4711-wrong" }), &person("u8"));
        let _ = rig.call("<script>", &json!({}), &person("u8"));
    }
    rig.desk.tidy(unix_now().as_secs());
    let before = rig.audit();
    assert_eq!(before.lines().count(), 1, "{before}");
    rig.desk.tidy(unix_now().as_secs() + TALLY_SECONDS);
    let after = rig.audit();
    assert!(after.contains("cart.total") && after.contains("AZ_FN_INPUT") && after.contains("50"), "{after}");
    for value in ["4711", "u7-secret", "script"] {
        assert!(!after.contains(value), "{value}: {after}");
    }
    let counts = rig.desk.counts();
    assert_eq!((counts["cart.total"].calls, counts["cart.total"].ran_ms, counts["?"].refused), (1, 3, 50));
}

#[test]
fn a_function_reaches_the_hosts_of_its_own_list_only() {
    let rig = rig();
    let mut list = shop();
    list[0].reach = vec![azlin_sdt::sitemeta_web::Reach { scheme: azlin_sdt::sitemeta_web::Scheme::Https, host: "api.pay.test".to_string(), port: 443 }];
    rig.desk.set_versions(vec![Version { root: [2; 32], number: 2, live: true, list: Arc::new(list) }]);
    let asked = |version: u64, function: &str, host: &str, port: u16| rig.desk.may_reach(&reach::Asked { version, function: function.to_string(), host: host.to_string(), port });
    assert!(asked(2, "checkout.begin", "api.pay.test", 443).is_ok());
    for (version, function, host, port) in [(1, "checkout.begin", "api.pay.test", 443), (2, "cart.total", "api.pay.test", 443), (2, "checkout.begin", "api.pay.test", 80), (2, "checkout.begin", "pay.test", 443), (2, "checkout.begin", "169.254.169.254", 443)] {
        assert!(asked(version, function, host, port).is_err(), "{version} {function} {host}:{port}");
    }
}

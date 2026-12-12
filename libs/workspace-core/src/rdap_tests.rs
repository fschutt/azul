//! The RDAP client against a stand-in transport: the address it asks, what each status means,
//! what a strange answer does, and the dates and the pacing.

use std::sync::Mutex;

use azul_storage::transport::{HttpCall, HttpReply, Method, Transport};
use serde_json::{json, Value};

use crate::{
    cloudflare::Endpoints,
    limits::Limits,
    rdap::{Answer, Bootstrap, Pacer, Rdap, MAX_LIST, NOT_IN_BOOTSTRAP},
};

type Answerer = Box<dyn Fn(&HttpCall) -> Result<HttpReply, String> + Send + Sync>;

struct Stub {
    calls: Mutex<Vec<HttpCall>>,
    answer: Answerer,
}

impl Stub {
    fn new(answer: impl Fn(&HttpCall) -> Result<HttpReply, String> + Send + Sync + 'static) -> Stub {
        Stub { calls: Mutex::new(Vec::new()), answer: Box::new(answer) }
    }

    fn calls(&self) -> Vec<HttpCall> {
        self.calls.lock().unwrap().clone()
    }
}

impl Transport for Stub {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.calls.lock().unwrap().push(call.clone());
        (self.answer)(call)
    }
}

fn reply(status: u16, body: &Value) -> Result<HttpReply, String> {
    Ok(HttpReply { status, headers: Vec::new(), body: body.to_string().into_bytes() })
}

fn registered() -> Value {
    json!({
        "objectClassName": "domain",
        "ldhName": "EXAMPLE.com",
        "status": ["client transfer prohibited", "pendingDelete"],
        "events": [
            { "eventAction": "last changed", "eventDate": "2024-01-01T00:00:00Z" },
            { "eventAction": "registration", "eventDate": "2019-05-02T10:11:12Z" },
            { "eventAction": "expiration", "eventDate": "2027-05-02T10:11:12Z" }
        ],
        "nameservers": [ { "ldhName": "ADA.NS.CLOUDFLARE.COM" }, { "ldhName": "matteo.ns.cloudflare.com." } ],
        "entities": [
            { "roles": ["abuse"], "vcardArray": ["vcard", [["fn", {}, "text", "Abuse Desk"]]] },
            {
                "roles": ["registrar"],
                "publicIds": [ { "type": "IANA Registrar ID", "identifier": "1068" } ],
                "vcardArray": ["vcard", [["version", {}, "text", "4.0"], ["fn", {}, "text", "NameCheap, Inc."]]]
            }
        ]
    })
}

fn bootstrap() -> Bootstrap {
    Bootstrap::builtin()
}

#[test]
fn the_call_goes_to_the_service_of_the_ending_with_the_name_in_the_address() {
    let stub = Stub::new(|_| reply(200, &registered()));
    let boot = bootstrap();
    let rdap = Rdap::new(&stub, &boot, Limits::default());
    let answer = rdap.domain("Example.COM.").unwrap();
    let Answer::Registered(reg) = answer else { panic!("{answer:?}") };
    let calls = stub.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, Method::Get);
    assert_eq!(calls[0].url, "https://rdap.verisign.com/com/v1/domain/example.com");
    assert!(calls[0].headers.iter().any(|(k, v)| k == "Accept" && v.contains("rdap+json")));
    assert!(calls[0].body.is_empty());
    assert_eq!(reg.name, "example.com");
}

#[test]
fn a_registered_name_gives_its_seller_its_dates_its_states_and_its_name_servers() {
    let stub = Stub::new(|_| reply(200, &registered()));
    let boot = bootstrap();
    let rdap = Rdap::new(&stub, &boot, Limits::default());
    let Answer::Registered(reg) = rdap.domain("example.com").unwrap() else { panic!() };
    let registrar = reg.registrar.clone().unwrap();
    assert_eq!(registrar.name, "NameCheap, Inc.");
    assert_eq!(registrar.iana_id, Some(1068));
    assert_eq!(reg.registered.as_deref(), Some("2019-05-02T10:11:12Z"));
    assert_eq!(reg.expires.as_deref(), Some("2027-05-02T10:11:12Z"));
    assert_eq!(reg.registered_year(), Some(2019));
    assert_eq!(reg.name_servers, vec!["ada.ns.cloudflare.com".to_string(), "matteo.ns.cloudflare.com".to_string()]);
    assert!(reg.on_hold_or_leaving(), "pendingDelete");
}

#[test]
fn the_age_of_a_registration_is_counted_in_whole_days_from_midnight_utc() {
    let stub = Stub::new(|_| reply(200, &registered()));
    let boot = bootstrap();
    let rdap = Rdap::new(&stub, &boot, Limits::default());
    let Answer::Registered(reg) = rdap.domain("example.com").unwrap() else { panic!() };
    assert_eq!(reg.registered_unix(), Some(1_556_755_200));
    assert_eq!(reg.days_since_registered(1_556_755_200), Some(0));
    assert_eq!(reg.days_since_registered(1_556_755_200 + 86_399), Some(0));
    assert_eq!(reg.days_since_registered(1_556_755_200 + 86_400 * 3), Some(3));
    assert_eq!(reg.days_since_registered(1_556_755_200 - 1), Some(-1), "a date ahead of now is negative, not a crash");
    let mut none = reg.clone();
    none.registered = Some("garbage".to_string());
    assert_eq!(none.registered_year(), None);
    assert_eq!(none.days_since_registered(0), None);
    none.registered = Some("2019-13-40".to_string());
    assert_eq!(none.registered_unix(), None, "month 13 is no date");
}

#[test]
fn the_states_that_mean_on_hold_are_found_in_every_spelling() {
    let hold = |status: &str| {
        let mut value = registered();
        value["status"] = json!([status]);
        let stub = Stub::new(move |_| reply(200, &value));
        let boot = bootstrap();
        let rdap = Rdap::new(&stub, &boot, Limits::default());
        let Answer::Registered(reg) = rdap.domain("example.com").unwrap() else { panic!() };
        reg.on_hold_or_leaving()
    };
    assert!(hold("pendingDelete"));
    assert!(hold("pending delete"));
    assert!(hold("redemption period"));
    assert!(hold("redemptionPeriod"));
    assert!(hold("server hold"));
    assert!(hold("client-hold"));
    assert!(!hold("client transfer prohibited"));
    assert!(!hold("active"));
}

#[test]
fn a_404_is_not_registered_and_an_ending_without_a_service_is_no_service() {
    let stub = Stub::new(|_| reply(404, &json!({ "errorCode": 404 })));
    let boot = bootstrap();
    let rdap = Rdap::new(&stub, &boot, Limits::default());
    assert_eq!(rdap.domain("free-name.org").unwrap(), Answer::NotRegistered);
    assert_eq!(rdap.domain("some.eu").unwrap(), Answer::NoService);
    assert_eq!(stub.calls().len(), 1, "no call goes out for an ending that has no service");
}

#[test]
fn a_429_says_how_long_to_wait_and_that_is_capped() {
    let boot = bootstrap();
    let stub = Stub::new(|_| Ok(HttpReply { status: 429, headers: vec![("Retry-After".to_string(), "17".to_string())], body: Vec::new() }));
    let why = Rdap::new(&stub, &boot, Limits::default()).domain("example.org").unwrap_err();
    assert_eq!(why.key, "azworkspace-rdap-rate-limited");
    assert_eq!(why.get("seconds"), Some("17"));
    let stub = Stub::new(|_| Ok(HttpReply { status: 429, headers: vec![("retry-after".to_string(), "999999".to_string())], body: Vec::new() }));
    let why = Rdap::new(&stub, &boot, Limits::default()).domain("example.org").unwrap_err();
    assert_eq!(why.get("seconds"), Some("3600"));
    let stub = Stub::new(|_| Ok(HttpReply { status: 429, headers: Vec::new(), body: Vec::new() }));
    let why = Rdap::new(&stub, &boot, Limits::default()).domain("example.org").unwrap_err();
    assert_eq!(why.get("seconds"), Some("30"), "no header: the default wait");
}

#[test]
fn other_statuses_a_down_service_and_an_unreadable_answer_are_errors_with_their_own_words() {
    let boot = bootstrap();
    let stub = Stub::new(|_| reply(503, &json!({})));
    assert_eq!(Rdap::new(&stub, &boot, Limits::default()).domain("example.org").unwrap_err().get("status"), Some("503"));
    let stub = Stub::new(|_| Err("connection refused".to_string()));
    let why = Rdap::new(&stub, &boot, Limits::default()).domain("example.org").unwrap_err();
    assert_eq!(why.key, "azworkspace-rdap-unreachable");
    assert!(!why.to_string().contains("refused"), "the transport's text is not shown");
    let stub = Stub::new(|_| Ok(HttpReply { status: 200, headers: Vec::new(), body: b"<html>not json</html>".to_vec() }));
    assert_eq!(Rdap::new(&stub, &boot, Limits::default()).domain("example.org").unwrap_err().key, "azworkspace-rdap-answer-unreadable");
}

#[test]
fn a_name_that_is_no_domain_never_reaches_the_network() {
    let stub = Stub::new(|_| reply(200, &registered()));
    let boot = bootstrap();
    let rdap = Rdap::new(&stub, &boot, Limits::default());
    for bad in ["", "nodot", "a b.org", "x/../y.org", "bad_name!.org", "-.org"] {
        assert!(rdap.domain(bad).is_err(), "{bad:?}");
    }
    assert!(stub.calls().is_empty());
}

#[test]
fn production_asks_https_only_and_a_local_stack_may_ask_the_loopback() {
    let boot = Bootstrap::builtin().with_service("test", "http://127.0.0.1:9/rdap/");
    let stub = Stub::new(|_| reply(404, &json!({})));
    let why = Rdap::new(&stub, &boot, Limits::default()).domain("name.test").unwrap_err();
    assert_eq!(why.key, "azworkspace-rdap-url-refused");
    assert!(stub.calls().is_empty(), "no call with a plain address");
    let local = Rdap::new(&stub, &boot, Limits::default()).with_endpoints(Endpoints::local("http://127.0.0.1:9"));
    assert_eq!(local.domain("name.test").unwrap(), Answer::NotRegistered);
    assert_eq!(stub.calls()[0].url, "http://127.0.0.1:9/rdap/domain/name.test");
    // a local stack does not open the door to other plain hosts
    let boot = Bootstrap::builtin().with_service("test", "http://rdap.example.org/");
    let local = Rdap::new(&stub, &boot, Limits::default()).with_endpoints(Endpoints::local("http://127.0.0.1:9"));
    assert_eq!(local.domain("name.test").unwrap_err().key, "azworkspace-rdap-url-refused");
}

#[test]
fn hostile_answers_are_cut_and_missing_fields_do_not_hide_the_others() {
    let many: Vec<Value> = (0..200).map(|i| json!({ "ldhName": format!("ns{i}.example.net") })).collect();
    let states: Vec<Value> = (0..200).map(|i| json!(format!("state {i}"))).collect();
    let value = json!({ "ldhName": "x.com", "nameservers": many, "status": states, "entities": [ { "roles": ["registrar"], "vcardArray": "not an array" } ] });
    let stub = Stub::new(move |_| reply(200, &value));
    let boot = bootstrap();
    let Answer::Registered(reg) = Rdap::new(&stub, &boot, Limits::default()).domain("x.com").unwrap() else { panic!() };
    assert_eq!(reg.name_servers.len(), MAX_LIST);
    assert_eq!(reg.statuses.len(), MAX_LIST);
    assert!(reg.registrar.is_none(), "a registrar with no name and no id is no registrar");
    assert_eq!(reg.registered, None);
    // an object with nothing in it still gives the name that was asked
    let stub = Stub::new(|_| reply(200, &json!({})));
    let Answer::Registered(reg) = Rdap::new(&stub, &boot, Limits::default()).domain("Plain.org").unwrap() else { panic!() };
    assert_eq!(reg.name, "plain.org");
    // a registrar nested in another entity is found, a very deep one is not looked for
    let nested = json!({ "entities": [ { "roles": ["reseller"], "entities": [ { "roles": ["registrar"], "publicIds": [ { "type": "IANA Registrar ID", "identifier": 146 } ] } ] } ] });
    let stub = Stub::new(move |_| reply(200, &nested));
    let Answer::Registered(reg) = Rdap::new(&stub, &boot, Limits::default()).domain("deep.org").unwrap() else { panic!() };
    assert_eq!(reg.registrar.unwrap().iana_id, Some(146), "a number is as good as a text");
}

#[test]
fn the_bootstrap_file_is_read_and_a_base_that_is_not_https_is_left_out() {
    let file = json!({
        "version": "1.0",
        "services": [
            [["com", "NET"], ["https://rdap.example-registry.test/com/"]],
            [["org"], ["http://plain.example/", "https://good.example/rdap"]],
            [["bad"], ["http://only-plain.example/"]],
            [["cred"], ["https://user:pw@evil.example/"]],
            [["query"], ["https://evil.example/?x=1"]],
            "garbage",
            [["short"]]
        ]
    });
    let boot = Bootstrap::parse(file.to_string().as_bytes()).unwrap();
    assert_eq!(boot.base_for("com"), Some("https://rdap.example-registry.test/com/"));
    assert_eq!(boot.base_for(".NET"), Some("https://rdap.example-registry.test/com/"));
    assert_eq!(boot.base_for("org"), Some("https://good.example/rdap/"), "the first https base, with the slash added");
    for left_out in ["bad", "cred", "query", "short", "garbage"] {
        assert_eq!(boot.base_for(left_out), None, "{left_out}");
    }
    for (tld, base) in &NOT_IN_BOOTSTRAP {
        assert_eq!(boot.base_for(tld), Some(*base), "{tld} is added: the file lacks it");
    }
    assert!(Bootstrap::parse(b"[1,2,3]").is_err());
    assert!(Bootstrap::parse(b"not json").is_err());
    assert!(!boot.is_empty() && boot.len() >= 4);
}

#[test]
fn the_bootstrap_file_is_fetched_from_iana_and_a_failure_is_an_error() {
    let file = json!({ "services": [ [["com"], ["https://rdap.example-registry.test/com/"]] ] });
    let stub = Stub::new(move |_| reply(200, &file));
    let boot = Rdap::fetch_bootstrap(&stub, &Limits::default()).unwrap();
    assert_eq!(stub.calls()[0].url, "https://data.iana.org/rdap/dns.json");
    assert_eq!(boot.base_for("com"), Some("https://rdap.example-registry.test/com/"));
    let stub = Stub::new(|_| reply(500, &json!({})));
    assert_eq!(Rdap::fetch_bootstrap(&stub, &Limits::default()).unwrap_err().get("status"), Some("500"));
    let stub = Stub::new(|_| Err("offline".to_string()));
    assert_eq!(Rdap::fetch_bootstrap(&stub, &Limits::default()).unwrap_err().key, "azworkspace-rdap-unreachable");
}

#[test]
fn the_pacer_keeps_requests_apart_and_obeys_a_stop() {
    let mut pacer = Pacer::new(600);
    assert_eq!(pacer.wait_ms(1000), 0, "the first goes at once");
    assert_eq!(pacer.wait_ms(1000), 600, "the second waits one gap");
    assert_eq!(pacer.wait_ms(1000), 1200);
    assert_eq!(pacer.wait_ms(10_000), 0, "after a pause the way is free again");
    pacer.back_off(10_000, 5);
    assert_eq!(pacer.wait_ms(10_100), 4900, "429 with Retry-After: 5");
    pacer.back_off(20_000, 999_999);
    assert_eq!(pacer.wait_ms(20_000), 3_600_000, "one hour at most");
}

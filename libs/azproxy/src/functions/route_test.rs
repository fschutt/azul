use std::sync::{Arc, Mutex};

use azlin_sdt::sitemeta_web::Who;
use azrun::functions::pool::{Call, Done, Failure};
use serde_json::Value;

use super::*;
use crate::{
    functions::{
        check::tests::{function, person},
        Runs, Version,
    },
    relay::route,
};

const HOST: &str = "shop.example.org";

/// Answers each call with what it was asked.
#[derive(Default)]
struct Echo(Mutex<Vec<u64>>);

impl Runs for Echo {
    fn run(&self, call: &Call<'_>) -> Result<Result<Done, Failure>, azrun::bridge::NoAnswer> {
        self.0.lock().unwrap().push(call.version);
        if call.input["n"] == 13 {
            return Ok(Err(Failure::Busy { retry_after_s: 7 }));
        }
        let (answer, body) = match call.hook {
            None => (json!({ "n": call.input["n"], "who": call.identity["sub"] }), Vec::new()),
            Some((headers, body)) => (json!({ "status": 202, "type": headers["stripe-signature"] }), body.to_vec()),
        };
        Ok(Ok(Done { answer, body, cold: false, waited_ms: 0, ran_ms: 1 }))
    }
}

fn shared() -> (Shared, Arc<Echo>) {
    let echo = Arc::new(Echo::default());
    let mut open = function("cart.count", &[("n", "int")], &[("n", "int")]);
    open.who = vec![Who::Anyone];
    let mut hook = function("pay.hook", &[], &[]);
    hook.hook = Some(vec!["Stripe-Signature".to_string()]);
    let list = Arc::new(vec![function("cart.buy", &[("n", "int")], &[("n", "int"), ("who", "str(20)")]), open, hook]);
    let functions = Functions::new(HOST, Arc::clone(&echo) as Arc<dyn Runs>, None, Arc::new(|_: &str| {}));
    functions.set_versions(vec![Version { root: [2; 32], number: 2, live: true, list: Arc::clone(&list) }, Version { root: [1; 32], number: 1, live: false, list }]);
    let shared = Shared::new(None);
    shared.set_functions(Some(Arc::new(functions)));
    (shared, echo)
}

/// The way of a real request: through the paths of the relay.
fn call(shared: &Shared, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> RelayHttpResponse {
    let mut all: Vec<(String, String)> = vec![("Host".into(), HOST.into()), ("Content-Length".into(), body.len().to_string())];
    all.extend(headers.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())));
    let head = Head { method, path, host: HOST, headers: &all, secure: true, address: Some("192.0.2.1".parse().unwrap()) };
    route::answer(shared, &head, &mut &body[..], &|token| match token {
        None => Ok(VisitorClaims::anonymous()),
        Some("good") => Ok(person("u7")),
        Some(_) => Err((401, "AZ_TOKEN".to_string(), "the token has ended".to_string())),
    })
}

fn json_of(answer: &RelayHttpResponse) -> Value {
    serde_json::from_slice(&answer.body).unwrap()
}

const JSON: (&str, &str) = ("Content-Type", "application/json");
const OWN: (&str, &str) = ("Origin", "https://shop.example.org");
const TOKEN: (&str, &str) = ("Authorization", "Bearer good");

#[test]
fn a_page_of_the_site_calls_a_function_and_nobody_else_does() {
    let (shared, echo) = shared();
    let good = call(&shared, "POST", "/_azl/fn/cart.count", &[JSON, OWN], b"{\"n\":3,\"x\":1}");
    assert_eq!((good.status, json_of(&good)), (200, json!({ "n": 3 })));
    let signed = call(&shared, "POST", "/_azl/fn/cart.buy", &[JSON, OWN, TOKEN], b"{\"n\":3}");
    assert_eq!((signed.status, json_of(&signed)), (200, json!({ "n": 3, "who": "u7" })));
    let ran = echo.0.lock().unwrap().len();
    let cases: [(&str, &str, &str, &[(&str, &str)], &[u8], u16); 13] = [
        ("no origin", "POST", "/_azl/fn/cart.count", &[JSON], b"{\"n\":3}", 403),
        ("another site", "POST", "/_azl/fn/cart.count", &[JSON, ("Origin", "https://evil.example")], b"{\"n\":3}", 403),
        ("a form", "POST", "/_azl/fn/cart.count", &[("Content-Type", "text/plain"), OWN], b"{\"n\":3}", 415),
        ("a link", "GET", "/_azl/fn/cart.count", &[JSON, OWN], b"", 405),
        ("nobody", "POST", "/_azl/fn/cart.buy", &[JSON, OWN], b"{\"n\":3}", 403),
        ("a token that ended", "POST", "/_azl/fn/cart.count", &[JSON, OWN, ("Authorization", "Bearer old")], b"{\"n\":3}", 401),
        ("no such function", "POST", "/_azl/fn/cart.other", &[JSON, OWN], b"{}", 403),
        ("no name", "POST", "/_azl/fn/", &[JSON, OWN], b"{}", 404),
        ("a path", "POST", "/_azl/fn/../x", &[JSON, OWN], b"{}", 404),
        ("a wrong field", "POST", "/_azl/fn/cart.count", &[JSON, OWN], b"{\"n\":\"x\"}", 400),
        ("no JSON", "POST", "/_azl/fn/cart.count", &[JSON, OWN], b"{", 400),
        ("chunks", "POST", "/_azl/fn/cart.count", &[JSON, OWN, ("Transfer-Encoding", "chunked")], b"{}", 411),
        ("a version that is none", "POST", "/_azl/fn/cart.count", &[JSON, OWN, ("Azl-Version", "zz")], b"{\"n\":1}", 400),
    ];
    for (what, method, path, headers, body, status) in cases {
        assert_eq!(call(&shared, method, path, headers, body).status, status, "{what}");
    }
    assert_eq!(echo.0.lock().unwrap().len(), ran, "none of these reached the runner");
}

#[test]
fn a_busy_server_says_when_to_come_back() {
    let (shared, _) = shared();
    let answer = call(&shared, "POST", "/_azl/fn/cart.count", &[JSON, OWN], b"{\"n\":13}");
    assert_eq!(answer.status, 503);
    assert!(answer.headers.contains(&("Retry-After".to_string(), "7".to_string())), "{:?}", answer.headers);
    assert_eq!((json_of(&answer)["error"].clone(), json_of(&answer)["retry_after"].clone()), (json!("AZ_BUSY"), json!(7)));
}

#[test]
fn a_page_names_the_version_it_is_of() {
    let (shared, echo) = shared();
    for (version, status) in [("01".repeat(32), 200), ("02".repeat(32), 200), ("09".repeat(32), 409)] {
        assert_eq!(call(&shared, "POST", "/_azl/fn/cart.count", &[JSON, OWN, ("Azl-Version", &version)], b"{\"n\":1}").status, status, "{version}");
    }
    assert_eq!(*echo.0.lock().unwrap(), [1, 2]);
}

#[test]
fn a_webhook_comes_from_anywhere_with_any_body_and_its_named_headers() {
    let (shared, _) = shared();
    let body = b"\0\xffraw\r\n";
    let answer = call(&shared, "POST", "/_azl/fn/pay.hook", &[("Content-Type", "application/octet-stream"), ("STRIPE-SIGNATURE", "t=1,v1=ab"), ("Cookie", "a=b")], body);
    assert_eq!((answer.status, answer.body), (202, body.to_vec()));
    assert!(answer.headers.contains(&("Content-Type".to_string(), "t=1,v1=ab".to_string())));
    let long = vec![b'x'; 17 * 1024];
    assert_eq!(call(&shared, "POST", "/_azl/fn/pay.hook", &[], &long).status, 413);
}

#[test]
fn a_site_without_functions_has_no_such_path() {
    assert_eq!(call(&Shared::new(None), "POST", "/_azl/fn/cart.count", &[JSON, OWN], b"{}").status, 404);
}

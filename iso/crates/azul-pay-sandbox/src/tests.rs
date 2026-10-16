//! The sandbox's rules, each with its test: loopback only, an unmistakably fake look, test data
//! only and nothing of it kept, no embedding elsewhere, never in a release; and the Stripe- and
//! GoCardless-shaped flows an app's backend drives against it, with webhooks signed the way the
//! real providers sign them.

use serde_json::{json, Value};

use crate::{
    form_decode, form_encode, gocardless_signature, guard, stripe_signature, Config, Core,
    Delivery, Error, Kind, Request, Response,
};

/// 2026-10-17 12:00 UTC.
const T: i64 = 1_791_892_800;
const BASE: &str = "http://127.0.0.1:8784";
const REF: &str = "pr_sandboxsandboxsandboxsand";

fn core() -> Core {
    Core::new(&Config::default(), BASE).expect("the default configuration")
}

/// A request as a loopback client sends it (`Host: 127.0.0.1:8784`), with `extra` headers.
fn call(c: &mut Core, method: &str, path_and_query: &str, extra: &[(&str, &str)], body: &[u8], now: i64) -> Response {
    let (path, query) = match path_and_query.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (path_and_query, None),
    };
    let mut headers: Vec<(String, String)> = vec![("Host".into(), "127.0.0.1:8784".into())];
    headers.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    c.handle(
        &Request {
            method,
            path,
            query,
            headers: &headers,
            body,
        },
        now,
    )
}

/// A call to the Stripe-shaped API with its default test key.
fn stripe_api(c: &mut Core, method: &str, path: &str, form: &[(&str, &str)], key: Option<&str>, now: i64) -> (u16, Value) {
    let auth = format!("Bearer {}", Config::default().stripe.secret_key);
    let mut extra = vec![("Authorization", auth.as_str()), ("Content-Type", "application/x-www-form-urlencoded")];
    if let Some(k) = key {
        extra.push(("Idempotency-Key", k));
    }
    let body = form_encode(form);
    let r = call(c, method, &format!("/stripe{path}"), &extra, body.as_bytes(), now);
    (r.status, serde_json::from_slice(&r.body).unwrap_or(Value::Null))
}

/// A new Checkout Session of `ui_mode` for `method`, as an app's backend makes it (each under an
/// idempotency key of its own); its JSON.
fn session(c: &mut Core, method: &str, ui_mode: &str, mode: &str) -> Value {
    let made = c.state()["stripe"]["sessions"].as_array().map_or(0, Vec::len);
    session_keyed(c, method, ui_mode, mode, &format!("{REF}/{made}"))
}

/// [`session`] under the idempotency key `key`.
fn session_keyed(c: &mut Core, method: &str, ui_mode: &str, mode: &str, key: &str) -> Value {
    let expires = (T + 3600).to_string();
    let mut form = vec![
        ("mode", mode),
        ("ui_mode", ui_mode),
        ("client_reference_id", REF),
        ("metadata[provider_ref]", REF),
        ("line_items[0][quantity]", "1"),
        ("line_items[0][price_data][currency]", "eur"),
        ("line_items[0][price_data][unit_amount]", "5999"),
        ("line_items[0][price_data][product_data][name]", "Storage 1TB, 12 months"),
        ("payment_method_types[0]", method),
        ("expires_at", &expires),
    ];
    if mode == "subscription" {
        form.push(("line_items[0][price_data][recurring][interval]", "month"));
        form.push(("subscription_data[metadata][provider_ref]", REF));
        form.push(("subscription_data[trial_period_days]", "30"));
    } else {
        form.push(("payment_intent_data[metadata][provider_ref]", REF));
    }
    if ui_mode == "elements" {
        form.push(("return_url", "http://127.0.0.1:8081/return/ok"));
    } else {
        form.push(("success_url", "http://127.0.0.1:8081/return/ok"));
        form.push(("cancel_url", "http://127.0.0.1:8081/return/cancel"));
    }
    let (status, v) = stripe_api(c, "POST", "/v1/checkout/sessions", &form, Some(key), T);
    assert_eq!(status, 200, "{v}");
    v
}

/// The hosted page's path of a session.
fn page_path(s: &Value) -> String {
    s["url"].as_str().expect("a hosted page").strip_prefix(BASE).expect("on the sandbox").to_string()
}

/// Posts the hosted page's form: `(status, location or body)`.
fn submit(c: &mut Core, path: &str, fields: &[(&str, &str)], now: i64) -> (u16, String) {
    let body = form_encode(fields);
    let r = call(c, "POST", path, &[("Content-Type", "application/x-www-form-urlencoded")], body.as_bytes(), now);
    let text = r.header("location").map(String::from).unwrap_or_else(|| String::from_utf8_lossy(&r.body).into_owned());
    (r.status, text)
}

/// The Stripe events of `deliveries`, each signature checked: their types.
fn stripe_events(deliveries: &[Delivery]) -> Vec<Value> {
    let secret = Config::default().stripe.webhook_secret;
    deliveries
        .iter()
        .filter(|d| d.provider == "fake-stripe")
        .map(|d| {
            assert_eq!(d.url, "http://127.0.0.1:8081/v1/webhook/fake-stripe");
            let header = d.headers.iter().find(|(k, _)| k == "Stripe-Signature").map(|(_, v)| v.clone()).expect("signed");
            let t: i64 = header.split(',').find_map(|p| p.strip_prefix("t=")).and_then(|t| t.parse().ok()).expect("t=");
            assert_eq!(header, stripe_signature(&secret, t, &d.body), "the signature Stripe's scheme gives");
            serde_json::from_slice(&d.body).expect("an event")
        })
        .collect()
}

fn types(events: &[Value]) -> Vec<String> {
    events.iter().map(|e| e["type"].as_str().unwrap_or("").to_string()).collect()
}

/// Every text the sandbox kept or sent: its state, and the bodies of `deliveries`.
fn everything(c: &Core, deliveries: &[Delivery]) -> String {
    let mut all = c.state().to_string();
    for d in deliveries {
        all.push_str(&String::from_utf8_lossy(&d.body));
    }
    all
}

/// Every single value (string or number) the sandbox kept or sent, as text: a short secret
/// such as a CVC is looked for as a whole value, since random ids may contain any three digits.
fn values(c: &Core, deliveries: &[Delivery]) -> Vec<String> {
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) => out.push(s.clone()),
            Value::Number(n) => out.push(n.to_string()),
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            Value::Object(o) => o.values().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(&c.state(), &mut out);
    for d in deliveries {
        walk(&serde_json::from_slice(&d.body).unwrap_or(Value::Null), &mut out);
    }
    out
}

// ---- 1. loopback only ----

#[test]
fn the_sandbox_refuses_a_webhook_url_that_leaves_this_computer() {
    for good in [
        "http://127.0.0.1:8081/v1/webhook/{provider}",
        "http://localhost:3000/hooks",
        "http://[::1]:8081/",
    ] {
        assert!(guard::loopback_webhook_url(good).is_ok(), "{good}");
    }
    for bad in [
        "http://203.0.113.5/hooks",
        "https://hooks.example.com/stripe",
        "http://127.0.0.1.nip.io/hooks",
        "http://user@127.0.0.1@evil.example/",
        "http://localhost.evil.example/",
        "ftp://127.0.0.1/",
        "",
    ] {
        assert!(guard::loopback_webhook_url(bad).is_err(), "{bad}");
    }
    let cfg = Config {
        webhook_url: "https://hooks.example.com/{provider}".into(),
        ..Config::default()
    };
    assert!(matches!(Core::new(&cfg, BASE), Err(Error::NotLoopback(_))));
    assert!(matches!(crate::start(cfg), Err(Error::NotLoopback(_))));
}

#[test]
fn the_sandbox_listens_on_loopback_only() {
    let running = crate::start(Config {
        port: 0,
        ..Config::default()
    })
    .expect("starts on a free port");
    assert!(running.base_url().starts_with("http://127.0.0.1:"), "{}", running.base_url());
    assert_eq!(running.api_url(Kind::Stripe), format!("{}/stripe", running.base_url()));
    running.stop();
}

#[test]
fn a_request_naming_another_host_is_refused_so_dns_rebinding_gets_nothing() {
    let mut c = core();
    for host in ["127.0.0.1:8784", "localhost:8784", "[::1]:8784", "localhost", "127.0.0.1"] {
        let headers = vec![("Host".to_string(), host.to_string())];
        let r = c.handle(&Request { method: "GET", path: "/health", query: None, headers: &headers, body: b"" }, T);
        assert_eq!(r.status, 200, "{host}");
    }
    for host in ["evil.example", "127.0.0.1.evil.example", "localhost.evil.example:8784", "10.0.0.2:8784", ""] {
        let headers = vec![("Host".to_string(), host.to_string())];
        let r = c.handle(&Request { method: "GET", path: "/health", query: None, headers: &headers, body: b"" }, T);
        assert_eq!(r.status, 403, "{host:?}");
    }
    let r = c.handle(&Request { method: "GET", path: "/health", query: None, headers: &[], body: b"" }, T);
    assert_eq!(r.status, 403, "no Host header at all");
}

// ---- 2. an unmistakably fake look ----

/// Every page an app or a payer may see.
fn pages(c: &mut Core) -> Vec<(String, String)> {
    let card = session(c, "card", "hosted_page", "payment");
    let mut out = Vec::new();
    for path in ["/".to_string(), "/fields/fake-stripe/v1".to_string(), page_path(&card)] {
        let r = call(c, "GET", &path, &[], b"", T);
        assert_eq!(r.status, 200, "{path}");
        out.push((path, String::from_utf8_lossy(&r.body).into_owned()));
    }
    c.handle(&Request { method: "POST", path: "/_dev/switch", query: None, headers: &[("Host".into(), "localhost".into())], body: br#"{"name": "three_ds_next"}"# }, T);
    let (status, challenge) = submit(c, &page_path(&card), &[("card_number", "4242 4242 4242 4242"), ("exp", "12/34"), ("cvc", "123"), ("country", "DE")], T);
    assert_eq!(status, 303, "{challenge}");
    let challenge = challenge.strip_prefix(BASE).unwrap_or(&challenge).to_string();
    let r = call(c, "GET", &challenge, &[], b"", T);
    out.push((challenge, String::from_utf8_lossy(&r.body).into_owned()));
    let flow = gocardless_flow(c);
    let r = call(c, "GET", &flow, &[], b"", T);
    out.push((flow, String::from_utf8_lossy(&r.body).into_owned()));
    out
}

#[test]
fn every_page_says_test_in_its_title_ribbon_and_watermark_and_shows_no_provider_brand() {
    let mut c = core();
    for (path, html) in pages(&mut c) {
        let title = html.split("<title>").nth(1).and_then(|t| t.split("</title>").next()).unwrap_or("");
        assert!(title.starts_with("[TEST]"), "{path}: {title}");
        assert!(html.contains("TEST - local fake"), "{path}: the ribbon");
        assert!(html.contains("TEST - NOT A REAL PAYMENT PAGE"), "{path}: the watermark");
        assert!(html.contains("hazard"), "{path}: the hazard frame");
        assert!(!html.contains("<img") && !html.contains("<svg"), "{path}: no logo, no artwork");
        for brand in ["stripe.com", "gocardless.com", "js.stripe", "font-face"] {
            assert!(!html.to_ascii_lowercase().contains(brand), "{path}: {brand}");
        }
        assert!(!html.contains("@import") && !html.contains("https://"), "{path}: nothing loaded from elsewhere");
    }
}

// ---- 3. test data only, and nothing of it kept ----

#[test]
fn only_documented_test_cards_are_taken_and_nothing_of_a_card_or_its_holder_is_kept() {
    let mut c = core();
    let s = session(&mut c, "card", "hosted_page", "payment");
    let path = page_path(&s);
    // Luhn-valid numbers that are not Stripe's test cards: a real card is never taken
    for real in ["4111 1111 1111 1111", "5105 1051 0510 5100", "4012 8888 8888 1881"] {
        let (status, page) = submit(&mut c, &path, &[("card_number", real), ("exp", "12/34"), ("cvc", "987"), ("country", "DE")], T);
        assert_eq!(status, 200, "{real}");
        assert!(page.contains("This sandbox only accepts test card numbers"), "{real}: {page}");
        assert!(!page.contains(&real.replace(' ', "")), "the number is not echoed");
    }
    let (status, back) = submit(&mut c, &path, &[("card_number", "4242 4242 4242 4242"), ("exp", "12/34"), ("cvc", "987"), ("country", "DE"), ("name", "Erika Muster")], T);
    assert_eq!((status, back.as_str()), (303, "http://127.0.0.1:8081/return/ok"));
    let sent = c.tick(T);
    let all = everything(&c, &sent);
    for secret in ["4242424242424242", "4242 4242", "4111111111111111", "Erika", "Muster"] {
        assert!(!all.contains(secret), "{secret} was kept or sent: {all}");
    }
    let kept = values(&c, &sent);
    for short in ["987", "12/34", "1234"] {
        assert!(!kept.iter().any(|v| v == short), "{short} was kept or sent: {kept:?}");
    }
    assert!(types(&stripe_events(&sent)).contains(&"checkout.session.completed".to_string()));
}

#[test]
fn only_documented_test_ibans_are_taken() {
    let mut c = core();
    let s = session(&mut c, "sepa_debit", "hosted_page", "payment");
    let path = page_path(&s);
    // a real IBAN with a correct checksum is refused all the same
    let (status, page) = submit(&mut c, &path, &[("iban", "DE02 1203 0000 0000 2020 51"), ("name", "Erika Muster")], T);
    assert_eq!(status, 200);
    assert!(page.contains("This sandbox only accepts test IBANs"), "{page}");
    let (status, page) = submit(&mut c, &path, &[("iban", "DE89 3704 0044 0532 0130 01")], T);
    assert!(status == 200 && page.contains("IBAN"), "a wrong checksum: {page}");
    let (status, _) = submit(&mut c, &path, &[("iban", "DE89 3704 0044 0532 0130 00"), ("name", "Erika Muster")], T);
    assert_eq!(status, 303);
    let sent = c.tick(T + 60);
    let all = everything(&c, &sent);
    for secret in ["DE89370400440532013000", "DE89 3704", "Erika", "DE02120300000000202051"] {
        assert!(!all.contains(secret), "{secret} was kept or sent");
    }
}

// ---- 4. no embedding elsewhere ----

#[test]
fn every_answer_forbids_framing_outside_this_computer_and_sends_no_referrer() {
    let mut c = core();
    let s = session(&mut c, "card", "hosted_page", "payment");
    for path in ["/".to_string(), "/fields/fake-stripe/v1".to_string(), page_path(&s), "/health".to_string(), "/nope".to_string()] {
        let r = call(&mut c, "GET", &path, &[], b"", T);
        let csp = r.header("content-security-policy").unwrap_or("");
        assert!(csp.contains("frame-ancestors 'self' http://127.0.0.1:* http://localhost:* http://[::1]:*"), "{path}: {csp}");
        assert!(!csp.contains("frame-ancestors *"), "{path}");
        assert_eq!(r.header("x-frame-options"), Some("SAMEORIGIN"), "{path}");
        assert_eq!(r.header("referrer-policy"), Some("no-referrer"), "{path}");
        assert_eq!(r.header("x-content-type-options"), Some("nosniff"), "{path}");
    }
}

// ---- 5. never in a release ----

#[test]
fn a_release_build_refuses_to_start() {
    assert_eq!(guard::refuse_in_release(false), Err(Error::Release));
    assert_eq!(guard::refuse_in_release(true), Ok(()));
    assert!(cfg!(debug_assertions), "these tests run in a debug build");
}

// ---- 6. the README says it plainly ----

#[test]
fn the_readme_states_the_rules() {
    let readme = include_str!("../README.md");
    for rule in [
        "local test tool",
        "does not reproduce any provider's real UI or branding",
        "refuses real payment data",
        "Loopback only",
        "Unmistakably fake look",
        "Test data only",
        "No embedding elsewhere",
        "Never in release",
    ] {
        assert!(readme.contains(rule), "{rule}");
    }
}

// ---- the Stripe-shaped flows ----

#[test]
fn the_stripe_api_wants_its_test_key_and_keeps_an_idempotency_key_to_its_parameters() {
    let mut c = core();
    let form = [("mode", "payment")];
    let r = call(&mut c, "POST", "/stripe/v1/checkout/sessions", &[("Authorization", "Bearer sk_test_other")], form_encode(&form).as_bytes(), T);
    assert_eq!(r.status, 401);
    let key = format!("{REF}/once");
    let a = session_keyed(&mut c, "card", "hosted_page", "payment", &key);
    let b = session_keyed(&mut c, "card", "hosted_page", "payment", &key);
    assert_eq!(a["id"], b["id"], "a retried create makes no second session");
    let (status, err) = stripe_api(&mut c, "POST", "/v1/checkout/sessions", &[("mode", "payment")], Some(&key), T);
    assert_eq!(status, 400);
    assert_eq!(err["error"]["type"], "idempotency_error", "{err}");
    let (status, err) = stripe_api(&mut c, "POST", "/v1/checkout/sessions", &[("mode", "payment"), ("ui_mode", "elements"), ("cancel_url", "http://127.0.0.1:1/")], None, T);
    assert_eq!(status, 400, "{err}");
}

#[test]
fn a_card_is_declined_then_paid_in_the_same_session_with_the_documented_messages() {
    let mut c = core();
    let s = session(&mut c, "card", "hosted_page", "payment");
    let path = page_path(&s);
    let card = |n: &str| vec![("card_number", n.to_string()), ("exp", "12/34".into()), ("cvc", "123".into()), ("country", "DE".into())];
    for (number, message) in [
        ("4000 0000 0000 0002", "Your card was declined."),
        ("4000 0000 0000 9995", "Your card has insufficient funds."),
        ("4000 0000 0000 0069", "Your card has expired."),
        ("4000 0000 0000 0127", "Your card's security code is incorrect."),
    ] {
        let fields = card(number);
        let pairs: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let (status, page) = submit(&mut c, &path, &pairs, T);
        assert_eq!(status, 200, "{number}");
        assert!(page.contains(message), "{number}: {page}");
    }
    let fields = card("4242 4242 4242 4242");
    let pairs: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let (status, back) = submit(&mut c, &path, &pairs, T);
    assert_eq!((status, back.as_str()), (303, "http://127.0.0.1:8081/return/ok"));
    let events = stripe_events(&c.tick(T));
    let t = types(&events);
    assert_eq!(t.iter().filter(|e| *e == "payment_intent.payment_failed").count(), 4, "{t:?}");
    assert!(t.contains(&"payment_intent.succeeded".to_string()) && t.contains(&"checkout.session.completed".to_string()), "{t:?}");
    let completed = events.iter().find(|e| e["type"] == "checkout.session.completed").unwrap();
    assert_eq!(completed["data"]["object"]["client_reference_id"], REF);
    assert_eq!(completed["data"]["object"]["payment_status"], "paid");
    let (status, _) = submit(&mut c, &path, &pairs, T);
    assert_eq!(status, 409, "a completed session takes no second payment");
}

#[test]
fn three_d_secure_asks_on_its_own_page_and_fails_or_completes_there() {
    let mut c = core();
    let s = session(&mut c, "card", "hosted_page", "payment");
    let path = page_path(&s);
    let (status, challenge) = submit(&mut c, &path, &[("card_number", "4000 0025 0000 3155"), ("exp", "12/34"), ("cvc", "123"), ("country", "DE")], T);
    assert_eq!(status, 303);
    let challenge = challenge.strip_prefix(BASE).expect("the sandbox's challenge page").to_string();
    let page = String::from_utf8_lossy(&call(&mut c, "GET", &challenge, &[], b"", T).body).into_owned();
    assert!(page.contains("Complete") && page.contains("Fail"), "{page}");
    assert!(c.tick(T).is_empty(), "nothing paid before the challenge");
    let (status, back) = submit(&mut c, &challenge, &[("action", "fail")], T);
    assert_eq!(status, 303, "back to the page for another try");
    assert_eq!(back, s["url"].as_str().unwrap());
    let (_, challenge) = submit(&mut c, &path, &[("card_number", "4000 0027 6000 3184"), ("exp", "12/34"), ("cvc", "123"), ("country", "DE")], T);
    let challenge = challenge.strip_prefix(BASE).unwrap().to_string();
    let (status, back) = submit(&mut c, &challenge, &[("action", "complete")], T);
    assert_eq!((status, back.as_str()), (303, "http://127.0.0.1:8081/return/ok"));
    let t = types(&stripe_events(&c.tick(T)));
    assert!(t.contains(&"checkout.session.completed".to_string()), "{t:?}");
}

#[test]
fn the_fields_page_answers_through_the_bridge_and_confirms_with_the_client_secret() {
    let mut c = core();
    let s = session(&mut c, "card", "elements", "payment");
    assert!(s["url"].is_null(), "elements has no hosted page");
    let secret = s["client_secret"].as_str().expect("a client secret").to_string();
    let page = String::from_utf8_lossy(&call(&mut c, "GET", "/fields/fake-stripe/v1", &[], b"", T).body).into_owned();
    for part in ["/_bridge/ready", "/_bridge/complete", "/_bridge/result", "hashchange", "cmd", "/stripe/confirm"] {
        assert!(page.contains(part), "{part}");
    }
    let r = call(&mut c, "GET", "/_bridge/ready", &[], b"", T);
    assert_eq!(r.status, 204, "the app cancels it; a browser stays on the page");
    let info = call(&mut c, "GET", &format!("/stripe/elements?cs={secret}"), &[], b"", T);
    let info: Value = serde_json::from_slice(&info.body).unwrap();
    assert_eq!((info["method"].as_str(), info["amount"].as_i64()), (Some("card"), Some(5999)), "{info}");
    let confirm = |c: &mut Core, number: &str| {
        let body = json!({"client_secret": secret, "card_number": number, "exp": "12/34", "cvc": "123", "country": "DE", "name": "Erika Muster"});
        let r = call(c, "POST", "/stripe/confirm", &[("Content-Type", "application/json")], body.to_string().as_bytes(), T);
        (r.status, serde_json::from_slice::<Value>(&r.body).unwrap_or(Value::Null))
    };
    let (_, declined) = confirm(&mut c, "4000000000000002");
    assert_eq!((declined["result"].as_str(), declined["code"].as_str()), (Some("failed"), Some("card_declined")));
    let (_, real) = confirm(&mut c, "4111111111111111");
    assert_eq!(real["code"], "sandbox_test_cards_only", "{real}");
    let (status, paid) = confirm(&mut c, "4242424242424242");
    assert_eq!((status, paid["result"].as_str(), paid["last4"].as_str()), (200, Some("succeeded"), Some("4242")));
    let (status, _) = confirm(&mut c, "4242424242424242");
    assert_eq!(status, 409);
    let state = c.state();
    assert!(state["bridge"].as_array().is_some_and(|b| b.iter().any(|m| m == "ready")), "{state}");
}

#[test]
fn a_sepa_debit_settles_on_the_compressed_timeline_or_is_returned_or_disputed() {
    let mut c = core();
    let pay = |c: &mut Core, iban: &str, now: i64| {
        let s = session(c, "sepa_debit", "hosted_page", "payment");
        let (status, _) = submit(c, &page_path(&s), &[("iban", iban)], now);
        assert_eq!(status, 303, "{iban}");
    };
    pay(&mut c, "DE89370400440532013000", T);
    let first = types(&stripe_events(&c.tick(T)));
    assert!(first.contains(&"payment_intent.processing".to_string()) && first.contains(&"checkout.session.completed".to_string()), "{first:?}");
    assert!(!first.contains(&"payment_intent.succeeded".to_string()));
    let later = types(&stripe_events(&c.tick(T + 30)));
    assert!(later.contains(&"payment_intent.succeeded".to_string()) && later.contains(&"checkout.session.async_payment_succeeded".to_string()), "{later:?}");
    pay(&mut c, "AT861904300235473202", T + 40);
    let failed = types(&stripe_events(&c.tick(T + 80)));
    assert!(failed.contains(&"payment_intent.payment_failed".to_string()) && failed.contains(&"checkout.session.async_payment_failed".to_string()), "{failed:?}");
    c.handle(&Request { method: "POST", path: "/_dev/switch", query: None, headers: &[("Host".into(), "localhost".into())], body: br#"{"name": "return_next_debit"}"# }, T + 90);
    pay(&mut c, "DE89370400440532013000", T + 90);
    let returned = types(&stripe_events(&c.tick(T + 130)));
    assert!(returned.contains(&"payment_intent.payment_failed".to_string()), "the switch returns a good IBAN's debit: {returned:?}");
    pay(&mut c, "AT591904300235473203", T + 140);
    let disputed = types(&stripe_events(&c.tick(T + 200)));
    assert!(disputed.contains(&"charge.dispute.created".to_string()), "{disputed:?}");
}

#[test]
fn a_subscription_starts_with_its_trial_renews_when_advanced_and_ends_when_deleted() {
    let mut c = core();
    let s = session(&mut c, "card", "hosted_page", "subscription");
    submit(&mut c, &page_path(&s), &[("card_number", "4242424242424242"), ("exp", "12/34"), ("cvc", "123"), ("country", "DE")], T);
    let start = stripe_events(&c.tick(T));
    let invoice = start.iter().find(|e| e["type"] == "invoice.paid").expect("the trial's invoice");
    assert_eq!(invoice["data"]["object"]["amount_paid"], 0);
    assert_eq!(invoice["data"]["object"]["parent"]["subscription_details"]["metadata"]["provider_ref"], REF);
    let r = c.handle(&Request { method: "POST", path: "/_dev/advance", query: None, headers: &[("Host".into(), "localhost".into())], body: br#"{"provider": "fake-stripe", "months": 2}"# }, T);
    assert_eq!(r.status, 200);
    let renewed = stripe_events(&c.tick(T));
    let paid: Vec<&Value> = renewed.iter().filter(|e| e["type"] == "invoice.paid").collect();
    assert_eq!(paid.len(), 2);
    assert!(paid.iter().all(|e| e["data"]["object"]["amount_paid"] == 5999 && e["data"]["object"]["billing_reason"] == "subscription_cycle"));
    let sub = invoice["data"]["object"]["parent"]["subscription_details"]["subscription"].as_str().unwrap().to_string();
    let (status, v) = stripe_api(&mut c, "DELETE", &format!("/v1/subscriptions/{sub}"), &[], None, T);
    assert_eq!((status, v["status"].as_str()), (200, Some("canceled")));
    let ended = types(&stripe_events(&c.tick(T)));
    assert!(ended.contains(&"customer.subscription.deleted".to_string()), "{ended:?}");
}

#[test]
fn a_refund_names_its_payment_intent_and_a_retry_refunds_nothing_more() {
    let mut c = core();
    let s = session(&mut c, "card", "hosted_page", "payment");
    submit(&mut c, &page_path(&s), &[("card_number", "4242424242424242"), ("exp", "12/34"), ("cvc", "123"), ("country", "DE")], T);
    c.tick(T);
    let id = s["id"].as_str().unwrap();
    let (_, read) = stripe_api(&mut c, "GET", &format!("/v1/checkout/sessions/{id}"), &[], None, T);
    let pi = read["payment_intent"].as_str().expect("its PaymentIntent").to_string();
    let form = [("payment_intent", pi.as_str()), ("amount", "1000"), ("metadata[provider_ref]", REF)];
    let key = format!("{REF}/refund/{pi}/1000");
    let (status, refund) = stripe_api(&mut c, "POST", "/v1/refunds", &form, Some(&key), T);
    assert_eq!((status, refund["amount"].as_i64()), (200, Some(1000)), "{refund}");
    let t = types(&stripe_events(&c.tick(T)));
    assert!(t.contains(&"refund.created".to_string()) && t.contains(&"charge.refunded".to_string()), "{t:?}");
    let (status, again) = stripe_api(&mut c, "POST", "/v1/refunds", &form, Some(&key), T);
    assert_eq!((status, &again), (200, &refund));
    assert!(c.tick(T).is_empty());
    let (status, _) = stripe_api(&mut c, "POST", "/v1/refunds", &[("payment_intent", pi.as_str()), ("amount", "999999")], None, T);
    assert_eq!(status, 400, "more than was paid");
}

#[test]
fn an_open_session_expires_and_a_paid_one_does_not() {
    let mut c = core();
    let s = session(&mut c, "card", "hosted_page", "payment");
    let id = s["id"].as_str().unwrap().to_string();
    let (status, v) = stripe_api(&mut c, "POST", &format!("/v1/checkout/sessions/{id}/expire"), &[], None, T);
    assert_eq!((status, v["status"].as_str()), (200, Some("expired")));
    assert!(types(&stripe_events(&c.tick(T))).contains(&"checkout.session.expired".to_string()));
    let (status, _) = submit(&mut c, &page_path(&s), &[("card_number", "4242424242424242"), ("exp", "12/34"), ("cvc", "123")], T);
    assert_eq!(status, 409, "an expired session takes nothing");
    let paid = session(&mut c, "paypal", "hosted_page", "payment");
    let (status, _) = submit(&mut c, &page_path(&paid), &[("approve", "1")], T);
    assert_eq!(status, 303, "PayPal through Stripe: approved on its test page");
    let pid = paid["id"].as_str().unwrap().to_string();
    let (status, _) = stripe_api(&mut c, "POST", &format!("/v1/checkout/sessions/{pid}/expire"), &[], None, T);
    assert_eq!(status, 400);
}

// ---- the GoCardless-shaped flow ----

/// A Billing Request with its flow, as an app's backend makes it: the flow page's path.
fn gocardless_flow(c: &mut Core) -> String {
    let token = format!("Bearer {}", Config::default().gocardless.secret_key);
    let headers = [("Authorization", token.as_str()), ("GoCardless-Version", "2015-07-06"), ("Content-Type", "application/json")];
    let br = json!({"billing_requests": {
        "mandate_request": {"scheme": "sepa_core", "currency": "EUR", "metadata": {"provider_ref": REF}},
        "subscription_request": {"amount": 5999, "currency": "EUR", "interval_unit": "monthly", "interval": 1,
                                 "count": 1, "name": "Storage 1TB, 12 months", "metadata": {"provider_ref": REF}},
        "metadata": {"provider_ref": REF}}});
    let mut h: Vec<(&str, &str)> = headers.to_vec();
    let key = format!("{REF}/{}", c.state()["gocardless"]["billing_requests"].as_array().map_or(0, Vec::len));
    h.push(("Idempotency-Key", key.as_str()));
    let r = call(c, "POST", "/gocardless/billing_requests", &h, br.to_string().as_bytes(), T);
    assert_eq!(r.status, 201, "{}", String::from_utf8_lossy(&r.body));
    let id = serde_json::from_slice::<Value>(&r.body).unwrap()["billing_requests"]["id"].as_str().unwrap().to_string();
    let flow = json!({"billing_request_flows": {"redirect_uri": "http://127.0.0.1:8081/return/ok",
                                                "exit_uri": "http://127.0.0.1:8081/return/cancel",
                                                "links": {"billing_request": id}}});
    let r = call(c, "POST", "/gocardless/billing_request_flows", &headers, flow.to_string().as_bytes(), T);
    assert_eq!(r.status, 201);
    let url = serde_json::from_slice::<Value>(&r.body).unwrap()["billing_request_flows"]["authorisation_url"].as_str().unwrap().to_string();
    url.strip_prefix(BASE).expect("on the sandbox").to_string()
}

fn gocardless_events(deliveries: &[Delivery]) -> Vec<Value> {
    let secret = Config::default().gocardless.webhook_secret;
    let mut out = Vec::new();
    for d in deliveries.iter().filter(|d| d.provider == "fake-gocardless") {
        let header = d.headers.iter().find(|(k, _)| k == "Webhook-Signature").map(|(_, v)| v.clone()).expect("signed");
        assert_eq!(header, gocardless_signature(&secret, &d.body));
        let batch: Value = serde_json::from_slice(&d.body).unwrap();
        out.extend(batch["events"].as_array().cloned().unwrap_or_default());
    }
    out
}

fn actions(events: &[Value]) -> Vec<String> {
    events.iter().map(|e| format!("{}.{}", e["resource_type"].as_str().unwrap_or(""), e["action"].as_str().unwrap_or(""))).collect()
}

#[test]
fn the_gocardless_flow_takes_a_test_iban_then_the_mandate_then_the_bank_confirmation() {
    let mut c = core();
    let flow = gocardless_flow(&mut c);
    let page = String::from_utf8_lossy(&call(&mut c, "GET", &flow, &[], b"", T).body).into_owned();
    assert!(page.contains("name=\"iban\"") && page.contains("name=\"holder\""), "{page}");
    let (status, confirm) = submit(&mut c, &flow, &[("iban", "DE02 1203 0000 0000 2020 51"), ("holder", "Erika Muster")], T);
    assert!(status == 200 && confirm.contains("This sandbox only accepts test IBANs"), "{confirm}");
    let (status, mandate) = submit(&mut c, &flow, &[("iban", "AT61 1904 3002 3457 3201"), ("holder", "Erika Muster")], T);
    assert_eq!(status, 200);
    assert!(mandate.contains("mandate") && mandate.contains("3201") && !mandate.contains("AT611904300234573201"), "the IBAN masked: {mandate}");
    assert!(mandate.contains("Erika Muster"), "the holder is shown back, from the form, never kept");
    let (status, bank) = submit(&mut c, &format!("{flow}/mandate"), &[("iban", "AT611904300234573201"), ("holder", "Erika Muster")], T);
    assert_eq!(status, 200);
    assert!(bank.contains("Confirm"), "the bank's confirmation step: {bank}");
    let (status, back) = submit(&mut c, &format!("{flow}/bank"), &[("iban", "AT611904300234573201"), ("decision", "confirm")], T);
    assert_eq!((status, back.as_str()), (303, "http://127.0.0.1:8081/return/ok"));
    let sent = c.tick(T);
    let first = actions(&gocardless_events(&sent));
    assert!(first.contains(&"billing_requests.fulfilled".to_string()) && first.contains(&"payments.created".to_string()), "{first:?}");
    let all = everything(&c, &sent);
    assert!(!all.contains("Erika") && !all.contains("AT611904300234573201"), "nothing of the payer kept");
    let later = actions(&gocardless_events(&c.tick(T + 30)));
    for step in ["payments.submitted", "payments.confirmed", "payments.paid_out"] {
        assert!(later.contains(&step.to_string()), "{step}: {later:?}");
    }
}

#[test]
fn the_dev_switches_drop_repeat_and_delay_webhooks() {
    let mut c = core();
    let dev = |c: &mut Core, path: &str, body: &str| {
        let r = c.handle(&Request { method: "POST", path, query: None, headers: &[("Host".into(), "localhost".into())], body: body.as_bytes() }, T);
        assert_eq!(r.status, 200, "{path} {body}");
    };
    dev(&mut c, "/_dev/switch", r#"{"name": "drop_next_webhook"}"#);
    let s = session(&mut c, "card", "hosted_page", "payment");
    submit(&mut c, &page_path(&s), &[("card_number", "4242424242424242"), ("exp", "12/34"), ("cvc", "123")], T);
    let sent = c.tick(T);
    assert_eq!(c.state()["webhooks"]["dropped"], 1);
    assert!(!sent.is_empty(), "only the first one is lost");
    dev(&mut c, "/_dev/switch", r#"{"name": "duplicate_next_webhook"}"#);
    dev(&mut c, "/_dev/delay", r#"{"secs": 30}"#);
    let s = session(&mut c, "card", "hosted_page", "payment");
    submit(&mut c, &page_path(&s), &[("card_number", "5555555555554444"), ("exp", "12/34"), ("cvc", "123")], T);
    assert!(c.tick(T).is_empty(), "delayed");
    let late = c.tick(T + 31);
    let ids: Vec<String> = late.iter().filter_map(|d| serde_json::from_slice::<Value>(&d.body).ok()).filter_map(|v| v["id"].as_str().map(String::from)).collect();
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(ids.len(), unique.len() + 1, "one sent twice: {ids:?}");
    // a delivery the backend did not take comes again, signed anew
    let d = late[0].clone();
    c.delivered(d.clone(), Some(500), T + 31);
    let again = c.tick(T + 60);
    assert!(again.iter().any(|x| x.body == d.body && x.attempt == 1), "retried");
}

#[test]
fn form_encoding_round_trips() {
    let pairs = [("metadata[provider_ref]", "pr_x"), ("name", "a b&c=ä")];
    let back = form_decode(&form_encode(&pairs));
    assert_eq!(back, vec![("metadata[provider_ref]".to_string(), "pr_x".to_string()), ("name".to_string(), "a b&c=ä".to_string())]);
}

#[test]
fn the_sandbox_tells_a_backend_its_test_keys_and_api_addresses() {
    let mut c = core();
    let r = call(&mut c, "GET", "/_dev/keys", &[], b"", T);
    assert_eq!(r.status, 200);
    let keys: Value = serde_json::from_slice(&r.body).unwrap();
    let stripe = &keys["providers"]["fake-stripe"];
    assert_eq!(stripe["api"], format!("{BASE}/stripe"));
    assert_eq!(stripe["secret_key"], Config::default().stripe.secret_key.as_str());
    assert_eq!(stripe["webhook_secret"], Config::default().stripe.webhook_secret.as_str());
    assert_eq!(stripe["publishable_key"], Config::default().stripe.publishable_key.as_str());
    assert_eq!(stripe["fields_page"], format!("{BASE}/fields/fake-stripe/v1"));
    let gc = &keys["providers"]["fake-gocardless"];
    assert_eq!(gc["api"], format!("{BASE}/gocardless"));
    assert_eq!(gc["secret_key"], Config::default().gocardless.secret_key.as_str());
    assert_eq!(keys["webhook_url"], Config::default().webhook_url.as_str());
    // a sandbox for one provider names that one only
    let only = Config {
        providers: vec![Kind::GoCardless],
        ..Config::default()
    };
    let mut c = Core::new(&only, BASE).unwrap();
    let r = call(&mut c, "GET", "/_dev/keys", &[], b"", T);
    let keys: Value = serde_json::from_slice(&r.body).unwrap();
    assert!(keys["providers"].get("fake-stripe").is_none(), "{keys}");
}

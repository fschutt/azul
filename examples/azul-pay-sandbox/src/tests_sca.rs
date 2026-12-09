//! Strong customer authentication (3-D Secure, PSD2 SCA) in the Stripe-shaped test provider: the
//! card option that asks for a challenge, the documented 3-D Secure test cards, a plan that saves
//! its card, a renewal the issuer asks the payer to confirm, and the webhook attacks a backend
//! must survive (a wrong signature, a recorded message sent again, the same message twice).
//!
//! These tests prove that the sandbox does what Stripe's pages say (README.md names each page
//! and the day it was read, and lists where the sandbox differs). They do not prove what Stripe
//! really does. The helpers are written out here: the older tests keep theirs private.

use serde_json::Value;

use crate::{form_encode, stripe_signature, Config, Core, Delivery, Request, Response};

/// 2026-10-17 12:00 UTC.
const T: i64 = 1_791_892_800;
const BASE: &str = "http://127.0.0.1:8784";
const REF: &str = "pr_scasandboxscasandboxscas";
const SUCCESS: &str = "http://127.0.0.1:8081/return/ok";
/// The form field of Stripe's option (read 2026-12-09 at
/// <https://docs.stripe.com/payments/3d-secure/authentication-flow>).
const FIELD: &str = "payment_method_options[card][request_three_d_secure]";
const PRICE: i64 = 5999;

// The documented cards (https://docs.stripe.com/testing, read 2026-12-09).
const UNLESS_SET_UP: &str = "4000002500003155";
const ALWAYS: &str = "4000002760003184";
const ALREADY_SET_UP: &str = "4000003800000446";
const INSUFFICIENT_FUNDS: &str = "4000008260003178";
const REQUIRED: &str = "4000000000003220";
const REQUIRED_US: &str = "4000008400000027";
const DECLINED_AFTER: &str = "4000008400001629";
const LOOKUP_FAILS: &str = "4000008400001280";
const SUPPORTED: &str = "4000000000003055";
const FRICTIONLESS: &str = "4000000032200000";
const CHARGE_FAILS: &str = "4000000000000341";
const PLAIN: &str = "4242424242424242";

fn core() -> Core {
    Core::new(&Config::default(), BASE).expect("the default configuration")
}

/// A request as a loopback client sends it, with `extra` headers.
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

/// A dev call (`/_dev/...`): its JSON answer; anything but 200 fails the test.
fn dev(c: &mut Core, path: &str, body: &str, now: i64) -> Value {
    let headers = [("Host".to_string(), "localhost".to_string())];
    let r = c.handle(&Request { method: "POST", path, query: None, headers: &headers, body: body.as_bytes() }, now);
    assert_eq!(r.status, 200, "{path} {body}: {}", String::from_utf8_lossy(&r.body));
    serde_json::from_slice(&r.body).unwrap_or(Value::Null)
}

/// A dev call that is refused: its status.
fn dev_status(c: &mut Core, path: &str, body: &str, now: i64) -> u16 {
    let headers = [("Host".to_string(), "localhost".to_string())];
    c.handle(&Request { method: "POST", path, query: None, headers: &headers, body: body.as_bytes() }, now).status
}

/// A hosted Checkout Session for `method` as the answer says: its status and JSON. `extra` are
/// more form fields.
fn raw_session(c: &mut Core, mode: &str, method: &str, extra: &[(&str, &str)]) -> (u16, Value) {
    let made = c.state()["stripe"]["sessions"].as_array().map_or(0, Vec::len);
    let key = format!("{REF}/{made}");
    let expires = (T + 3600).to_string();
    let mut form = vec![
        ("mode", mode),
        ("ui_mode", "hosted_page"),
        ("client_reference_id", REF),
        ("metadata[provider_ref]", REF),
        ("line_items[0][quantity]", "1"),
        ("line_items[0][price_data][currency]", "eur"),
        ("line_items[0][price_data][unit_amount]", "5999"),
        ("line_items[0][price_data][product_data][name]", "Storage 1TB, 12 months"),
        ("payment_method_types[0]", method),
        ("expires_at", &expires),
        ("success_url", SUCCESS),
        ("cancel_url", "http://127.0.0.1:8081/return/cancel"),
    ];
    if mode == "subscription" {
        form.push(("line_items[0][price_data][recurring][interval]", "month"));
        form.push(("subscription_data[metadata][provider_ref]", REF));
        form.push(("subscription_data[trial_period_days]", "30"));
    } else {
        form.push(("payment_intent_data[metadata][provider_ref]", REF));
    }
    form.extend_from_slice(extra);
    stripe_api(c, "POST", "/v1/checkout/sessions", &form, Some(key.as_str()), T)
}

/// A card session; `request` is the 3-D Secure option the backend sends (none: it sends none).
fn card_session(c: &mut Core, mode: &str, request: Option<&str>) -> Value {
    let extra: Vec<(&str, &str)> = request.map(|r| (FIELD, r)).into_iter().collect();
    let (status, v) = raw_session(c, mode, "card", &extra);
    assert_eq!(status, 200, "{v}");
    v
}

fn page_path(s: &Value) -> String {
    s["url"].as_str().expect("a hosted page").strip_prefix(BASE).expect("on the sandbox").to_string()
}

/// Posts a form: `(status, location or body)`.
fn submit(c: &mut Core, path: &str, fields: &[(&str, &str)], now: i64) -> (u16, String) {
    let body = form_encode(fields);
    let r = call(c, "POST", path, &[("Content-Type", "application/x-www-form-urlencoded")], body.as_bytes(), now);
    let text = r.header("location").map(String::from).unwrap_or_else(|| String::from_utf8_lossy(&r.body).into_owned());
    (r.status, text)
}

fn get_page(c: &mut Core, path: &str, now: i64) -> (u16, String) {
    let r = call(c, "GET", path, &[], b"", now);
    (r.status, String::from_utf8_lossy(&r.body).into_owned())
}

/// The hosted page of `s` submitted with the test card `number`.
fn pay(c: &mut Core, s: &Value, number: &str) -> (u16, String) {
    let path = page_path(s);
    submit(c, &path, &[("card_number", number), ("exp", "12/34"), ("cvc", "123"), ("country", "DE")], T)
}

/// The path of a page of the sandbox named by an absolute address.
fn path_of(url: &str) -> String {
    url.strip_prefix(BASE).expect("on the sandbox").to_string()
}

/// The `Stripe-Signature` header of a delivery.
fn signature_of(d: &Delivery) -> String {
    d.headers.iter().find(|(k, _)| k == "Stripe-Signature").map(|(_, v)| v.clone()).expect("signed")
}

/// When a delivery was signed (the `t=` of its header).
fn signed_at(d: &Delivery) -> i64 {
    signature_of(d).split(',').find_map(|p| p.strip_prefix("t=")).and_then(|t| t.parse().ok()).expect("t=")
}

/// Whether the signature of a delivery is the one Stripe's scheme gives for its body.
fn is_valid(d: &Delivery) -> bool {
    let secret = Config::default().stripe.webhook_secret;
    stripe_signature(&secret, signed_at(d), &d.body) == signature_of(d)
}

/// The events of `deliveries`, whatever their signature.
fn decode(deliveries: &[Delivery]) -> Vec<Value> {
    deliveries.iter().filter(|d| d.provider == "fake-stripe").map(|d| serde_json::from_slice(&d.body).expect("an event")).collect()
}

/// The events of `deliveries`, each signature checked.
fn events(deliveries: &[Delivery]) -> Vec<Value> {
    for d in deliveries {
        assert!(is_valid(d), "the signature Stripe's scheme gives");
    }
    decode(deliveries)
}

fn types(events: &[Value]) -> Vec<String> {
    events.iter().map(|e| e["type"].as_str().unwrap_or("").to_string()).collect()
}

/// The one event of `kind`.
fn one<'a>(events: &'a [Value], kind: &str) -> &'a Value {
    let found: Vec<&Value> = events.iter().filter(|e| e["type"] == kind).collect();
    assert_eq!(found.len(), 1, "exactly one {kind}: {:?}", types(events));
    found[0]
}

fn obj(event: &Value) -> &Value {
    &event["data"]["object"]
}

fn state_list(c: &Core, what: &str) -> Vec<Value> {
    c.state()["stripe"][what].as_array().cloned().unwrap_or_default()
}

/// How many PaymentIntents (not the plan's saved cards) have succeeded.
fn payments_succeeded(c: &Core) -> usize {
    state_list(c, "payment_intents")
        .iter()
        .filter(|i| i["id"].as_str().is_some_and(|id| id.starts_with("pi_")) && i["status"] == "succeeded")
        .count()
}

/// Recurring plans charge their next month now; how many were charged.
fn advance(c: &mut Core) -> i64 {
    dev(c, "/_dev/advance", r#"{"provider": "fake-stripe", "months": 1}"#, T)["charged"].as_i64().expect("a count")
}

/// A plan with a free first month started on `card`: the 3-D Secure step is answered when the
/// card asks for one. The plan's id; the start's events are taken.
fn start_plan(c: &mut Core, card: &str, request: Option<&str>) -> String {
    let s = card_session(c, "subscription", request);
    let (status, location) = pay(c, &s, card);
    assert_eq!(status, 303, "{location}");
    match location.strip_prefix(BASE).filter(|p| p.starts_with("/stripe/3ds/")) {
        Some(step) => {
            let (status, back) = submit(c, step, &[("action", "complete")], T);
            assert_eq!((status, back.as_str()), (303, SUCCESS));
        }
        None => assert_eq!(location, SUCCESS),
    }
    let started = events(&c.tick(T));
    let paid = one(&started, "invoice.paid");
    assert_eq!(obj(paid)["amount_paid"], 0, "the first month is free");
    obj(paid)["parent"]["subscription_details"]["subscription"].as_str().expect("its plan").to_string()
}

// ---- the option ----

#[test]
fn sca_the_card_option_is_kept_on_the_session_and_only_documented_values_are_taken() {
    let mut c = core();
    for value in ["automatic", "any", "challenge"] {
        let s = card_session(&mut c, "payment", Some(value));
        assert_eq!(s["payment_method_options"]["card"]["request_three_d_secure"], value);
    }
    let s = card_session(&mut c, "payment", None);
    assert_eq!(s["payment_method_options"], serde_json::json!({}), "left out: nothing is claimed");
    let (status, v) = raw_session(&mut c, "payment", "card", &[(FIELD, "always")]);
    assert_eq!((status, v["error"]["code"].as_str()), (400, Some("parameter_invalid")), "{v}");
    assert!(v["error"]["message"].as_str().unwrap_or("").contains("automatic, any, challenge"), "{v}");
    // a card option on a debit is a mistake of the backend, which its tests should show
    let (status, v) = raw_session(&mut c, "payment", "sepa_debit", &[(FIELD, "challenge")]);
    assert_eq!((status, v["error"]["code"].as_str()), (400, Some("parameter_invalid")), "{v}");
    assert_eq!(state_list(&c, "sessions").len(), 4, "a refused session is not kept");
}

// ---- a payment with the payer present ----

#[test]
fn sca_a_card_that_supports_3ds_is_asked_only_when_the_checkout_requests_it() {
    for (request, asks) in [(None, false), (Some("automatic"), false), (Some("any"), true), (Some("challenge"), true)] {
        let mut c = core();
        let s = card_session(&mut c, "payment", request);
        let (status, location) = pay(&mut c, &s, SUPPORTED);
        assert_eq!(status, 303, "{request:?}");
        if asks {
            let step = path_of(&location);
            assert!(step.starts_with("/stripe/3ds/pi_"), "{request:?}: {location}");
            assert!(c.tick(T).is_empty(), "nothing is paid before the payer answers");
            let (status, back) = submit(&mut c, &step, &[("action", "complete")], T);
            assert_eq!((status, back.as_str()), (303, SUCCESS));
        } else {
            assert_eq!(location, SUCCESS, "{request:?}: no step");
        }
        let t = types(&events(&c.tick(T)));
        assert_eq!(t.iter().filter(|k| *k == "payment_intent.succeeded").count(), 1, "{request:?}: {t:?}");
    }
}

#[test]
fn sca_a_challenge_that_is_completed_pays_once_and_a_second_answer_changes_nothing() {
    let mut c = core();
    let s = card_session(&mut c, "payment", Some("challenge"));
    let (status, location) = pay(&mut c, &s, UNLESS_SET_UP);
    assert_eq!(status, 303);
    let step = path_of(&location);
    let (status, page) = get_page(&mut c, &step, T);
    assert_eq!(status, 200);
    assert!(page.contains("Complete") && page.contains("Fail"), "{page}");
    assert!(c.tick(T).is_empty(), "nothing is paid before the payer answers");
    let (status, back) = submit(&mut c, &step, &[("action", "complete")], T);
    assert_eq!((status, back.as_str()), (303, SUCCESS));
    let paid = events(&c.tick(T));
    let t = types(&paid);
    for kind in ["charge.succeeded", "payment_intent.succeeded", "checkout.session.completed"] {
        assert_eq!(t.iter().filter(|k| *k == kind).count(), 1, "{kind}: {t:?}");
    }
    assert_eq!(obj(one(&paid, "payment_intent.succeeded"))["amount_received"], PRICE);
    // the step is closed: answering it again pays nothing more
    let (status, _) = submit(&mut c, &step, &[("action", "complete")], T);
    assert_eq!(status, 409);
    assert!(c.tick(T).is_empty());
    assert_eq!(payments_succeeded(&c), 1);
}

#[test]
fn sca_a_challenge_that_fails_pays_nothing_says_authentication_required_and_the_session_stays_open() {
    let mut c = core();
    let s = card_session(&mut c, "payment", Some("challenge"));
    let (_, location) = pay(&mut c, &s, UNLESS_SET_UP);
    let (status, back) = submit(&mut c, &path_of(&location), &[("action", "fail")], T);
    assert_eq!((status, back.as_str()), (303, s["url"].as_str().unwrap_or("")), "back to the page for another try");
    let failed = events(&c.tick(T));
    let t = types(&failed);
    assert_eq!(t, ["payment_intent.payment_failed"], "no charge, no completed session");
    let error = &obj(one(&failed, "payment_intent.payment_failed"))["last_payment_error"];
    assert_eq!(error["code"], "authentication_required", "{error}");
    assert!(state_list(&c, "payment_intents").iter().all(|i| i["status"] == "requires_payment_method"));
    // the same session takes another card
    let (status, again) = pay(&mut c, &s, PLAIN);
    assert_eq!((status, again.as_str()), (303, SUCCESS));
    let paid = types(&events(&c.tick(T)));
    assert_eq!(paid.iter().filter(|k| *k == "payment_intent.succeeded").count(), 1, "{paid:?}");
    assert!(!paid.contains(&"payment_intent.payment_failed".to_string()), "the failure is not sent again: {paid:?}");
    assert_eq!(payments_succeeded(&c), 1);
}

#[test]
fn sca_every_card_that_needs_authentication_asks_the_payer_present_and_is_paid_after_it() {
    for card in [UNLESS_SET_UP, ALWAYS, ALREADY_SET_UP, REQUIRED, REQUIRED_US] {
        let mut c = core();
        let s = card_session(&mut c, "payment", None);
        let (status, location) = pay(&mut c, &s, card);
        assert_eq!(status, 303, "{card}");
        let step = path_of(&location);
        assert!(step.starts_with("/stripe/3ds/pi_"), "{card}: {location}");
        let (status, back) = submit(&mut c, &step, &[("action", "complete")], T);
        assert_eq!((status, back.as_str()), (303, SUCCESS), "{card}");
        let t = types(&events(&c.tick(T)));
        assert_eq!(t.iter().filter(|k| *k == "payment_intent.succeeded").count(), 1, "{card}: {t:?}");
    }
}

#[test]
fn sca_a_card_declined_after_its_challenge_names_the_documented_decline() {
    for (card, decline) in [(DECLINED_AFTER, "generic_decline"), (INSUFFICIENT_FUNDS, "insufficient_funds")] {
        let mut c = core();
        let s = card_session(&mut c, "payment", None);
        let (_, location) = pay(&mut c, &s, card);
        let step = path_of(&location);
        assert!(step.starts_with("/stripe/3ds/pi_"), "{card}: {location}");
        let (status, back) = submit(&mut c, &step, &[("action", "complete")], T);
        assert_eq!((status, back.as_str()), (303, s["url"].as_str().unwrap_or("")), "{card}: back to the page");
        let failed = events(&c.tick(T));
        assert_eq!(types(&failed), ["payment_intent.payment_failed"], "{card}");
        let error = &obj(&failed[0])["last_payment_error"];
        assert_eq!((error["code"].as_str(), error["decline_code"].as_str()), (Some("card_declined"), Some(decline)), "{card}: {error}");
        assert_eq!(payments_succeeded(&c), 0, "{card}");
    }
}

#[test]
fn sca_a_card_whose_3ds_lookup_fails_is_declined_without_a_step_and_a_frictionless_one_is_paid_without_a_prompt() {
    let mut c = core();
    let s = card_session(&mut c, "payment", Some("challenge"));
    let (status, page) = pay(&mut c, &s, LOOKUP_FAILS);
    assert_eq!(status, 200, "the page again, with the reason");
    assert!(page.contains("Your card was declined."), "{page}");
    assert_eq!(types(&events(&c.tick(T))), ["payment_intent.payment_failed"]);
    let s = card_session(&mut c, "payment", Some("challenge"));
    let (status, location) = pay(&mut c, &s, FRICTIONLESS);
    assert_eq!((status, location.as_str()), (303, SUCCESS), "authenticated without a prompt");
    let t = types(&events(&c.tick(T)));
    assert_eq!(t.iter().filter(|k| *k == "payment_intent.succeeded").count(), 1, "{t:?}");
}

// ---- a plan that saves its card ----

#[test]
fn sca_a_plan_starts_when_its_card_is_authenticated_and_does_not_when_it_is_not() {
    let mut c = core();
    // answered: the plan starts, with the free month's invoice and no payment of its own
    let s = card_session(&mut c, "subscription", Some("challenge"));
    let (status, location) = pay(&mut c, &s, UNLESS_SET_UP);
    assert_eq!(status, 303);
    let step = path_of(&location);
    assert!(step.starts_with("/stripe/3ds/seti_"), "the card is saved, no payment: {location}");
    assert!(c.tick(T).is_empty(), "no plan before the payer answers");
    let (status, page) = get_page(&mut c, &step, T);
    assert_eq!(status, 200);
    assert!(page.contains("Complete"), "{page}");
    let (status, back) = submit(&mut c, &step, &[("action", "complete")], T);
    assert_eq!((status, back.as_str()), (303, SUCCESS));
    let started = events(&c.tick(T));
    assert!(types(&started).iter().all(|k| !k.starts_with("payment_intent.")), "{:?}", types(&started));
    assert_eq!(obj(one(&started, "invoice.paid"))["amount_paid"], 0);
    assert_eq!(state_list(&c, "subscriptions")[0]["status"], "trialing");
    // not answered: no plan, the session stays open for another card
    let s = card_session(&mut c, "subscription", Some("challenge"));
    let (_, location) = pay(&mut c, &s, UNLESS_SET_UP);
    let (status, back) = submit(&mut c, &path_of(&location), &[("action", "fail")], T);
    assert_eq!((status, back.as_str()), (303, s["url"].as_str().unwrap_or("")));
    assert!(c.tick(T).is_empty(), "nothing started");
    assert_eq!(state_list(&c, "subscriptions").len(), 1, "still the first plan only");
    let (status, _) = get_page(&mut c, &page_path(&s), T);
    assert_eq!(status, 200, "the session is open");
    let (status, again) = pay(&mut c, &s, PLAIN);
    assert_eq!((status, again.as_str()), (303, SUCCESS));
    assert_eq!(state_list(&c, "subscriptions").len(), 2);
}

// ---- a renewal the issuer asks the payer about ----

#[test]
fn sca_a_renewal_the_issuer_asks_about_is_confirmed_on_the_hosted_page_and_paid_once() {
    let mut c = core();
    let sub = start_plan(&mut c, ALWAYS, Some("challenge"));
    assert_eq!(advance(&mut c), 1, "the renewal was tried");
    let asked = events(&c.tick(T));
    assert_eq!(types(&asked), ["payment_intent.requires_action", "invoice.payment_action_required", "invoice.payment_failed"]);
    let invoice = obj(one(&asked, "invoice.payment_action_required"));
    let id = invoice["id"].as_str().expect("an invoice").to_string();
    let page = invoice["hosted_invoice_url"].as_str().expect("its hosted page").to_string();
    assert!(page.starts_with(&format!("{BASE}/stripe/i/in_")), "{page}");
    assert_eq!((invoice["status"].as_str(), invoice["amount_remaining"].as_i64(), invoice["amount_paid"].as_i64()), (Some("open"), Some(PRICE), Some(0)));
    assert_eq!(invoice["parent"]["subscription_details"]["subscription"], sub.as_str());
    let intent = obj(one(&asked, "payment_intent.requires_action"));
    assert_eq!((intent["status"].as_str(), intent["amount_received"].as_i64()), (Some("requires_action"), Some(0)));
    assert!(intent["last_payment_error"].is_null());
    assert_eq!(obj(one(&asked, "invoice.payment_failed"))["id"], id.as_str());
    assert_eq!(state_list(&c, "subscriptions")[0]["status"], "past_due");
    // a backend that asks again later finds the page on the invoice
    let (status, read) = stripe_api(&mut c, "GET", &format!("/v1/invoices/{id}"), &[], None, T);
    assert_eq!((status, read["hosted_invoice_url"].as_str()), (200, Some(page.as_str())));
    // waiting charges nothing more
    assert_eq!(advance(&mut c), 0, "a plan that waits for its payer is not charged again");
    assert!(c.tick(T).is_empty());
    assert_eq!(payments_succeeded(&c), 0);
    // the payer opens the page and confirms
    let (status, html) = get_page(&mut c, &path_of(&page), T);
    assert_eq!(status, 200);
    assert!(html.contains("confirm") && html.contains("Complete") && html.contains("Fail"), "{html}");
    let (status, _) = submit(&mut c, &path_of(&page), &[("action", "complete")], T);
    assert_eq!(status, 200);
    let paid = events(&c.tick(T));
    assert_eq!(types(&paid), ["charge.succeeded", "payment_intent.succeeded", "invoice.paid"]);
    let settled = obj(one(&paid, "invoice.paid"));
    assert_eq!((settled["id"].as_str(), settled["status"].as_str(), settled["amount_paid"].as_i64()), (Some(id.as_str()), Some("paid"), Some(PRICE)));
    assert_eq!(settled["parent"]["subscription_details"]["subscription"], sub.as_str());
    assert_eq!(state_list(&c, "subscriptions")[0]["status"], "active");
    assert_eq!(state_list(&c, "subscriptions")[0]["periods"], 1);
    assert_eq!(payments_succeeded(&c), 1);
    // a second confirmation of the same invoice changes nothing: no second charge
    let (status, _) = submit(&mut c, &path_of(&page), &[("action", "complete")], T);
    assert_eq!(status, 200);
    assert!(c.tick(T).is_empty(), "no event for a paid invoice");
    assert_eq!(payments_succeeded(&c), 1, "one charge for the month");
    let (_, read) = stripe_api(&mut c, "GET", &format!("/v1/invoices/{id}"), &[], None, T);
    assert_eq!((read["status"].as_str(), read["hosted_invoice_url"].as_str()), (Some("paid"), Some(page.as_str())));
    // this card is asked again for the next month
    assert_eq!(advance(&mut c), 1);
    let next = events(&c.tick(T));
    assert!(types(&next).contains(&"invoice.payment_action_required".to_string()), "{:?}", types(&next));
    assert_ne!(obj(one(&next, "invoice.payment_action_required"))["id"], id.as_str(), "a new invoice");
    // nothing of a card is kept
    assert!(!c.state().to_string().contains(ALWAYS));
}

#[test]
fn sca_a_renewal_that_is_not_confirmed_fails_plainly_and_can_still_be_confirmed() {
    let mut c = core();
    start_plan(&mut c, ALWAYS, None);
    assert_eq!(advance(&mut c), 1);
    let asked = events(&c.tick(T));
    let page = path_of(obj(one(&asked, "invoice.payment_action_required"))["hosted_invoice_url"].as_str().expect("its page"));
    let (status, _) = submit(&mut c, &page, &[("action", "fail")], T);
    assert_eq!(status, 200);
    let failed = events(&c.tick(T));
    assert_eq!(types(&failed), ["payment_intent.payment_failed", "invoice.payment_failed"]);
    assert_eq!(obj(&failed[0])["last_payment_error"]["code"], "authentication_required");
    assert_eq!(state_list(&c, "subscriptions")[0]["status"], "past_due");
    assert_eq!(payments_succeeded(&c), 0);
    // the invoice is open: the payer may confirm later
    let (_, html) = get_page(&mut c, &page, T + 86_400);
    assert!(html.contains("Complete"), "{html}");
    submit(&mut c, &page, &[("action", "complete")], T + 86_400);
    let paid = types(&events(&c.tick(T + 86_400)));
    assert_eq!(paid, ["charge.succeeded", "payment_intent.succeeded", "invoice.paid"]);
    assert_eq!(state_list(&c, "subscriptions")[0]["status"], "active");
}

#[test]
fn sca_the_next_renewal_of_any_plan_can_be_made_to_ask_and_the_one_after_pays() {
    let mut c = core();
    let sub = start_plan(&mut c, PLAIN, None);
    dev(&mut c, "/_dev/switch", r#"{"name": "auth_required_next_renewal"}"#, T);
    assert_eq!(c.state()["switches"]["auth_required_next_renewal"], true);
    assert_eq!(advance(&mut c), 1);
    let asked = events(&c.tick(T));
    assert!(types(&asked).contains(&"invoice.payment_action_required".to_string()), "{:?}", types(&asked));
    assert_eq!(obj(one(&asked, "invoice.payment_action_required"))["parent"]["subscription_details"]["subscription"], sub.as_str());
    assert_eq!(c.state()["switches"]["auth_required_next_renewal"], false, "once");
    let page = path_of(obj(one(&asked, "invoice.payment_action_required"))["hosted_invoice_url"].as_str().expect("its page"));
    submit(&mut c, &page, &[("action", "complete")], T);
    assert_eq!(types(&events(&c.tick(T))), ["charge.succeeded", "payment_intent.succeeded", "invoice.paid"]);
    // the switch was once: the next month is paid without the payer
    assert_eq!(advance(&mut c), 1);
    let plain = events(&c.tick(T));
    assert_eq!(types(&plain), ["invoice.paid"]);
    assert_eq!(obj(&plain[0])["amount_paid"], PRICE);
}

#[test]
fn sca_a_card_set_up_by_the_plans_checkout_renews_without_the_payer() {
    for card in [UNLESS_SET_UP, ALREADY_SET_UP] {
        let mut c = core();
        start_plan(&mut c, card, None);
        assert_eq!(advance(&mut c), 1, "{card}");
        let renewed = events(&c.tick(T));
        assert_eq!(types(&renewed), ["invoice.paid"], "{card}");
        assert_eq!(obj(&renewed[0])["amount_paid"], PRICE, "{card}");
    }
}

#[test]
fn sca_a_renewal_that_is_declined_is_a_plain_failure_with_its_documented_reason() {
    for (card, decline) in [(CHARGE_FAILS, "generic_decline"), (INSUFFICIENT_FUNDS, "insufficient_funds")] {
        let mut c = core();
        start_plan(&mut c, card, None);
        assert_eq!(advance(&mut c), 1, "{card}");
        let failed = events(&c.tick(T));
        assert_eq!(types(&failed), ["payment_intent.payment_failed", "invoice.payment_failed"], "{card}");
        let error = &obj(&failed[0])["last_payment_error"];
        assert_eq!((error["code"].as_str(), error["decline_code"].as_str()), (Some("card_declined"), Some(decline)), "{card}: {error}");
        assert_eq!(state_list(&c, "subscriptions")[0]["status"], "past_due", "{card}");
        assert_eq!(advance(&mut c), 0, "{card}: a failed plan is not charged again");
    }
    // a card that cannot be charged is declined at once when there is no free month
    let mut c = core();
    let s = card_session(&mut c, "payment", None);
    let (status, page) = pay(&mut c, &s, CHARGE_FAILS);
    assert_eq!(status, 200);
    assert!(page.contains("declined"), "{page}");
}

#[test]
fn sca_the_hosted_invoice_page_is_only_for_invoices_that_exist() {
    let mut c = core();
    let (status, _) = get_page(&mut c, "/stripe/i/in_nothingnothingnothing", T);
    assert_eq!(status, 404);
    let (status, _) = submit(&mut c, "/stripe/i/in_nothingnothingnothing", &[("action", "complete")], T);
    assert_eq!(status, 404);
    assert!(c.tick(T).is_empty());
}

// ---- the webhook attacks ----

#[test]
fn sca_a_webhook_with_a_wrong_signature_is_sent_once_and_only_that_one() {
    let mut c = core();
    dev(&mut c, "/_dev/switch", r#"{"name": "bad_signature_next"}"#, T);
    assert_eq!(c.state()["switches"]["bad_signature_next"], true);
    let s = card_session(&mut c, "payment", None);
    pay(&mut c, &s, PLAIN);
    let sent = c.tick(T);
    assert!(sent.len() >= 2, "a payment sends several events");
    assert!(!is_valid(&sent[0]), "the first one cannot match its body");
    assert!(sent[0].headers.iter().any(|(k, v)| k == "Stripe-Signature" && v.starts_with("t=")), "it still looks like a signature");
    assert!(sent[1..].iter().all(is_valid), "the others are signed as they should be");
    assert_eq!(c.state()["switches"]["bad_signature_next"], false, "once");
    assert!(decode(&sent).iter().all(|e| e["object"] == "event"), "the bodies are real events: only the signature is wrong");
}

#[test]
fn sca_a_recorded_webhook_is_sent_again_with_its_first_signature_so_only_its_age_gives_it_away() {
    let mut c = core();
    assert_eq!(dev_status(&mut c, "/_dev/replay", "{}", T), 409, "nothing has left yet");
    let s = card_session(&mut c, "payment", None);
    pay(&mut c, &s, PLAIN);
    let sent = c.tick(T);
    let last = sent.last().cloned().expect("a delivery");
    assert!(sent.iter().all(is_valid));
    assert_eq!(dev(&mut c, "/_dev/replay", r#"{"times": 2}"#, T)["queued"], 2);
    // six minutes later: Stripe's tolerance is five
    let again = c.tick(T + 360);
    assert_eq!(again.len(), 2);
    for d in &again {
        assert_eq!(d.body, last.body, "byte for byte");
        assert_eq!(signature_of(d), signature_of(&last), "not signed again");
        assert!(is_valid(d), "the signature is still a true one");
        assert_eq!(signed_at(d), T);
        assert!(T + 360 - signed_at(d) > 300, "older than the tolerance");
    }
    assert!(c.tick(T + 400).is_empty(), "a replay is sent once");
    // how many at once is bounded
    assert_eq!(dev_status(&mut c, "/_dev/replay", r#"{"times": 0}"#, T), 400);
    assert_eq!(dev_status(&mut c, "/_dev/replay", r#"{"times": 11}"#, T), 400);
    assert_eq!(dev_status(&mut c, "/_dev/replay", r#"{"times": "many"}"#, T), 200, "not a number: one copy");
}

#[test]
fn sca_the_same_action_event_twice_carries_one_event_id() {
    let mut c = core();
    start_plan(&mut c, ALWAYS, None);
    dev(&mut c, "/_dev/switch", r#"{"name": "duplicate_next_webhook"}"#, T);
    advance(&mut c);
    let sent = events(&c.tick(T));
    let ids: Vec<&str> = sent.iter().filter_map(|e| e["id"].as_str()).collect();
    let mut unique = ids.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(ids.len(), unique.len() + 1, "one event sent twice: {ids:?}");
    assert_eq!(types(&sent).iter().filter(|k| *k == "payment_intent.requires_action").count(), 2, "the first one, twice");
}

#[test]
fn sca_a_dispute_arrives_later_as_its_own_event_naming_the_charge() {
    let mut c = core();
    let s = card_session(&mut c, "payment", Some("challenge"));
    let (status, location) = pay(&mut c, &s, "4000000000000259");
    assert_eq!((status, location.as_str()), (303, SUCCESS));
    let first = types(&events(&c.tick(T)));
    assert!(first.contains(&"charge.succeeded".to_string()), "{first:?}");
    assert!(!first.contains(&"charge.dispute.created".to_string()), "a dispute is later: {first:?}");
    let later = events(&c.tick(T + 3_600));
    let dispute = obj(one(&later, "charge.dispute.created"));
    assert_eq!((dispute["reason"].as_str(), dispute["status"].as_str()), (Some("fraudulent"), Some("needs_response")));
    assert!(dispute["charge"].as_str().is_some_and(|c| c.starts_with("ch_")));
}

#[test]
fn sca_a_switch_that_does_not_exist_is_refused_with_the_names_that_do() {
    let mut c = core();
    let headers = [("Host".to_string(), "localhost".to_string())];
    let body = br#"{"name": "approve_everything"}"#;
    let r = c.handle(&Request { method: "POST", path: "/_dev/switch", query: None, headers: &headers, body }, T);
    assert_eq!(r.status, 400);
    let text = String::from_utf8_lossy(&r.body).into_owned();
    assert!(text.contains("auth_required_next_renewal") && text.contains("bad_signature_next"), "{text}");
}

#[test]
fn sca_a_backend_follows_a_plan_to_its_waiting_payment_the_way_stripe_links_them() {
    let mut c = core();
    let sub = start_plan(&mut c, ALWAYS, Some("challenge"));
    // a plan in its free month: the one invoice is paid, nothing waits
    let (status, plan) = stripe_api(&mut c, "GET", &format!("/v1/subscriptions/{sub}"), &[], None, T);
    assert_eq!((status, plan["status"].as_str()), (200, Some("trialing")));
    let first = plan["latest_invoice"].as_str().expect("the first invoice").to_string();
    let (_, read) = stripe_api(&mut c, "GET", &format!("/v1/invoices/{first}"), &[], None, T);
    assert_eq!(read["status"], "paid");
    // the renewal asks the issuer: the plan is past due and its latest invoice is the open one
    assert_eq!(advance(&mut c), 1);
    let asked = events(&c.tick(T));
    let invoice = obj(one(&asked, "invoice.payment_action_required"));
    let id = invoice["id"].as_str().expect("an invoice").to_string();
    let (_, plan) = stripe_api(&mut c, "GET", &format!("/v1/subscriptions/{sub}"), &[], None, T);
    assert_eq!((plan["status"].as_str(), plan["latest_invoice"].as_str()), (Some("past_due"), Some(id.as_str())));
    let (_, read) = stripe_api(&mut c, "GET", &format!("/v1/invoices/{id}?expand%5B%5D=payments"), &[], None, T);
    assert_eq!(read["status"], "open");
    let pi = read["payments"]["data"][0]["payment"]["payment_intent"].as_str().expect("its PaymentIntent").to_string();
    let (_, intent) = stripe_api(&mut c, "GET", &format!("/v1/payment_intents/{pi}"), &[], None, T);
    assert_eq!(intent["status"], "requires_action");
    // the payer confirms on the page: the same invoice is paid, the plan is active again
    let page = read["hosted_invoice_url"].as_str().expect("its page").to_string();
    let (status, _) = submit(&mut c, &path_of(&page), &[("action", "complete")], T);
    assert_eq!(status, 200);
    let _ = c.tick(T);
    let (_, plan) = stripe_api(&mut c, "GET", &format!("/v1/subscriptions/{sub}"), &[], None, T);
    assert_eq!((plan["status"].as_str(), plan["latest_invoice"].as_str()), (Some("active"), Some(id.as_str())));
    let (_, intent) = stripe_api(&mut c, "GET", &format!("/v1/payment_intents/{pi}"), &[], None, T);
    assert_eq!(intent["status"], "succeeded");
    let (_, read) = stripe_api(&mut c, "GET", &format!("/v1/invoices/{id}"), &[], None, T);
    assert_eq!(read["status"], "paid");
}

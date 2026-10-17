//! The checkout routes of the provider adapters: the offers, a checkout's provider session under
//! a fresh reference, its surface switch and abandon, the end of a recurring plan, the providers'
//! webhooks applied once each (approve, a month paid, a failed debit, a chargeback found through
//! its PaymentIntent), and the hourly reconcile that finds a lost webhook's payment.

use std::sync::{Arc, Mutex};

use azlin_proto::acme::{AcmeHttp, BoxFut, HttpRequest, Reply};
use serde_json::{json, Value};

use crate::drives::pending_tests::body_of;
use crate::price_tests::{decided, priced, priced_answers, T0};
use crate::providers::{form_decode, gocardless, stripe, Mode, Providers, Secrets};
use crate::tests::{post, ready, scripted, Row, Scripted};
use crate::{Request, Service};

const REF: &str = "pr_abcdefghijklmnopqrstuvwxyz";
const BASE: &str = "http://127.0.0.1:8081";

/// What the providers' APIs were sent: `(method, url, body)`.
type Seen = Arc<Mutex<Vec<(String, String, String)>>>;

/// A provider API that answers by URL: the first answer whose needle is in the URL (none: 500).
struct Api {
    answers: Vec<(&'static str, u16, Value)>,
    seen: Seen,
}

impl AcmeHttp for Api {
    fn send<'a>(&'a self, req: HttpRequest<'a>) -> BoxFut<'a, Result<Reply, String>> {
        let body = String::from_utf8_lossy(req.body.as_deref().unwrap_or_default()).into_owned();
        self.seen
            .lock()
            .unwrap()
            .push((req.method.to_string(), req.url.to_string(), body));
        let (status, answer) = self
            .answers
            .iter()
            .find(|(needle, _, _)| req.url.contains(needle))
            .map(|(_, s, v)| (*s, v.clone()))
            .unwrap_or((500, json!({})));
        Box::pin(async move {
            Ok(Reply {
                status,
                headers: vec![],
                body: serde_json::to_vec(&answer).unwrap(),
            })
        })
    }
}

fn keys() -> Vec<Secrets> {
    vec![
        Secrets {
            id: "stripe".into(),
            mode: Mode::Test,
            secret_key: "sk_test_secret".into(),
            webhook_secrets: vec!["whsec_routes".into()],
            public: Some("pk_test_public".into()),
            api_base: None,
            fields_page: Some(format!("{BASE}/fields/stripe/v1")),
            test_clocks: false,
            methods: vec![],
        },
        Secrets {
            id: "gocardless".into(),
            mode: Mode::Test,
            secret_key: "sandbox_token".into(),
            webhook_secrets: vec!["gc-routes".into()],
            public: None,
            api_base: None,
            fields_page: None,
            test_clocks: false,
            methods: vec![],
        },
    ]
}

/// A priced server with both providers, its database answering `more` too, its providers' APIs
/// answering `api`: the server, the statements it sent, what the APIs were sent.
fn server(
    more: Vec<(&'static str, Vec<Row>)>,
    api: Vec<(&'static str, u16, Value)>,
) -> (Service<Scripted>, Arc<Mutex<Vec<Value>>>, Seen) {
    server_with(decided(1, 0), more, api)
}

/// [`server`] selling from `ladder`.
fn server_with(
    ladder: azlin_proto::prices::Ladder,
    more: Vec<(&'static str, Vec<Row>)>,
    api: Vec<(&'static str, u16, Value)>,
) -> (Service<Scripted>, Arc<Mutex<Vec<Value>>>, Seen) {
    let mut answers = more;
    answers.extend(priced_answers(&[(ladder, true)]));
    let (svc, sent) = priced(answers);
    let seen: Seen = Arc::default();
    let http = Api {
        answers: api,
        seen: seen.clone(),
    };
    let list = Providers::build(keys(), false, BASE).expect("the providers");
    (svc.with_providers(list, Some(Box::new(http))), sent, seen)
}

/// A stored provider checkout of 1TB for 12 months (or a monthly plan).
fn row(status: &str, provider: &str, method: &str, recurring: bool) -> Row {
    vec![
        ("id", json!("ck_routes")),
        ("status", json!(status)),
        ("tier", json!("1TB")),
        ("months", json!(if recurring { 1 } else { 12 })),
        ("amount_cents", json!(if recurring { 599 } else { 5999 })),
        ("currency", json!("EUR")),
        ("vat_country", json!("DE")),
        ("provider", json!(provider)),
        ("provider_ref", json!(REF)),
        ("provider_method", json!(method)),
        ("provider_session", json!("cs_a")),
        ("recurring", json!(if recurring { 1 } else { 0 })),
        ("mandate_ref", Value::Null),
        ("issue_key_hash", Value::Null),
        ("claim_key", Value::Null),
    ]
}

fn get(path: &str, query: &str) -> Request {
    Request {
        method: "GET".into(),
        query: (!query.is_empty()).then(|| query.to_string()),
        ..post(path, "")
    }
}

fn checkout(fields: Value) -> Request {
    let (_, public) = azlin_proto::claim::generate();
    let mut body = json!({"tier": "1TB", "months": 12, "claim_key": azlin_proto::b64(&public),
                          "vat_country": "DE", "withdrawal_consent": true});
    if let (Some(b), Some(f)) = (body.as_object_mut(), fields.as_object()) {
        for (k, v) in f {
            b.insert(k.clone(), v.clone());
        }
    }
    post("/v1/checkout", &body.to_string())
}

fn sqls(sent: &Arc<Mutex<Vec<Value>>>) -> Vec<String> {
    sent.lock()
        .unwrap()
        .iter()
        .map(|s| s["sql"].as_str().unwrap_or("").to_string())
        .collect()
}

/// The arguments of the first statement starting with `prefix`, as text.
fn args_of(sent: &Arc<Mutex<Vec<Value>>>, prefix: &str) -> Vec<String> {
    sent.lock()
        .unwrap()
        .iter()
        .find(|s| s["sql"].as_str().unwrap_or("").starts_with(prefix))
        .map(|s| {
            s["args"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|a| a["value"].as_str().map(String::from).unwrap_or_else(|| a["value"].to_string()))
                .collect()
        })
        .unwrap_or_default()
}

fn stripe_hook(kind: &str, object: Value) -> Request {
    let body = serde_json::to_vec(&json!({"id": "evt_w1", "object": "event", "created": T0 - 5,
                                          "type": kind, "data": {"object": object}}))
    .unwrap();
    Request {
        headers: vec![("Stripe-Signature".into(), stripe::sign("whsec_routes", T0, &body))],
        body,
        ..post("/v1/webhook/stripe", "")
    }
}

// ---- the offers ----

#[test]
fn the_options_are_404_without_providers_and_list_each_provider_s_methods_with_the_price() {
    let (bare, _) = scripted(vec![]);
    let r = ready(bare.handle(get("/v1/checkout/options", "tier=1TB"), T0));
    assert_eq!(r.status, 404, "an older server: the apps pay on the v1 page");
    let (svc, _, _) = server(vec![], vec![]);
    let r = ready(svc.handle(get("/v1/checkout/options", "tier=1TB&months=12&country=DE&currency=EUR"), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    let offers = body["offers"].as_array().cloned().unwrap_or_default();
    let ids: Vec<&str> = offers.iter().filter_map(|o| o["provider"].as_str()).collect();
    assert_eq!(ids, ["stripe", "gocardless"], "{body}");
    assert_eq!(offers[1]["default"], true, "SEPA Direct Debit is the default: {body}");
    assert_eq!(offers[0]["default"], false);
    assert_eq!(offers[0]["fields_page"], format!("{BASE}/fields/stripe/v1"));
    assert_eq!(offers[0]["return"]["success"], format!("{BASE}/return/ok"));
    let methods: Vec<&str> = offers[0]["methods"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["method"].as_str())
        .collect();
    assert_eq!(methods[..3], ["paypal", "sepa_debit", "card"], "Germany's own order, from the registry");
    assert_eq!(offers[0]["methods"][0]["surfaces"], json!(["browser"]), "PayPal never in a webview");
    let order: Vec<(String, String)> = body["order"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|o| (o["method"].as_str().unwrap_or("").to_string(), o["provider"].as_str().unwrap_or("").to_string()))
        .collect();
    let first: Vec<(&str, &str)> = order.iter().take(3).map(|(m, p)| (m.as_str(), p.as_str())).collect();
    assert_eq!(first, [("paypal", "stripe"), ("sepa_debit", "stripe"), ("card", "stripe")], "{body}");
    assert!(!order.iter().any(|(m, _)| m == "amazon_pay"), "not on Germany's list: {body}");
    assert_eq!(offers[1]["methods"][0]["settles"], "days");
    assert_eq!(body["price"]["amount_cents"], 5999, "{body}");
    assert_eq!(body["price"]["vat_rate_permille"], 190);
    assert!(body["legal"]["withdrawal_consent"].is_string());
    let r = ready(svc.handle(get("/v1/checkout/options", "tier=1TB&country=US&surfaces=browser"), T0));
    let body = body_of(&r);
    let offers = body["offers"].as_array().cloned().unwrap_or_default();
    assert_eq!(offers.len(), 1, "no SEPA outside its countries: {body}");
    assert_eq!(offers[0]["methods"][0]["surfaces"], json!(["browser"]), "{body}");
}

// ---- a checkout through a provider ----

#[test]
fn a_provider_checkout_gets_a_fresh_reference_and_its_session_never_names_the_checkout() {
    let session = json!({"id": "cs_test_1", "object": "checkout.session", "status": "open",
                         "client_secret": "cs_test_1_secret_x", "expires_at": T0 + 3600});
    let (svc, sent, seen) = server(vec![], vec![("checkout/sessions", 200, session)]);
    let r = ready(svc.handle(checkout(json!({"provider": "stripe", "method": "card", "surface": "fields"})), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    assert_eq!(body["provider"], "stripe");
    assert_eq!(body["method"], "card");
    assert_eq!(body["amount_cents"], 5999);
    assert_eq!(body["surface"]["kind"], "fields", "{body}");
    assert_eq!(body["surface"]["client_secret"], "cs_test_1_secret_x");
    assert_eq!(body["surface"]["page"], format!("{BASE}/fields/stripe/v1"));
    assert_eq!(body["return"]["cancel"], format!("{BASE}/return/cancel"));
    let id = body["checkout_id"].as_str().unwrap_or("").to_string();
    let stored = args_of(&sent, "insert into checkouts");
    assert!(stored.iter().any(|a| a == "stripe"), "{stored:?}");
    let reference = stored.iter().find(|a| a.starts_with("pr_")).cloned().expect("a provider reference");
    let calls = seen.lock().unwrap().clone();
    assert_eq!(calls.len(), 1, "{calls:?}");
    let form: std::collections::BTreeMap<String, String> = form_decode(&calls[0].2).into_iter().collect();
    assert_eq!(form["client_reference_id"], reference);
    assert!(!calls[0].2.contains(&id), "the provider never sees the checkout id");
    let session_args = args_of(&sent, "update checkouts set provider_session");
    assert_eq!(session_args.first().map(String::as_str), Some("cs_test_1"), "{session_args:?}");
    assert!(sqls(&sent).iter().any(|s| s.starts_with("insert or ignore into provider_objects")));
}

#[test]
fn a_provider_checkout_is_refused_without_consent_and_outside_what_is_offered() {
    let (svc, sent, seen) = server(vec![], vec![]);
    let cases = [
        (json!({"provider": "stripe", "method": "card", "withdrawal_consent": false}), "consent_required"),
        (json!({"provider": "adyen", "method": "card"}), "bad_provider"),
        (json!({"provider": "stripe", "method": "paypal", "surface": "fields"}), "surface_unavailable"),
        (json!({"provider": "gocardless", "method": "sepa_debit", "vat_country": "US"}), "bad_method"),
        // the declared country of residence (the VAT evidence's) decides, not the provisional VAT country
        (json!({"provider": "gocardless", "method": "sepa_debit", "country": "US"}), "bad_method"),
        (json!({"provider": "stripe", "method": "amazon_pay"}), "bad_method"),
        (json!({"provider": "gocardless", "method": "card"}), "bad_method"),
        (json!({"provider": "stripe", "method": "card", "recurring": true, "months": 12}), "bad_months"),
    ];
    for (fields, code) in cases {
        let r = ready(svc.handle(checkout(fields.clone()), T0));
        let body = body_of(&r);
        assert_eq!((r.status, body["error"].as_str().unwrap_or("")), (400, code), "{fields}: {body}");
    }
    assert!(!sqls(&sent).iter().any(|s| s.starts_with("insert into checkouts")), "nothing stored");
    assert!(seen.lock().unwrap().is_empty(), "no provider asked");
}

#[test]
fn a_provider_that_does_not_answer_leaves_no_open_checkout() {
    let (svc, sent, _) = server(vec![], vec![("checkout/sessions", 503, json!({}))]);
    let r = ready(svc.handle(checkout(json!({"provider": "stripe", "method": "card", "surface": "page"})), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 502, "{body}");
    assert_eq!(body["error"], "provider_unavailable");
    assert!(sqls(&sent).iter().any(|s| s.starts_with("update checkouts set status = 'expired'")));
}

// ---- webhooks ----

fn completed() -> Value {
    json!({"id": "cs_a", "object": "checkout.session", "client_reference_id": REF,
           "metadata": {"provider_ref": REF}, "payment_intent": "pi_w1", "payment_status": "paid",
           "status": "complete", "amount_total": 5999,
           "customer_details": {"email": "payer@example.com"}})
}

#[test]
fn a_signed_stripe_event_approves_the_checkout_its_reference_names_once() {
    let pending = row("pending", "stripe", "card", false);
    let (svc, sent, _) = server(
        vec![
            ("where provider = ? and provider_ref", vec![pending.clone()]),
            ("select * from checkouts where id", vec![pending]),
        ],
        vec![],
    );
    let r = ready(svc.handle(stripe_hook("checkout.session.completed", completed()), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert_eq!(body["applied"], 1, "{body}");
    let seen_id = args_of(&sent, "insert or ignore into webhook_events");
    assert_eq!(seen_id.first().map(String::as_str), Some("stripe:evt_w1"), "{seen_id:?}");
    let all = sqls(&sent);
    assert!(all.iter().any(|s| s.starts_with("update checkouts set status = 'approved'")), "{all:#?}");
    assert!(all.iter().any(|s| s.starts_with("insert into payment_events")), "a prepaid sale is booked");
    let linked = args_of(&sent, "insert or ignore into provider_objects");
    assert!(linked.iter().any(|a| a == "cs_a" || a == "pi_w1"), "{linked:?}");
    let shown = format!("{all:?}{:?}", sent.lock().unwrap());
    assert!(!shown.contains("payer@example.com"), "nothing of the payer is stored");
}

/// A session that completed before the money is there (Stripe's `payment_status: unpaid`).
fn completed_unpaid() -> Value {
    let mut c = completed();
    c["payment_status"] = json!("unpaid");
    c
}

#[test]
fn a_debit_s_unpaid_session_is_approved_in_good_faith() {
    let pending = row("pending", "stripe", "sepa_debit", false);
    let (svc, sent, _) = server(
        vec![
            ("where provider = ? and provider_ref", vec![pending.clone()]),
            ("select * from checkouts where id", vec![pending]),
        ],
        vec![],
    );
    let r = ready(svc.handle(stripe_hook("checkout.session.completed", completed_unpaid()), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let all = sqls(&sent);
    assert!(all.iter().any(|s| s.starts_with("update checkouts set status = 'approved'")), "{all:#?}");
}

#[test]
fn a_voucher_s_unpaid_session_waits_for_the_money() {
    let pending = row("pending", "stripe", "multibanco", false);
    let (svc, sent, _) = server(
        vec![
            ("where provider = ? and provider_ref", vec![pending.clone()]),
            ("select * from checkouts where id", vec![pending]),
        ],
        vec![],
    );
    let r = ready(svc.handle(stripe_hook("checkout.session.completed", completed_unpaid()), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let all = sqls(&sent);
    assert!(!all.iter().any(|s| s.starts_with("update checkouts set status = 'approved'")), "a voucher is no payment: {all:#?}");
    let linked = args_of(&sent, "insert or ignore into provider_objects");
    assert!(linked.iter().any(|a| a == "cs_a" || a == "pi_w1"), "its objects still name the checkout: {linked:?}");
    let mut paid = completed();
    paid["payment_status"] = json!("paid");
    let mut hook = stripe_hook("checkout.session.async_payment_succeeded", paid);
    let body = String::from_utf8_lossy(&hook.body).replace("evt_w1", "evt_w2").into_bytes();
    hook.headers = vec![("Stripe-Signature".into(), stripe::sign("whsec_routes", T0, &body))];
    hook.body = body;
    let r = ready(svc.handle(hook, T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(sqls(&sent).iter().any(|s| s.starts_with("update checkouts set status = 'approved'")), "paid at the ATM");
}

#[test]
fn a_webhook_that_does_not_verify_records_nothing_and_gets_the_provider_s_status() {
    let (svc, sent, _) = server(vec![], vec![]);
    let mut bad = stripe_hook("checkout.session.completed", completed());
    bad.headers = vec![("Stripe-Signature".into(), stripe::sign("whsec_other", T0, &bad.body))];
    assert_eq!(ready(svc.handle(bad, T0)).status, 401);
    let body = serde_json::to_vec(&json!({"events": []})).unwrap();
    let gc = Request {
        headers: vec![("Webhook-Signature".into(), gocardless::sign("another", &body))],
        body,
        ..post("/v1/webhook/gocardless", "")
    };
    assert_eq!(ready(svc.handle(gc, T0)).status, 498);
    let unknown = post("/v1/webhook/adyen", "{}");
    assert_eq!(ready(svc.handle(unknown, T0)).status, 404);
    assert!(!sqls(&sent).iter().any(|s| s.contains("webhook_events")), "{:?}", sqls(&sent));
}

#[test]
fn an_event_seen_before_changes_nothing() {
    let pending = row("pending", "stripe", "card", false);
    let (svc, sent, _) = server(
        vec![
            ("insert or ignore into webhook_events", vec![]),
            ("where provider = ? and provider_ref", vec![pending]),
        ],
        vec![],
    );
    let r = ready(svc.handle(stripe_hook("checkout.session.completed", completed()), T0));
    let body = body_of(&r);
    assert_eq!((r.status, body["duplicates"].as_i64()), (200, Some(1)), "{body}");
    assert!(!sqls(&sent).iter().any(|s| s.starts_with("update checkouts set status")));
}

#[test]
fn a_dispute_finds_its_checkout_through_the_payment_intent_and_reverses_it_once() {
    let approved = row("approved", "stripe", "card", false);
    let dispute = json!({"id": "du_1", "object": "dispute", "amount": 5999, "charge": "ch_1",
                         "payment_intent": "pi_w1", "reason": "fraudulent"});
    let (svc, sent, _) = server(vec![("from provider_objects po join checkouts", vec![approved.clone()])], vec![]);
    let r = ready(svc.handle(stripe_hook("charge.dispute.created", dispute.clone()), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let reversal = args_of(&sent, "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref, action)");
    assert!(reversal.contains(&"chargeback".to_string()) && reversal.contains(&"du_1".to_string()), "{reversal:?}");
    assert!(sqls(&sent).iter().any(|s| s.starts_with("update checkouts set status = 'reversed'")));
    // the same dispute from another event (a read-back): counted before, nothing again
    let (svc, sent, _) = server(
        vec![
            ("from provider_objects po join checkouts", vec![approved]),
            ("and kind = ? and provider_ref = ?", vec![vec![("seen", json!(1))]]),
        ],
        vec![],
    );
    ready(svc.handle(stripe_hook("charge.dispute.created", dispute), T0));
    assert!(!sqls(&sent).iter().any(|s| s.starts_with("update checkouts set status = 'reversed'")));
}

#[test]
fn a_recurring_month_is_paid_once_per_invoice() {
    let approved = row("approved", "stripe", "card", true);
    let invoice = json!({"id": "in_1", "object": "invoice", "amount_paid": 599, "billing_reason": "subscription_cycle",
                         "parent": {"subscription_details": {"subscription": "sub_1", "metadata": {"provider_ref": REF}}}});
    let (svc, sent, _) = server(vec![("where provider = ? and provider_ref", vec![approved.clone()])], vec![]);
    let r = ready(svc.handle(stripe_hook("invoice.paid", invoice.clone()), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(sqls(&sent).iter().any(|s| s.starts_with("update checkouts set months = months + 1")));
    let paid = args_of(&sent, "insert into payment_events(at, checkout_id, kind, amount_cents, vat_country, provider_ref)");
    assert!(paid.contains(&"in_1".to_string()) && paid.contains(&"599".to_string()), "{paid:?}");
    let (svc, sent, _) = server(
        vec![
            ("where provider = ? and provider_ref", vec![approved]),
            ("kind = 'paid' and provider_ref", vec![vec![("seen", json!(1))]]),
        ],
        vec![],
    );
    ready(svc.handle(stripe_hook("invoice.paid", invoice), T0));
    assert!(!sqls(&sent).iter().any(|s| s.starts_with("update checkouts set months")), "counted before");
}

#[test]
fn a_failed_debit_leaves_an_open_checkout_open_and_reverses_an_approved_prepaid_one() {
    let failed = json!({"id": "pi_w1", "object": "payment_intent", "amount": 5999,
                        "metadata": {"provider_ref": REF},
                        "last_payment_error": {"code": "payment_method_provider_decline"}});
    let (svc, sent, _) = server(vec![("where provider = ? and provider_ref", vec![row("pending", "stripe", "sepa_debit", false)])], vec![]);
    ready(svc.handle(stripe_hook("payment_intent.payment_failed", failed.clone()), T0));
    let all = sqls(&sent);
    assert!(!all.iter().any(|s| s.starts_with("update checkouts set status")), "the payer may try again: {all:#?}");
    let (svc, sent, _) = server(vec![("where provider = ? and provider_ref", vec![row("approved", "stripe", "sepa_debit", false)])], vec![]);
    ready(svc.handle(stripe_hook("payment_intent.payment_failed", failed), T0));
    let reversal = args_of(&sent, "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref, action)");
    assert!(reversal.contains(&"sepa_return".to_string()), "{reversal:?}");
}

// ---- the checkout's own routes ----

#[test]
fn abandoning_expires_the_provider_session_and_then_the_checkout() {
    let pending = row("pending", "stripe", "card", false);
    let (svc, sent, seen) = server(
        vec![("select * from checkouts where id", vec![pending.clone()])],
        vec![("cs_a/expire", 200, json!({"id": "cs_a", "status": "expired"}))],
    );
    let r = ready(svc.handle(post("/v1/checkout/ck_routes/abandon", "{}"), T0));
    let body = body_of(&r);
    assert_eq!((r.status, body["status"].as_str()), (200, Some("expired")), "{body}");
    assert!(seen.lock().unwrap().iter().any(|(m, u, _)| m == "POST" && u.ends_with("/v1/checkout/sessions/cs_a/expire")));
    assert!(sqls(&sent).iter().any(|s| s.starts_with("update checkouts set status = 'expired'")));
    // paid in the meantime: the session cannot expire, the checkout waits for its webhook
    let (svc, sent, _) = server(
        vec![("select * from checkouts where id", vec![pending])],
        vec![
            ("cs_a/expire", 400, json!({"error": {"type": "invalid_request_error", "code": "checkout_session_not_expirable"}})),
            ("checkout/sessions/cs_a", 200, json!({"id": "cs_a", "status": "complete"})),
        ],
    );
    let r = ready(svc.handle(post("/v1/checkout/ck_routes/abandon", "{}"), T0));
    assert_eq!(body_of(&r)["status"], "pending");
    assert!(!sqls(&sent).iter().any(|s| s.starts_with("update checkouts set status = 'expired'")));
}

#[test]
fn a_surface_switch_makes_a_new_session_for_the_same_checkout() {
    let pending = row("pending", "stripe", "card", false);
    let (svc, sent, _) = server(
        vec![("select * from checkouts where id", vec![pending])],
        vec![
            ("cs_a/expire", 200, json!({"id": "cs_a", "status": "expired"})),
            ("checkout/sessions", 200, json!({"id": "cs_b", "url": "https://checkout.stripe.com/c/pay/cs_b"})),
        ],
    );
    let r = ready(svc.handle(post("/v1/checkout/ck_routes/surface", r#"{"kind": "page"}"#), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert_eq!(body["surface"]["kind"], "page");
    assert_eq!(body["surface"]["url"], "https://checkout.stripe.com/c/pay/cs_b");
    let session = args_of(&sent, "update checkouts set provider_session");
    assert_eq!(session.first().map(String::as_str), Some("cs_b"));
    let r = ready(svc.handle(post("/v1/checkout/ck_routes/surface", r#"{"kind": "iban"}"#), T0));
    assert_eq!((r.status, body_of(&r)["error"].as_str()), (409, Some("surface_unavailable")));
}

#[test]
fn cancelling_a_recurring_plan_needs_its_issue_key_and_ends_it_at_the_provider() {
    let (key, hash) = crate::payments::new_issue_key();
    let mut plan = row("approved", "gocardless", "sepa_debit", true);
    for (k, v) in plan.iter_mut() {
        if *k == "issue_key_hash" {
            *v = json!(hash.as_str());
        }
    }
    let (svc, sent, seen) = server(
        vec![
            ("select * from checkouts where id", vec![plan]),
            ("select object_id from provider_objects", vec![vec![("object_id", json!("SB1"))]]),
        ],
        vec![("subscriptions/SB1/actions/cancel", 200, json!({"subscriptions": {"id": "SB1", "status": "cancelled"}}))],
    );
    let cancel = |body: Value| ready(svc.handle(post("/v1/checkout/ck_routes/cancel", &body.to_string()), T0));
    assert_eq!(cancel(json!({})).status, 400);
    assert_eq!(cancel(json!({"issue_key": "AAAA"})).status, 403);
    assert!(seen.lock().unwrap().is_empty(), "nothing cancelled without the key");
    let r = cancel(json!({"issue_key": key}));
    let body = body_of(&r);
    assert_eq!((r.status, body["recurring"].as_bool()), (200, Some(false)), "{body}");
    assert!(seen.lock().unwrap().iter().any(|(_, u, _)| u.ends_with("/subscriptions/SB1/actions/cancel")));
    assert!(sqls(&sent).iter().any(|s| s.starts_with("update checkouts set recurring_ended")));
}

#[test]
fn the_return_pages_name_no_checkout() {
    let (svc, _, _) = server(vec![], vec![]);
    let r = ready(svc.handle(get("/return/ok", ""), T0));
    let html = String::from_utf8_lossy(&r.body).into_owned();
    assert_eq!(r.status, 200);
    assert!(html.contains("Payment received") && !html.contains("ck_"), "{html}");
    assert_eq!(ready(svc.handle(get("/return/other", ""), T0)).status, 404);
}

#[test]
fn the_hourly_reconcile_finds_a_payment_whose_webhook_was_lost() {
    let pending = row("pending", "stripe", "card", false);
    let (svc, sent, seen) = server(
        vec![
            ("where status = 'pending' and provider is not null and provider_session", vec![pending.clone()]),
            ("where provider = ? and provider_ref", vec![pending.clone()]),
            ("select * from checkouts where id", vec![pending]),
        ],
        vec![("checkout/sessions/cs_a", 200, json!({"id": "cs_a", "object": "checkout.session", "status": "complete",
                                                     "payment_status": "paid", "client_reference_id": REF, "amount_total": 5999}))],
    );
    ready(svc.tick(T0));
    assert!(seen.lock().unwrap().iter().any(|(m, u, _)| m == "GET" && u.ends_with("/v1/checkout/sessions/cs_a")));
    let all = sqls(&sent);
    assert!(all.iter().any(|s| s.starts_with("update checkouts set status = 'approved'")), "{all:#?}");
    let before = seen.lock().unwrap().len();
    ready(svc.tick(T0 + 60));
    assert_eq!(seen.lock().unwrap().len(), before, "at most once an hour");
}

// ---- the payer's own currency ----

/// The decided ladder frozen into zloty and francs, as `azctl prices apply --currencies PLN,CHF`
/// signs it (1TB a year: 59.99 EUR, 261.99 PLN, 55.90 CHF).
fn frozen_ladder() -> azlin_proto::prices::Ladder {
    let conv = azul_pay_methods::currency::CurrencyConverter::default();
    azlin_proto::prices::freeze_currencies(&decided(1, 0), &conv, &["PLN".to_string(), "CHF".to_string()])
        .expect("frozen")
}

fn page_session(id: &str) -> Value {
    json!({"id": id, "object": "checkout.session", "status": "open",
           "url": format!("https://checkout.stripe.com/c/pay/{id}"), "expires_at": T0 + 3600})
}

#[test]
fn a_polish_payer_s_options_are_priced_in_zloty_unless_they_ask_for_euros() {
    let (svc, _, _) = server_with(frozen_ladder(), vec![], vec![]);
    let r = ready(svc.handle(get("/v1/checkout/options", "tier=1TB&months=12&country=PL"), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert_eq!(body["price"]["currency"], "PLN", "{body}");
    assert_eq!(body["price"]["amount_cents"], 26_199);
    let stripe = &body["offers"][0];
    assert_eq!(stripe["methods"][0]["method"], "blik", "{body}");
    assert_eq!(stripe["methods"][0]["currency"], "PLN");
    assert_eq!(stripe["methods"][0]["amount_cents"], 26_199);
    let r = ready(svc.handle(get("/v1/checkout/options", "tier=1TB&months=12&country=PL&currency=EUR"), T0));
    let body = body_of(&r);
    assert_eq!(body["price"]["currency"], "EUR", "{body}");
    assert_eq!(body["price"]["amount_cents"], 5999);
    // a currency the ladder has no row in is the euro price
    let r = ready(svc.handle(get("/v1/checkout/options", "tier=1TB&months=12&country=SE"), T0));
    assert_eq!(body_of(&r)["price"]["currency"], "EUR");
}

#[test]
fn a_checkout_in_zloty_is_stored_and_charged_in_zloty() {
    let (svc, sent, seen) = server_with(frozen_ladder(), vec![], vec![("checkout/sessions", 200, page_session("cs_test_pl"))]);
    let fields = json!({"provider": "stripe", "method": "blik", "surface": "page", "country": "PL", "vat_country": "PL"});
    let r = ready(svc.handle(checkout(fields), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    assert_eq!(body["currency"], "PLN", "{body}");
    assert_eq!(body["amount_cents"], 26_199);
    let stored = args_of(&sent, "insert into checkouts");
    assert!(stored.iter().any(|a| a == "PLN") && stored.iter().any(|a| a == "26199"), "{stored:?}");
    let calls = seen.lock().unwrap().clone();
    let form: std::collections::BTreeMap<String, String> = form_decode(&calls[0].2).into_iter().collect();
    assert_eq!(form["line_items[0][price_data][currency]"], "pln");
    assert_eq!(form["line_items[0][price_data][unit_amount]"], "26199");
    assert!(!form.contains_key("adaptive_pricing[enabled]"), "nothing to convert: {form:?}");
}

#[test]
fn a_renewal_keeps_its_zloty_wherever_the_payer_is_now_and_euro_only_methods_are_refused() {
    let (key, hash) = crate::payments::new_issue_key();
    let earlier: Row = vec![
        ("id", json!("ck_pl")),
        ("tier", json!("1TB")),
        ("status", json!("approved")),
        ("ladder_version", json!(1)),
        ("currency", json!("PLN")),
        ("issue_key_hash", json!(hash)),
        ("renewed_by", Value::Null),
    ];
    let more = vec![("renewed_by from checkouts where id", vec![earlier])];
    let (svc, _, seen) = server_with(frozen_ladder(), more, vec![("checkout/sessions", 200, page_session("cs_test_renew"))]);
    let renews = json!({"checkout_id": "ck_pl", "issue_key": key});
    let euro_only = json!({"provider": "gocardless", "method": "sepa_debit", "renews": renews});
    let r = ready(svc.handle(checkout(euro_only), T0));
    let body = body_of(&r);
    assert_eq!((r.status, body["error"].as_str()), (400, Some("bad_method")), "{body}");
    assert!(seen.lock().unwrap().is_empty(), "no provider asked");
    let card = json!({"provider": "stripe", "method": "card", "surface": "page", "renews": renews});
    let r = ready(svc.handle(checkout(card), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    assert_eq!((body["currency"].as_str(), body["amount_cents"].as_i64()), (Some("PLN"), Some(26_199)), "{body}");
}

#[test]
fn the_tiers_answer_in_the_payer_s_currency_from_the_frozen_rows() {
    let (svc, _, _) = server_with(frozen_ladder(), vec![], vec![]);
    let tier = |query: &str| {
        let r = ready(svc.handle(get("/v1/tiers", query), T0));
        let body = body_of(&r);
        assert_eq!(r.status, 200, "{query}: {body}");
        let one = body["tiers"]
            .as_array()
            .and_then(|a| a.iter().find(|t| t["id"] == "1TB").cloned())
            .expect("1TB");
        (one["currency"].as_str().unwrap_or("").to_string(), one["price_cents_month"].as_i64(), one["price_cents_year"].as_i64())
    };
    assert_eq!(tier("country=PL"), ("PLN".to_string(), Some(2599), Some(26_199)));
    assert_eq!(tier("country=CH"), ("CHF".to_string(), Some(560), Some(5590)));
    assert_eq!(tier("country=DE"), ("EUR".to_string(), Some(599), Some(5999)));
    assert_eq!(tier("country=PL&currency=EUR"), ("EUR".to_string(), Some(599), Some(5999)));
    assert_eq!(tier("country=SE"), ("EUR".to_string(), Some(599), Some(5999)), "no krona row: the euro price");
    assert_eq!(tier(""), ("EUR".to_string(), Some(599), Some(5999)), "no country: the ladder's own");
    // the options price the same row
    let r = ready(svc.handle(get("/v1/checkout/options", "tier=1TB&months=12&country=CH"), T0));
    assert_eq!(body_of(&r)["price"]["amount_cents"], 5590);
}

#[test]
fn a_sanctioned_country_is_refused_on_the_tiers_and_the_options_not_only_at_the_checkout() {
    let (svc, _, _) = server_with(frozen_ladder(), vec![], vec![]);
    for c in ["RU", "BY", "KP"] {
        let r = ready(svc.handle(get("/v1/tiers", &format!("country={c}")), T0));
        let body = body_of(&r);
        assert_eq!((r.status, body["error"].as_str()), (403, Some("blocked_country")), "{c}: {body}");
        assert!(body["message"].as_str().is_some_and(|m| m.contains(c)), "{body}");
        let r = ready(svc.handle(get("/v1/checkout/options", &format!("tier=1TB&country={c}")), T0));
        let body = body_of(&r);
        assert_eq!((r.status, body["error"].as_str()), (403, Some("blocked_country")), "{c}: {body}");
    }
}

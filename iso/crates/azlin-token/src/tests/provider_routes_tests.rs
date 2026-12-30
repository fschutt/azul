//! The checkout routes of the provider adapters: the offers, a checkout's provider session under
//! a fresh reference, its surface switch and abandon, the end of a recurring plan, the providers'
//! webhooks applied once each (approve, a month paid, a failed debit, a chargeback found through
//! its PaymentIntent), and the hourly reconcile that finds a lost webhook's payment.

use std::sync::{Arc, Mutex};

use azlin_proto::acme::{AcmeHttp, BoxFut, HttpRequest, Reply};
use azlin_proto::payment_events::Late;
use serde_json::{json, Value};

use crate::drives::pending_tests::body_of;
use crate::price_tests::{at_most, decided, priced, priced_answers, shown, T0};
use crate::providers::{form_decode, gocardless, stripe, Mode, Providers, Secrets};
use crate::tax_settings::Trust;
use crate::tests::{post, ready, scripted, Row, Scripted};
use crate::{Request, Service};
use azlin_contract::{
    AbandonAnswer, AbandonWire, CheckoutAnswer, CheckoutRefusal, CheckoutStatusWire, TiersAnswer,
};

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
            login: None,
            trans_key: None,
            timeout_secs: None,
            page_hosts: Vec::new(),
            jws_key: None,
            jws_kid: None,
            notify_key: None,
            notify_fingerprint: None,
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
            login: None,
            trans_key: None,
            timeout_secs: None,
            page_hosts: Vec::new(),
            jws_key: None,
            jws_kid: None,
            notify_key: None,
            notify_fingerprint: None,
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

/// An order of 1 TB for a year, whose buyer read the EUR 59.99 of price list 1; `fields` replace what they name.
fn checkout(fields: Value) -> Request {
    let (_, public) = azlin_proto::claim::generate();
    let mut body = json!({"tier": "1TB", "months": 12, "claim_key": azlin_proto::b64(&public),
                          "shown": shown(1, 5999, "EUR"),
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
                .map(|a| {
                    a["value"]
                        .as_str()
                        .map(String::from)
                        .unwrap_or_else(|| a["value"].to_string())
                })
                .collect()
        })
        .unwrap_or_default()
}

fn stripe_hook(kind: &str, object: Value) -> Request {
    let body = serde_json::to_vec(
        &json!({"id": "evt_w1", "object": "event", "created": T0 - 5,
                                          "type": kind, "data": {"object": object}}),
    )
    .unwrap();
    Request {
        headers: vec![(
            "Stripe-Signature".into(),
            stripe::sign("whsec_routes", T0, &body),
        )],
        body,
        ..post("/v1/webhook/stripe", "")
    }
}

// ---- the offers ----

#[test]
fn the_options_are_404_without_providers_and_list_each_provider_s_methods_with_the_price() {
    let (bare, _) = scripted(vec![]);
    let r = ready(bare.handle(get("/v1/checkout/options", "tier=1TB"), T0));
    assert_eq!(
        r.status, 404,
        "an older server: the apps pay on the v1 page"
    );
    let (svc, _, _) = server(vec![], vec![]);
    let r = ready(svc.handle(
        get(
            "/v1/checkout/options",
            "tier=1TB&months=12&country=DE&currency=EUR",
        ),
        T0,
    ));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    let offers = body["offers"].as_array().cloned().unwrap_or_default();
    let ids: Vec<&str> = offers
        .iter()
        .filter_map(|o| o["provider"].as_str())
        .collect();
    assert_eq!(ids, ["stripe", "gocardless"], "{body}");
    assert_eq!(
        offers[1]["default"], true,
        "SEPA Direct Debit is the default: {body}"
    );
    assert_eq!(offers[0]["default"], false);
    assert_eq!(offers[0]["fields_page"], format!("{BASE}/fields/stripe/v1"));
    assert_eq!(offers[0]["return"]["success"], format!("{BASE}/return/ok"));
    let methods: Vec<&str> = offers[0]["methods"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["method"].as_str())
        .collect();
    assert_eq!(
        methods[..3],
        ["paypal", "sepa_debit", "card"],
        "Germany's own order, from the registry"
    );
    assert_eq!(
        offers[0]["methods"][0]["surfaces"],
        json!(["browser"]),
        "PayPal never in a webview"
    );
    let order: Vec<(String, String)> = body["order"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|o| {
            (
                o["method"].as_str().unwrap_or("").to_string(),
                o["provider"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    let first: Vec<(&str, &str)> = order
        .iter()
        .take(3)
        .map(|(m, p)| (m.as_str(), p.as_str()))
        .collect();
    assert_eq!(
        first,
        [
            ("paypal", "stripe"),
            ("sepa_debit", "stripe"),
            ("card", "stripe")
        ],
        "{body}"
    );
    assert!(
        !order.iter().any(|(m, _)| m == "amazon_pay"),
        "not on Germany's list: {body}"
    );
    assert_eq!(offers[1]["methods"][0]["settles"], "days");
    assert_eq!(body["price"]["amount_cents"], 5999, "{body}");
    assert_eq!(body["price"]["vat_rate_permille"], 190);
    assert!(body["legal"]["withdrawal_consent"].is_string());
    let r = ready(svc.handle(
        get(
            "/v1/checkout/options",
            "tier=1TB&country=US&surfaces=browser",
        ),
        T0,
    ));
    let body = body_of(&r);
    let offers = body["offers"].as_array().cloned().unwrap_or_default();
    assert_eq!(offers.len(), 1, "no SEPA outside its countries: {body}");
    assert_eq!(
        offers[0]["methods"][0]["surfaces"],
        json!(["browser"]),
        "{body}"
    );
}

// ---- a checkout through a provider ----

#[test]
fn a_provider_checkout_gets_a_fresh_reference_and_its_session_never_names_the_checkout() {
    let session = json!({"id": "cs_test_1", "object": "checkout.session", "status": "open",
                         "client_secret": "cs_test_1_secret_x", "expires_at": T0 + 3600});
    let (svc, sent, seen) = server(vec![], vec![("checkout/sessions", 200, session)]);
    let r = ready(svc.handle(
        checkout(json!({"provider": "stripe", "method": "card", "surface": "fields"})),
        T0,
    ));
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
    let reference = stored
        .iter()
        .find(|a| a.starts_with("pr_"))
        .cloned()
        .expect("a provider reference");
    let calls = seen.lock().unwrap().clone();
    assert_eq!(calls.len(), 1, "{calls:?}");
    let form: std::collections::BTreeMap<String, String> =
        form_decode(&calls[0].2).into_iter().collect();
    assert_eq!(form["client_reference_id"], reference);
    assert!(
        !calls[0].2.contains(&id),
        "the provider never sees the checkout id"
    );
    let session_args = args_of(&sent, "update checkouts set provider_session");
    assert_eq!(
        session_args.first().map(String::as_str),
        Some("cs_test_1"),
        "{session_args:?}"
    );
    assert!(sqls(&sent)
        .iter()
        .any(|s| s.starts_with("insert or ignore into provider_objects")));
}

#[test]
fn a_provider_checkout_is_refused_without_consent_and_outside_what_is_offered() {
    let (svc, sent, seen) = server(vec![], vec![]);
    let cases = [
        (
            json!({"provider": "stripe", "method": "card", "withdrawal_consent": false}),
            "consent_required",
        ),
        (
            json!({"provider": "adyen", "method": "card"}),
            "bad_provider",
        ),
        (
            json!({"provider": "stripe", "method": "paypal", "surface": "fields"}),
            "surface_unavailable",
        ),
        (
            json!({"provider": "gocardless", "method": "sepa_debit", "vat_country": "US"}),
            "bad_method",
        ),
        // the declared country of residence (the VAT evidence's) decides, not the provisional VAT country
        (
            json!({"provider": "gocardless", "method": "sepa_debit", "country": "US"}),
            "bad_method",
        ),
        (
            json!({"provider": "stripe", "method": "amazon_pay"}),
            "bad_method",
        ),
        (
            json!({"provider": "gocardless", "method": "card"}),
            "bad_method",
        ),
        (
            json!({"provider": "stripe", "method": "card", "recurring": true, "months": 12}),
            "bad_months",
        ),
    ];
    for (fields, code) in cases {
        let r = ready(svc.handle(checkout(fields.clone()), T0));
        let body = body_of(&r);
        assert_eq!(
            (r.status, body["error"].as_str().unwrap_or("")),
            (400, code),
            "{fields}: {body}"
        );
    }
    assert!(
        !sqls(&sent)
            .iter()
            .any(|s| s.starts_with("insert into checkouts")),
        "nothing stored"
    );
    assert!(seen.lock().unwrap().is_empty(), "no provider asked");
}

#[test]
fn a_provider_that_does_not_answer_leaves_no_open_checkout() {
    let (svc, sent, _) = server(vec![], vec![("checkout/sessions", 503, json!({}))]);
    let r = ready(svc.handle(
        checkout(json!({"provider": "stripe", "method": "card", "surface": "page"})),
        T0,
    ));
    let body = body_of(&r);
    assert_eq!(r.status, 502, "{body}");
    assert_eq!(body["error"], "provider_unavailable");
    assert!(sqls(&sent)
        .iter()
        .any(|s| s.starts_with("update checkouts set status = 'expired'")));
}

// ---- webhooks ----

fn completed() -> Value {
    json!({"id": "cs_a", "object": "checkout.session", "client_reference_id": REF,
           "metadata": {"provider_ref": REF}, "payment_intent": "pi_w1", "payment_status": "paid",
           "status": "complete", "amount_total": 5999,
           "customer_details": {"email": "payer@example.com"}})
}

/// TESTREVIEW27 (money): a session the provider says was paid with less than the checkout asks,
/// or in another currency, approves nothing - no approval, no sale booked, the shortfall on
/// record. Before, the provider's amount was never compared, and an underpaid session approved
/// the whole sale. The full amount still approves (the control).
#[test]
fn a_session_paid_with_less_or_in_another_currency_approves_nothing() {
    let pending = row("pending", "stripe", "card", false);
    let run = |session: Value| {
        let (svc, sent, _) = server(
            vec![
                ("where provider = ? and provider_ref", vec![pending.clone()]),
                ("select * from checkouts where id", vec![pending.clone()]),
            ],
            vec![],
        );
        let r = ready(svc.handle(stripe_hook("checkout.session.completed", session), T0));
        assert_eq!(r.status, 200, "{}", body_of(&r));
        sent
    };
    let approved = |sent: &Arc<Mutex<Vec<Value>>>| {
        sqls(sent)
            .iter()
            .any(|s| s.starts_with("update checkouts set status = 'approved'"))
    };
    let mut short = completed();
    short["amount_total"] = json!(599);
    let mut other = completed();
    other["currency"] = json!("usd");
    for (what, session) in [("a tenth of the price", short), ("dollars", other)] {
        let sent = run(session);
        assert!(!approved(&sent), "{what}: approved: {:#?}", sqls(&sent));
        assert!(
            !sqls(&sent).iter().any(|s| s.contains("'paid'")),
            "{what}: a sale was booked"
        );
        let kept = args_of(
            &sent,
            "insert into payment_events(at, checkout_id, kind, amount_cents, reason)",
        );
        assert!(
            kept.iter().any(|a| a == "declined") && kept.iter().any(|a| a.contains("charged")),
            "{what}: the shortfall is on record: {kept:?}"
        );
    }
    let sent = run(completed());
    assert!(approved(&sent), "the full amount approves");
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
    let r = ready(svc.handle(
        stripe_hook("checkout.session.completed", completed_unpaid()),
        T0,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let all = sqls(&sent);
    assert!(
        all.iter()
            .any(|s| s.starts_with("update checkouts set status = 'approved'")),
        "{all:#?}"
    );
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
    let r = ready(svc.handle(
        stripe_hook("checkout.session.completed", completed_unpaid()),
        T0,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let all = sqls(&sent);
    assert!(
        !all.iter()
            .any(|s| s.starts_with("update checkouts set status = 'approved'")),
        "a voucher is no payment: {all:#?}"
    );
    let linked = args_of(&sent, "insert or ignore into provider_objects");
    assert!(
        linked.iter().any(|a| a == "cs_a" || a == "pi_w1"),
        "its objects still name the checkout: {linked:?}"
    );
    let mut paid = completed();
    paid["payment_status"] = json!("paid");
    let mut hook = stripe_hook("checkout.session.async_payment_succeeded", paid);
    let body = String::from_utf8_lossy(&hook.body)
        .replace("evt_w1", "evt_w2")
        .into_bytes();
    hook.headers = vec![(
        "Stripe-Signature".into(),
        stripe::sign("whsec_routes", T0, &body),
    )];
    hook.body = body;
    let r = ready(svc.handle(hook, T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(
        sqls(&sent)
            .iter()
            .any(|s| s.starts_with("update checkouts set status = 'approved'")),
        "paid at the ATM"
    );
}

#[test]
fn a_webhook_that_does_not_verify_records_nothing_and_gets_the_provider_s_status() {
    let (svc, sent, _) = server(vec![], vec![]);
    let mut bad = stripe_hook("checkout.session.completed", completed());
    bad.headers = vec![(
        "Stripe-Signature".into(),
        stripe::sign("whsec_other", T0, &bad.body),
    )];
    assert_eq!(ready(svc.handle(bad, T0)).status, 401);
    let body = serde_json::to_vec(&json!({"events": []})).unwrap();
    let gc = Request {
        headers: vec![(
            "Webhook-Signature".into(),
            gocardless::sign("another", &body),
        )],
        body,
        ..post("/v1/webhook/gocardless", "")
    };
    assert_eq!(ready(svc.handle(gc, T0)).status, 498);
    let unknown = post("/v1/webhook/adyen", "{}");
    assert_eq!(ready(svc.handle(unknown, T0)).status, 404);
    assert!(
        !sqls(&sent).iter().any(|s| s.contains("webhook_events")),
        "{:?}",
        sqls(&sent)
    );
}

/// Stripe promises no order between events: a dispute may arrive before the completion of the
/// checkout it disputes, when nothing links its PaymentIntent to the checkout yet. The dispute
/// finds the checkout through the PaymentIntent's own record (its metadata names our reference)
/// and reverses it while it is pending; the completion that comes after approves nothing and
/// books no sale (CHAOS27: out-of-order webhooks).
#[test]
fn a_dispute_that_arrives_before_its_checkout_completed_keeps_the_checkout_from_approval() {
    let pending = row("pending", "stripe", "card", false);
    let dispute = json!({"id": "du_1", "object": "dispute", "amount": 5999, "charge": "ch_1",
                         "payment_intent": "pi_w1", "reason": "fraudulent"});
    let intent = json!({"id": "pi_w1", "object": "payment_intent", "amount": 5999,
                        "status": "succeeded", "metadata": {"provider_ref": REF}});
    let (svc, sent, seen) = server(
        vec![("where provider = ? and provider_ref", vec![pending])],
        vec![("payment_intents/pi_w1", 200, intent)],
    );
    let r = ready(svc.handle(stripe_hook("charge.dispute.created", dispute), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .any(|(_, url, _)| url.contains("payment_intents/pi_w1")),
        "the PaymentIntent's record is read"
    );
    let reversal = args_of(
        &sent,
        "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref, action)",
    );
    assert!(
        reversal.contains(&"chargeback".to_string()),
        "the dispute counts: {reversal:?}"
    );
    assert!(
        sqls(&sent)
            .iter()
            .any(|s| s.starts_with("update checkouts set status = 'reversed'")),
        "{:#?}",
        sqls(&sent)
    );
    // the completion, later: the checkout reads reversed now
    let reversed = row("reversed", "stripe", "card", false);
    let (svc, sent, _) = server(
        vec![
            (
                "where provider = ? and provider_ref",
                vec![reversed.clone()],
            ),
            ("select * from checkouts where id", vec![reversed]),
        ],
        vec![],
    );
    let r = ready(svc.handle(stripe_hook("checkout.session.completed", completed()), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let all = sqls(&sent);
    assert!(
        !all.iter()
            .any(|s| s.starts_with("update checkouts set status = 'approved'")),
        "a disputed checkout is approved: {all:#?}"
    );
    // its sale is booked only as a late one, which its reversal takes back (4c1ab864)
    assert!(
        !all.iter()
            .any(|s| s.contains("'paid'") && !s.contains("status = 'reversed'")),
        "a disputed checkout books a sale: {all:#?}"
    );
}

#[test]
fn a_failed_debit_leaves_an_open_checkout_open_and_reverses_an_approved_prepaid_one() {
    let failed = json!({"id": "pi_w1", "object": "payment_intent", "amount": 5999,
                        "metadata": {"provider_ref": REF},
                        "last_payment_error": {"code": "payment_method_provider_decline"}});
    let (svc, sent, _) = server(
        vec![(
            "where provider = ? and provider_ref",
            vec![row("pending", "stripe", "sepa_debit", false)],
        )],
        vec![],
    );
    ready(svc.handle(
        stripe_hook("payment_intent.payment_failed", failed.clone()),
        T0,
    ));
    let all = sqls(&sent);
    assert!(
        !all.iter()
            .any(|s| s.starts_with("update checkouts set status")),
        "the payer may try again: {all:#?}"
    );
    // MONEY2-1: a debit comes back only when the provider's own read of the failed payment says
    // it did not succeed (here: it needs a new payment method)
    let (svc, sent, _) = server(
        vec![(
            "where provider = ? and provider_ref",
            vec![row("approved", "stripe", "sepa_debit", false)],
        )],
        pi_state("requires_payment_method"),
    );
    ready(svc.handle(stripe_hook("payment_intent.payment_failed", failed), T0));
    let reversal = args_of(
        &sent,
        "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref, action)",
    );
    assert!(
        reversal.contains(&"sepa_return".to_string()),
        "{reversal:?}"
    );
}

#[test]
fn a_declined_card_keeps_its_reason_on_the_open_checkout_in_words_every_provider_shares() {
    let failed = json!({"id": "pi_w1", "object": "payment_intent", "amount": 5999,
                        "metadata": {"provider_ref": REF},
                        "last_payment_error": {"code": "card_declined", "decline_code": "insufficient_funds",
                                               "message": "Your card has insufficient funds."}});
    let (svc, sent, _) = server(
        vec![(
            "where provider = ? and provider_ref",
            vec![row("pending", "stripe", "card", false)],
        )],
        vec![],
    );
    let r = ready(svc.handle(stripe_hook("payment_intent.payment_failed", failed), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let kept = args_of(&sent, "update checkouts set decline_reason");
    assert_eq!(
        kept[..3],
        [
            "insufficient_funds",
            "insufficient_funds",
            "Your card has insufficient funds."
        ],
        "{kept:?}"
    );
    let event = args_of(
        &sent,
        "insert into payment_events(at, checkout_id, kind, amount_cents, reason, provider_ref)",
    );
    assert!(event.contains(&"declined".to_string()), "{event:?}");
    assert!(
        event.iter().any(|a| a.starts_with("insufficient_funds")
            && a.contains("Your card has insufficient funds.")),
        "{event:?}"
    );
    assert!(
        event.contains(&"evt_w1".to_string()),
        "once per attempt, the provider's event about it: {event:?}"
    );
}

#[test]
fn every_provider_s_decline_codes_map_to_the_shared_words() {
    use crate::providers::Decline;
    for (code, d) in [
        ("insufficient_funds", Decline::InsufficientFunds),
        ("AM04", Decline::InsufficientFunds),
        ("302", Decline::InsufficientFunds),
        ("expired_card", Decline::ExpiredCard),
        ("309", Decline::ExpiredCard),
        ("incorrect_cvc", Decline::IncorrectDetails),
        ("315", Decline::IncorrectDetails),
        ("authentication_required", Decline::AuthenticationFailed),
        (
            "payment_intent_authentication_failure",
            Decline::AuthenticationFailed,
        ),
        ("341", Decline::AuthenticationFailed),
        ("stolen_card", Decline::Suspected),
        ("317", Decline::Suspected),
        ("card_velocity_exceeded", Decline::LimitExceeded),
        ("processing_error", Decline::TryAgain),
        ("bank_account_closed", Decline::AccountClosed),
        ("AC04", Decline::AccountClosed),
        ("MS02", Decline::BankRefused),
        ("refer_to_payer", Decline::BankRefused),
        ("331", Decline::Cancelled),
        ("generic_decline", Decline::CardDeclined),
        ("something_new", Decline::Other),
    ] {
        assert_eq!(Decline::of(code), d, "{code}");
    }
}

#[test]
fn the_poll_says_why_the_last_attempt_failed_while_the_checkout_is_open() {
    let mut open = row("pending", "stripe", "card", false);
    open.extend([
        ("decline_reason", json!("insufficient_funds")),
        ("decline_code", json!("insufficient_funds")),
        ("decline_text", json!("Your card has insufficient funds.")),
        ("created_at", json!(T0)),
        ("method", json!("card")),
        ("recurring_ended", Value::Null),
    ]);
    let (svc, _, _) = server(vec![("from checkouts where id = ?", vec![open])], vec![]);
    let r = ready(svc.handle(get("/v1/checkout/ck_routes", ""), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert_eq!(
        body["decline"],
        json!({"reason": "insufficient_funds", "code": "insufficient_funds",
                                        "text": "Your card has insufficient funds."}),
        "{body}"
    );
}

// ---- the checkout's own routes ----

#[test]
fn abandoning_expires_the_provider_session_and_then_the_checkout() {
    let pending = row("pending", "stripe", "card", false);
    let (svc, sent, seen) = server(
        vec![("select * from checkouts where id", vec![pending.clone()])],
        vec![(
            "cs_a/expire",
            200,
            json!({"id": "cs_a", "status": "expired"}),
        )],
    );
    let r = ready(svc.handle(post("/v1/checkout/ck_routes/abandon", "{}"), T0));
    let body = body_of(&r);
    assert_eq!(
        (r.status, body["status"].as_str()),
        (200, Some("expired")),
        "{body}"
    );
    assert!(seen
        .lock()
        .unwrap()
        .iter()
        .any(|(m, u, _)| m == "POST" && u.ends_with("/v1/checkout/sessions/cs_a/expire")));
    assert!(sqls(&sent)
        .iter()
        .any(|s| s.starts_with("update checkouts set status = 'expired'")));
    // paid in the meantime: the session cannot expire, the checkout waits for its webhook
    let (svc, sent, _) = server(
        vec![("select * from checkouts where id", vec![pending])],
        vec![
            (
                "cs_a/expire",
                400,
                json!({"error": {"type": "invalid_request_error", "code": "checkout_session_not_expirable"}}),
            ),
            (
                "checkout/sessions/cs_a",
                200,
                json!({"id": "cs_a", "status": "complete"}),
            ),
        ],
    );
    let r = ready(svc.handle(post("/v1/checkout/ck_routes/abandon", "{}"), T0));
    // refused, not answered "pending": an app that read a 200 as abandoned would throw away the
    // key the paid drive is sealed to
    let body = body_of(&r);
    assert_eq!(
        (r.status, body["error"].as_str()),
        (409, Some("checkout_paid")),
        "{body}"
    );
    let refused: CheckoutRefusal = serde_json::from_value(body).expect("the contract's refusal");
    assert_eq!(refused, CheckoutRefusal::CheckoutPaid);
    assert!(!sqls(&sent)
        .iter()
        .any(|s| s.starts_with("update checkouts set status = 'expired'")));
}

#[test]
fn an_abandon_answers_what_the_contract_says_for_every_status() {
    let answered = |status: &str| {
        let (svc, sent, seen) = server(
            vec![(
                "select * from checkouts where id",
                vec![row(status, "stripe", "card", false)],
            )],
            vec![],
        );
        let r = ready(svc.handle(post("/v1/checkout/ck_routes/abandon", "{}"), T0));
        assert!(
            seen.lock().unwrap().is_empty(),
            "{status}: no provider asked"
        );
        assert!(
            !sqls(&sent)
                .iter()
                .any(|s| s.starts_with("update checkouts")),
            "{status}"
        );
        r
    };
    let paid = answered("approved");
    assert_eq!(
        (paid.status, body_of(&paid)["error"].as_str()),
        (409, Some("checkout_paid"))
    );
    for (status, answer) in [
        ("expired", AbandonAnswer::Expired),
        ("declined", AbandonAnswer::Declined),
        ("reversed", AbandonAnswer::Reversed),
        ("awaiting_cash", AbandonAnswer::StillPending),
    ] {
        let r = answered(status);
        assert_eq!(r.status, 200, "{status}");
        let wire: AbandonWire = serde_json::from_value(body_of(&r)).expect("the contract's answer");
        assert_eq!(wire.answer, answer, "{status}");
        assert_eq!(wire.checkout_id.as_str(), "ck_routes");
    }
}

#[test]
fn a_poll_runs_none_of_the_periodic_work_and_asks_no_provider() {
    // everything the hourly reconcile would find, and a delayed dev approval of another
    // checkout: a poll of this one touches none of it
    let pending = row("pending", "stripe", "card", false);
    let (svc, sent, seen) = server(
        vec![
            (
                "where status = 'pending' and provider in",
                vec![pending.clone()],
            ),
            ("where provider = ? and provider_ref", vec![pending.clone()]),
            ("from checkouts where id = ?", vec![pending]),
        ],
        vec![(
            "checkout/sessions/cs_a",
            200,
            json!({"id": "cs_a", "object": "checkout.session", "status": "complete",
                                                     "payment_status": "paid", "client_reference_id": REF, "amount_total": 5999}),
        )],
    );
    svc.state
        .lock()
        .unwrap()
        .pending_approvals
        .insert("ck_other".into(), T0 - 1);
    sent.lock().unwrap().clear();
    let r = ready(svc.handle(get("/v1/checkout/ck_routes", ""), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    let answer: CheckoutAnswer = serde_json::from_value(body).expect("the contract's answer");
    assert!(matches!(answer.status, CheckoutStatusWire::Pending { .. }));
    assert!(
        seen.lock().unwrap().is_empty(),
        "no provider asked: {:?}",
        seen.lock().unwrap()
    );
    let stmts = sent.lock().unwrap().clone();
    assert!(!stmts.is_empty());
    for stmt in &stmts {
        let names_it = stmt["args"]
            .as_array()
            .is_some_and(|args| args.iter().any(|a| a["value"] == "ck_routes"));
        assert!(
            names_it,
            "a statement outside the checkout's own rows: {stmt}"
        );
    }
    assert!(
        svc.state
            .lock()
            .unwrap()
            .pending_approvals
            .contains_key("ck_other"),
        "another checkout's delayed approval is the scheduler's"
    );
}

#[test]
fn the_tiers_read_as_the_contract_s_and_a_yearly_only_tier_names_its_periods() {
    let mut ladder = decided(1, 0);
    let yearly = ladder.tiers.last().map(|t| t.id.clone()).expect("a tier");
    if let Some(t) = ladder.tiers.iter_mut().find(|t| t.id == yearly) {
        // sold only by the year: no monthly price, as a signed ladder has it
        t.yearly_only = true;
        for p in t.prices.values_mut() {
            p.month_cents = 0;
        }
    }
    let (svc, _, _) = server_with(ladder, vec![], vec![]);
    let r = ready(svc.handle(get("/v1/tiers", "country=DE"), T0));
    assert_eq!(r.status, 200);
    let answer: TiersAnswer =
        serde_json::from_value(body_of(&r)).expect("the contract's tier list");
    let offer = answer
        .tiers
        .iter()
        .chain(answer.unavailable.iter())
        .find(|t| t.id.as_str() == yearly)
        .expect("the yearly-only tier");
    let months: Vec<u32> = offer.prepay.months().iter().map(|m| m.get()).collect();
    assert_eq!(months, [12, 24]);
    assert!(offer.yearly_only && offer.price_cents_month.is_none());
    // a month of it is refused with the periods it is sold for
    let r = ready(svc.handle(
        checkout(json!({"tier": yearly, "months": 1, "method": "sepa"})),
        T0,
    ));
    let refused: CheckoutRefusal =
        serde_json::from_value(body_of(&r)).expect("the contract's refusal");
    match refused {
        CheckoutRefusal::BadMonths { allowed } => {
            let allowed: Vec<u32> = allowed.iter().map(|m| m.get()).collect();
            assert_eq!(allowed, [12, 24]);
        }
        other => panic!("not bad_months: {other:?}"),
    }
}

#[test]
fn a_country_azlin_does_not_sell_to_is_refused_in_the_contract_s_words() {
    let (svc, _, _) = server(vec![], vec![]);
    let r = ready(svc.handle(get("/v1/tiers", "country=KP"), T0));
    assert_eq!(r.status, 403, "{}", body_of(&r));
    let refused: CheckoutRefusal =
        serde_json::from_value(body_of(&r)).expect("the contract's refusal");
    assert_eq!(refused, CheckoutRefusal::BlockedCountry);
}

#[test]
fn a_surface_switch_makes_a_new_session_for_the_same_checkout() {
    let pending = row("pending", "stripe", "card", false);
    let (svc, sent, seen) = server(
        vec![("select * from checkouts where id", vec![pending])],
        vec![
            (
                "cs_a/expire",
                200,
                json!({"id": "cs_a", "status": "expired"}),
            ),
            (
                "checkout/sessions",
                200,
                json!({"id": "cs_b", "url": "https://checkout.stripe.com/c/pay/cs_b"}),
            ),
        ],
    );
    let r = ready(svc.handle(
        post("/v1/checkout/ck_routes/surface", r#"{"kind": "page"}"#),
        T0,
    ));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert_eq!(body["surface"]["kind"], "page");
    assert_eq!(
        body["surface"]["url"],
        "https://checkout.stripe.com/c/pay/cs_b"
    );
    let session = args_of(&sent, "update checkouts set provider_session");
    assert_eq!(session.first().map(String::as_str), Some("cs_b"));
    // REVIEW28 T1-1: the old session is expired AFTER the new one was made and stored, so the
    // event of its expiry finds the checkout on the new session
    let urls: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|(_, u, _)| u.clone())
        .collect();
    let made = urls
        .iter()
        .position(|u| u.ends_with("/v1/checkout/sessions"));
    let expired = urls.iter().position(|u| u.ends_with("/cs_a/expire"));
    assert!(
        matches!((made, expired), (Some(m), Some(e)) if m < e),
        "the new session first, then the old one's expiry: {urls:?}"
    );
    let r = ready(svc.handle(
        post("/v1/checkout/ck_routes/surface", r#"{"kind": "iban"}"#),
        T0,
    ));
    // the contract's status for the refusal (400), not a conflict
    assert_eq!(
        (r.status, body_of(&r)["error"].as_str()),
        (
            CheckoutRefusal::SurfaceUnavailable.status(),
            Some("surface_unavailable")
        )
    );
}

/// A checkout's surface, abandon and cancel refuse with the contract's status for each refusal:
/// a v1 checkout has no other surface (`surface_unavailable`, 400), and a provider this server
/// no longer offers is `provider_unavailable` (502), as the apps read them.
#[test]
fn the_surface_abandon_and_cancel_refusals_carry_the_contracts_statuses() {
    let refused = |r: crate::Response, want: CheckoutRefusal, what: &str| {
        let body = body_of(&r);
        let got: CheckoutRefusal = serde_json::from_value(body.clone()).expect("a refusal");
        assert_eq!(got, want, "{what}: {body}");
        assert_eq!(r.status, want.status(), "{what}: {body}");
    };
    let mut v1 = row("pending", "stripe", "card", false);
    for (k, v) in v1.iter_mut() {
        if *k == "provider" {
            *v = Value::Null;
        }
    }
    let gone = row("pending", "komoju", "card", true);
    let call = |found: Row, path: &str, body: &str| {
        let (svc, _, _) = server(
            vec![("select * from checkouts where id", vec![found])],
            vec![],
        );
        ready(svc.handle(post(path, body), T0))
    };
    let surface = "/v1/checkout/ck_routes/surface";
    let cancel = "/v1/checkout/ck_routes/cancel";
    let abandon = "/v1/checkout/ck_routes/abandon";
    let page = r#"{"kind": "page"}"#;
    let key = r#"{"issue_key": "x"}"#;
    refused(
        call(v1.clone(), surface, page),
        CheckoutRefusal::SurfaceUnavailable,
        "v1 surface",
    );
    refused(
        call(v1, cancel, key),
        CheckoutRefusal::SurfaceUnavailable,
        "v1 cancel",
    );
    refused(
        call(gone.clone(), surface, page),
        CheckoutRefusal::ProviderUnavailable,
        "surface",
    );
    refused(
        call(gone.clone(), cancel, key),
        CheckoutRefusal::ProviderUnavailable,
        "cancel",
    );
    refused(
        call(gone, abandon, "{}"),
        CheckoutRefusal::ProviderUnavailable,
        "abandon",
    );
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
            (
                "select object_id from provider_objects",
                vec![vec![("object_id", json!("SB1"))]],
            ),
        ],
        vec![(
            "subscriptions/SB1/actions/cancel",
            200,
            json!({"subscriptions": {"id": "SB1", "status": "cancelled"}}),
        )],
    );
    let cancel = |body: Value| {
        ready(svc.handle(post("/v1/checkout/ck_routes/cancel", &body.to_string()), T0))
    };
    assert_eq!(cancel(json!({})).status, 400);
    assert_eq!(cancel(json!({"issue_key": "AAAA"})).status, 403);
    assert!(
        seen.lock().unwrap().is_empty(),
        "nothing cancelled without the key"
    );
    let r = cancel(json!({"issue_key": key}));
    let body = body_of(&r);
    assert_eq!(
        (r.status, body["recurring"].as_bool()),
        (200, Some(false)),
        "{body}"
    );
    assert!(seen
        .lock()
        .unwrap()
        .iter()
        .any(|(_, u, _)| u.ends_with("/subscriptions/SB1/actions/cancel")));
    assert!(sqls(&sent)
        .iter()
        .any(|s| s.starts_with("update checkouts set recurring_ended")));
}

#[test]
fn the_return_pages_name_no_checkout() {
    let (svc, _, _) = server(vec![], vec![]);
    let r = ready(svc.handle(get("/return/ok", ""), T0));
    let html = String::from_utf8_lossy(&r.body).into_owned();
    assert_eq!(r.status, 200);
    assert!(
        html.contains("Payment received") && !html.contains("ck_"),
        "{html}"
    );
    assert_eq!(ready(svc.handle(get("/return/other", ""), T0)).status, 404);
}

#[test]
fn the_hourly_reconcile_finds_a_payment_whose_webhook_was_lost() {
    let pending = row("pending", "stripe", "card", false);
    let (svc, sent, seen) = server(
        vec![
            (
                "where status = 'pending' and provider in",
                vec![pending.clone()],
            ),
            ("where provider = ? and provider_ref", vec![pending.clone()]),
            ("select * from checkouts where id", vec![pending]),
        ],
        vec![(
            "checkout/sessions/cs_a",
            200,
            json!({"id": "cs_a", "object": "checkout.session", "status": "complete",
                                                     "payment_status": "paid", "client_reference_id": REF, "amount_total": 5999}),
        )],
    );
    ready(svc.tick(T0, &crate::SchedulerToken::scheduler()));
    assert!(seen
        .lock()
        .unwrap()
        .iter()
        .any(|(m, u, _)| m == "GET" && u.ends_with("/v1/checkout/sessions/cs_a")));
    let all = sqls(&sent);
    assert!(
        all.iter()
            .any(|s| s.starts_with("update checkouts set status = 'approved'")),
        "{all:#?}"
    );
    let before = seen.lock().unwrap().len();
    ready(svc.tick(T0 + 60, &crate::SchedulerToken::scheduler()));
    assert_eq!(seen.lock().unwrap().len(), before, "at most once an hour");
}

// ---- the payer's own currency ----

/// The decided ladder frozen into zloty and francs, as `azctl prices apply --currencies PLN,CHF`
/// signs it (1TB a year: 59.99 EUR, 261.99 PLN, 55.90 CHF).
fn frozen_ladder() -> azlin_proto::prices::Ladder {
    let conv = azul_pay_methods::currency::CurrencyConverter::default();
    azlin_proto::prices::freeze_currencies(
        &decided(1, 0),
        &conv,
        &["PLN".to_string(), "CHF".to_string()],
    )
    .expect("frozen")
}

fn page_session(id: &str) -> Value {
    json!({"id": id, "object": "checkout.session", "status": "open",
           "url": format!("https://checkout.stripe.com/c/pay/{id}"), "expires_at": T0 + 3600})
}

#[test]
fn a_polish_payer_s_options_are_priced_in_zloty_unless_they_ask_for_euros() {
    let (svc, _, _) = server_with(frozen_ladder(), vec![], vec![]);
    let r = ready(svc.handle(
        get("/v1/checkout/options", "tier=1TB&months=12&country=PL"),
        T0,
    ));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert_eq!(body["price"]["currency"], "PLN", "{body}");
    assert_eq!(body["price"]["amount_cents"], 26_199);
    let stripe = &body["offers"][0];
    assert_eq!(stripe["methods"][0]["method"], "blik", "{body}");
    assert_eq!(stripe["methods"][0]["currency"], "PLN");
    assert_eq!(stripe["methods"][0]["amount_cents"], 26_199);
    let r = ready(svc.handle(
        get(
            "/v1/checkout/options",
            "tier=1TB&months=12&country=PL&currency=EUR",
        ),
        T0,
    ));
    let body = body_of(&r);
    assert_eq!(body["price"]["currency"], "EUR", "{body}");
    assert_eq!(body["price"]["amount_cents"], 5999);
    // a currency the ladder has no row in is the euro price
    let r = ready(svc.handle(
        get("/v1/checkout/options", "tier=1TB&months=12&country=SE"),
        T0,
    ));
    assert_eq!(body_of(&r)["price"]["currency"], "EUR");
}

#[test]
fn a_checkout_in_zloty_is_stored_and_charged_in_zloty() {
    let (svc, sent, seen) = server_with(
        frozen_ladder(),
        vec![],
        vec![("checkout/sessions", 200, page_session("cs_test_pl"))],
    );
    let fields = json!({"provider": "stripe", "method": "blik", "surface": "page", "country": "PL", "vat_country": "PL",
                        "shown": shown(1, 26_199, "PLN")});
    let r = ready(svc.handle(checkout(fields), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    assert_eq!(body["currency"], "PLN", "{body}");
    assert_eq!(body["amount_cents"], 26_199);
    let stored = args_of(&sent, "insert into checkouts");
    assert!(
        stored.iter().any(|a| a == "PLN") && stored.iter().any(|a| a == "26199"),
        "{stored:?}"
    );
    let calls = seen.lock().unwrap().clone();
    let form: std::collections::BTreeMap<String, String> =
        form_decode(&calls[0].2).into_iter().collect();
    assert_eq!(form["line_items[0][price_data][currency]"], "pln");
    assert_eq!(form["line_items[0][price_data][unit_amount]"], "26199");
    assert!(
        !form.contains_key("adaptive_pricing[enabled]"),
        "nothing to convert: {form:?}"
    );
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
    let (svc, _, seen) = server_with(
        frozen_ladder(),
        more,
        vec![("checkout/sessions", 200, page_session("cs_test_renew"))],
    );
    let renews = json!({"checkout_id": "ck_pl", "issue_key": key});
    let euro_only = json!({"provider": "gocardless", "method": "sepa_debit", "renews": renews});
    let r = ready(svc.handle(checkout(euro_only), T0));
    let body = body_of(&r);
    assert_eq!(
        (r.status, body["error"].as_str()),
        (400, Some("bad_method")),
        "{body}"
    );
    assert!(seen.lock().unwrap().is_empty(), "no provider asked");
    let card = json!({"provider": "stripe", "method": "card", "surface": "page", "renews": renews,
                      "shown": at_most(26_199, "PLN")});
    let r = ready(svc.handle(checkout(card), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    assert_eq!(
        (body["currency"].as_str(), body["amount_cents"].as_i64()),
        (Some("PLN"), Some(26_199)),
        "{body}"
    );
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
        (
            one["currency"].as_str().unwrap_or("").to_string(),
            one["price_cents_month"].as_i64(),
            one["price_cents_year"].as_i64(),
        )
    };
    assert_eq!(
        tier("country=PL"),
        ("PLN".to_string(), Some(2599), Some(26_199))
    );
    assert_eq!(
        tier("country=CH"),
        ("CHF".to_string(), Some(560), Some(5590))
    );
    assert_eq!(
        tier("country=DE"),
        ("EUR".to_string(), Some(599), Some(5999))
    );
    assert_eq!(
        tier("country=PL&currency=EUR"),
        ("EUR".to_string(), Some(599), Some(5999))
    );
    assert_eq!(
        tier("country=SE"),
        ("EUR".to_string(), Some(599), Some(5999)),
        "no krona row: the euro price"
    );
    assert_eq!(
        tier(""),
        ("EUR".to_string(), Some(599), Some(5999)),
        "no country: the ladder's own"
    );
    // the options price the same row
    let r = ready(svc.handle(
        get("/v1/checkout/options", "tier=1TB&months=12&country=CH"),
        T0,
    ));
    assert_eq!(body_of(&r)["price"]["amount_cents"], 5590);
}

#[test]
fn the_options_name_the_country_and_the_currency_they_answer_for() {
    let (svc, _, _) = server_with(frozen_ladder(), vec![], vec![]);
    for (query, country, currency) in [
        ("tier=1TB&months=12&country=PL", "PL", "PLN"),
        ("tier=1TB&months=12&country=CH", "CH", "CHF"),
        ("tier=1TB&months=12&country=SE", "SE", "EUR"),
        ("tier=1TB&months=12&country=PL&currency=EUR", "PL", "EUR"),
        ("tier=1TB&months=12", "DE", "EUR"),
    ] {
        let r = ready(svc.handle(get("/v1/checkout/options", query), T0));
        let body = body_of(&r);
        assert_eq!(r.status, 200, "{query}: {body}");
        assert_eq!(
            (body["country"].as_str(), body["currency"].as_str()),
            (Some(country), Some(currency)),
            "{query}: {body}"
        );
        assert_eq!(
            body["price"]["currency"], currency,
            "{query}: the price is in it"
        );
    }
}

#[test]
fn the_order_screen_shows_the_vat_rate_the_checkout_books() {
    let (svc, _, _) = server_with(frozen_ladder(), vec![], vec![]);
    for c in ["DE", "PL", "FR", "CH", "US"] {
        let r = ready(svc.handle(
            get(
                "/v1/checkout/options",
                &format!("tier=1TB&months=12&country={c}"),
            ),
            T0,
        ));
        let shown = body_of(&r)["price"]["vat_rate_permille"].clone();
        let r = ready(svc.handle(checkout(json!({"vat_country": c, "country": c})), T0));
        let booked = body_of(&r);
        assert_eq!(r.status, 201, "{c}: {booked}");
        assert_eq!(
            shown, booked["vat"]["rate_permille"],
            "{c}: the options showed {shown}, the checkout books {}",
            booked["vat"]
        );
    }
}

#[test]
fn a_sanctioned_buyer_with_an_eu_vat_id_is_refused_at_the_checkout() {
    // a business's VAT ID is booked by its prefix's country (DE: domestic), which once skipped the
    // country check: the payer's own country and the order's address still decide sanctions
    let cases = [
        ("RU", Some("RU"), "DE123456789"),
        ("DE", Some("RU"), "DE123456789"),
        ("BY", None, "FR12345678901"),
    ];
    for (declared, ip, vat_id) in cases {
        let (svc, sent, _) = server_with(frozen_ladder(), vec![], vec![]);
        let mut req = checkout(json!({"vat_country": declared, "country": declared,
                                      "business_vat_id": vat_id}));
        if let Some(ip) = ip {
            req.headers
                .push(("CF-IPCountry".to_string(), ip.to_string()));
        }
        let r = ready(svc.handle(req, T0));
        let body = body_of(&r);
        assert_eq!(
            (r.status, body["error"].as_str()),
            (403, Some("blocked_country")),
            "{declared}/{ip:?}/{vat_id}: {body}"
        );
        assert!(
            !sqls(&sent)
                .iter()
                .any(|s| s.starts_with("insert into checkouts")),
            "{declared}/{ip:?}: no checkout is stored"
        );
    }
    // the same business in Germany, ordering from Germany, is sold to
    let (svc, sent, _) = server_with(frozen_ladder(), vec![], vec![]);
    let mut req = checkout(json!({"vat_country": "DE", "country": "DE",
                                  "business_vat_id": "DE123456789"}));
    req.headers
        .push(("CF-IPCountry".to_string(), "DE".to_string()));
    let r = ready(svc.handle(req, T0));
    assert_eq!(r.status, 201, "{}", body_of(&r));
    assert!(sqls(&sent)
        .iter()
        .any(|s| s.starts_with("insert into checkouts")));
}

/// A ladder frozen into pesos too: a currency neither the ECB nor the BMF quotes.
fn peso_ladder() -> azlin_proto::prices::Ladder {
    let conv = azul_pay_methods::currency::CurrencyConverter::default();
    azlin_proto::prices::freeze_currencies(
        &decided(1, 0),
        &conv,
        &["ARS".to_string(), "PLN".to_string()],
    )
    .expect("frozen")
}

#[test]
fn a_currency_without_an_official_rate_is_sold_only_with_the_tax_office_s_permission() {
    // without it: the euros, on the tiers, the options and a checkout
    let (svc, sent, _) = server_with(peso_ladder(), vec![], vec![]);
    let r = ready(svc.handle(get("/v1/tiers", "country=AR"), T0));
    let one = body_of(&r)["tiers"]
        .as_array()
        .and_then(|a| a.iter().find(|t| t["id"] == "1TB").cloned())
        .expect("1TB");
    assert_eq!(one["currency"], "EUR", "{one}");
    let r = ready(svc.handle(
        get(
            "/v1/checkout/options",
            "tier=1TB&months=12&country=AR&currency=ARS",
        ),
        T0,
    ));
    assert_eq!(body_of(&r)["currency"], "EUR", "{}", body_of(&r));
    let r = ready(svc.handle(
        checkout(json!({"vat_country": "AR", "country": "AR", "currency": "ARS"})),
        T0,
    ));
    assert_eq!(
        (r.status, body_of(&r)["currency"].as_str()),
        (201, Some("EUR")),
        "{}",
        body_of(&r)
    );
    assert!(!args_of(&sent, "insert into checkouts").contains(&"ARS".to_string()));
    // an ECB currency needs none
    let r = ready(svc.handle(get("/v1/tiers", "country=PL"), T0));
    assert_eq!(body_of(&r)["tiers"][0]["currency"], "PLN");
    // with the permission recorded (`azctl finance settings --settlement-rate ARS:...`): pesos
    let permitted = vec![(
        "from tax_settings",
        vec![vec![
            ("key", json!("s3_permission:ARS")),
            (
                "value",
                json!("Finanzamt Musterstadt, 2026-11-02, St.-Nr. 0/000/0000"),
            ),
        ]],
    )];
    let (svc, _, _) = server_with(peso_ladder(), permitted, vec![]);
    let r = ready(svc.handle(get("/v1/tiers", "country=AR"), T0));
    let one = body_of(&r)["tiers"]
        .as_array()
        .and_then(|a| a.iter().find(|t| t["id"] == "1TB").cloned())
        .expect("1TB");
    assert_eq!(one["currency"], "ARS", "{one}");
}

#[test]
fn a_sanctioned_country_is_refused_on_the_tiers_and_the_options_not_only_at_the_checkout() {
    let (svc, _, _) = server_with(frozen_ladder(), vec![], vec![]);
    for c in ["RU", "BY", "KP"] {
        let r = ready(svc.handle(get("/v1/tiers", &format!("country={c}")), T0));
        let body = body_of(&r);
        assert_eq!(
            (r.status, body["error"].as_str()),
            (403, Some("blocked_country")),
            "{c}: {body}"
        );
        assert!(
            body["message"].as_str().is_some_and(|m| m.contains(c)),
            "{body}"
        );
        let r = ready(svc.handle(
            get("/v1/checkout/options", &format!("tier=1TB&country={c}")),
            T0,
        ));
        let body = body_of(&r);
        assert_eq!(
            (r.status, body["error"].as_str()),
            (403, Some("blocked_country")),
            "{c}: {body}"
        );
    }
}

// ---- the euros a payment in another currency became (the books) ----

/// A stored Stripe checkout charging `amount` minor units of `currency`.
fn row_in(
    status: &str,
    provider: &str,
    method: &str,
    recurring: bool,
    currency: &str,
    amount: i64,
) -> Row {
    let mut r = row(status, provider, method, recurring);
    for (k, v) in r.iter_mut() {
        if *k == "currency" {
            *v = json!(currency);
        }
        if *k == "amount_cents" {
            *v = json!(amount);
        }
    }
    r
}

/// A PaymentIntent read back with its charge's balance transaction: the euros Stripe settled.
fn pi_settled(id: &str, amount: i64, currency: &str, eur: i64) -> Value {
    json!({"id": id, "object": "payment_intent", "status": "succeeded", "amount": amount,
           "currency": currency, "metadata": {"provider_ref": REF},
           "latest_charge": {"id": "ch_1", "object": "charge",
                             "balance_transaction": {"id": "txn_1", "object": "balance_transaction",
                                                     "amount": eur, "currency": "eur"}}})
}

#[test]
fn a_zloty_payment_is_recorded_in_zloty_and_gets_the_euros_of_stripe_s_balance_transaction() {
    let pending = row_in("pending", "stripe", "blik", false, "PLN", 26_199);
    let (svc, sent, seen) = server_with(
        frozen_ladder(),
        vec![
            ("where provider = ? and provider_ref", vec![pending.clone()]),
            ("select * from checkouts where id", vec![pending]),
        ],
        vec![(
            "payment_intents/pi_w1",
            200,
            pi_settled("pi_w1", 26_199, "pln", 5_994),
        )],
    );
    let mut done = completed();
    done["amount_total"] = json!(26_199);
    done["currency"] = json!("pln");
    let r = ready(svc.handle(stripe_hook("checkout.session.completed", done), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let fx = args_of(&sent, "insert into payment_fx");
    assert!(
        fx.contains(&"PLN".to_string()) && fx.contains(&"26199".to_string()),
        "the sale in zloty: {fx:?}"
    );
    assert!(
        seen.lock().unwrap().is_empty(),
        "nothing to read before the money is there"
    );
    // the money arrives: Stripe's balance transaction says how many euros it became
    let approved = row_in("approved", "stripe", "blik", false, "PLN", 26_199);
    let (svc, sent, seen) = server_with(
        frozen_ladder(),
        vec![("where provider = ? and provider_ref", vec![approved])],
        vec![(
            "payment_intents/pi_w1",
            200,
            pi_settled("pi_w1", 26_199, "pln", 5_994),
        )],
    );
    let succeeded = json!({"id": "pi_w1", "object": "payment_intent", "status": "succeeded", "amount": 26_199,
                           "currency": "pln", "latest_charge": "ch_1", "metadata": {"provider_ref": REF}});
    let r = ready(svc.handle(stripe_hook("payment_intent.succeeded", succeeded), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let read = seen.lock().unwrap().clone();
    assert!(
        read.iter().any(|(m, u, _)| m == "GET"
            && u.contains("payment_intents/pi_w1")
            && u.contains("balance_transaction")),
        "{read:?}"
    );
    let settled = args_of(&sent, "update payment_fx set eur_cents");
    assert!(settled.contains(&"5994".to_string()), "{settled:?}");
}

#[test]
fn a_euro_payment_reads_nothing_back_for_the_books() {
    let approved = row("approved", "stripe", "card", false);
    let (svc, sent, seen) = server(
        vec![("where provider = ? and provider_ref", vec![approved])],
        vec![],
    );
    let succeeded = json!({"id": "pi_w1", "object": "payment_intent", "status": "succeeded", "amount": 5999,
                           "currency": "eur", "latest_charge": "ch_1", "metadata": {"provider_ref": REF}});
    let r = ready(svc.handle(stripe_hook("payment_intent.succeeded", succeeded), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(seen.lock().unwrap().is_empty());
    assert!(
        !sqls(&sent).iter().any(|s| s.contains("payment_fx")),
        "euros are euros"
    );
}

#[test]
fn a_franc_renewal_month_is_recorded_with_the_euros_stripe_settled() {
    let approved = row_in("approved", "stripe", "card", true, "CHF", 560);
    let invoice = json!({"id": "in_ch", "object": "invoice", "amount_paid": 560, "currency": "chf",
                         "parent": {"subscription_details": {"subscription": "sub_1", "metadata": {"provider_ref": REF}}},
                         "payments": {"data": [{"payment": {"payment_intent": "pi_ch"}}]}});
    let (svc, sent, _) = server_with(
        frozen_ladder(),
        vec![("where provider = ? and provider_ref", vec![approved])],
        vec![(
            "payment_intents/pi_ch",
            200,
            pi_settled("pi_ch", 560, "chf", 597),
        )],
    );
    let r = ready(svc.handle(stripe_hook("invoice.paid", invoice), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let paid = args_of(&sent, "insert into payment_events(at, checkout_id, kind, amount_cents, vat_country, provider_ref)");
    assert!(
        paid.contains(&"560".to_string()) && paid.contains(&"in_ch".to_string()),
        "{paid:?}"
    );
    let fx = args_of(&sent, "insert into payment_fx");
    assert!(
        fx.contains(&"CHF".to_string())
            && fx.contains(&"560".to_string())
            && fx.contains(&"597".to_string()),
        "{fx:?}"
    );
}

#[test]
fn a_refund_in_francs_is_recorded_with_the_euros_stripe_took_back() {
    let approved = row_in("approved", "stripe", "card", false, "CHF", 5590);
    let refund = json!({"id": "re_1", "object": "refund", "amount": 2000, "currency": "chf",
                        "payment_intent": "pi_w1", "metadata": {"provider_ref": REF}});
    let read = json!({"id": "re_1", "object": "refund", "amount": 2000, "currency": "chf", "status": "succeeded",
                      "payment_intent": "pi_w1", "metadata": {"provider_ref": REF},
                      "balance_transaction": {"id": "txn_3", "object": "balance_transaction", "amount": -2141, "currency": "eur"}});
    let (svc, sent, seen) = server_with(
        frozen_ladder(),
        vec![("where provider = ? and provider_ref", vec![approved])],
        vec![("refunds/re_1", 200, read)],
    );
    let r = ready(svc.handle(stripe_hook("refund.created", refund), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let reversal = args_of(
        &sent,
        "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref, action)",
    );
    assert!(
        reversal.contains(&"refund".to_string()) && reversal.contains(&"2000".to_string()),
        "{reversal:?}"
    );
    let fx = args_of(&sent, "insert into payment_fx");
    assert!(
        fx.contains(&"CHF".to_string())
            && fx.contains(&"2000".to_string())
            && fx.contains(&"2141".to_string()),
        "{fx:?}"
    );
    assert!(seen
        .lock()
        .unwrap()
        .iter()
        .any(|(_, u, _)| u.contains("refunds/re_1") && u.contains("balance_transaction")));
}

fn gc_hook(action: &str) -> Request {
    let created = azlin_proto::time::rfc3339(T0 - 5);
    let body = serde_json::to_vec(&json!({"events": [{
        "id": format!("EV_{action}"), "created_at": created, "resource_type": "payments", "action": action,
        "links": {"payment": "PM1"}, "resource_metadata": {"provider_ref": REF}, "details": {"cause": action}}]}))
    .unwrap();
    Request {
        headers: vec![(
            "Webhook-Signature".into(),
            gocardless::sign("gc-routes", &body),
        )],
        body,
        ..post("/v1/webhook/gocardless", "")
    }
}

fn gc_payment(status: &str, fx_amount: Option<i64>) -> Value {
    json!({"payments": {"id": "PM1", "status": status, "amount": 4999, "currency": "GBP",
                        "created_at": azlin_proto::time::rfc3339(T0 - 60),
                        "metadata": {"provider_ref": REF}, "links": {"mandate": "MD1"},
                        "fx": {"fx_currency": "EUR", "estimated_exchange_rate": "1.16",
                               "exchange_rate": fx_amount.map(|_| "1.1625"), "fx_amount": fx_amount}}})
}

#[test]
fn a_bacs_payment_in_pounds_gets_its_euros_when_gocardless_pays_it_out() {
    let approved = row_in("approved", "gocardless", "bacs_debit", false, "GBP", 4999);
    // confirmed: before the payout GoCardless only estimates the euros, which do not count
    let (svc, sent, seen) = server_with(
        frozen_ladder(),
        vec![(
            "where provider = ? and provider_ref",
            vec![approved.clone()],
        )],
        vec![("payments/PM1", 200, gc_payment("confirmed", None))],
    );
    let r = ready(svc.handle(gc_hook("confirmed"), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .any(|(_, u, _)| u.contains("payments/PM1")),
        "the payment is read"
    );
    assert!(
        !sqls(&sent)
            .iter()
            .any(|s| s.starts_with("update payment_fx")),
        "no euros before the payout"
    );
    // paid out: the payout's exchange says how many euros the pounds became
    let (svc, sent, _) = server_with(
        frozen_ladder(),
        vec![("where provider = ? and provider_ref", vec![approved])],
        vec![("payments/PM1", 200, gc_payment("paid_out", Some(5_811)))],
    );
    let r = ready(svc.handle(gc_hook("paid_out"), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let settled = args_of(&sent, "update payment_fx set eur_cents");
    assert!(settled.contains(&"5811".to_string()), "{settled:?}");
}

// ---- the payer's identity: asked by the app, passed through once, kept nowhere ----

/// A server with Stripe, GoCardless and dLocal (Pix switched on) selling the decided ladder
/// frozen into reais too (1TB a year: 342.90 BRL).
fn server_dlocal(
    more: Vec<(&'static str, Vec<Row>)>,
    api: Vec<(&'static str, u16, Value)>,
) -> (Service<Scripted>, Arc<Mutex<Vec<Value>>>, Seen) {
    let conv = azul_pay_methods::currency::CurrencyConverter::default();
    let ladder =
        azlin_proto::prices::freeze_currencies(&decided(1, 0), &conv, &["BRL".to_string()])
            .expect("frozen");
    let mut answers = more;
    answers.extend(priced_answers(&[(ladder, true)]));
    let (svc, sent) = priced(answers);
    let seen: Seen = Arc::default();
    let http = Api {
        answers: api,
        seen: seen.clone(),
    };
    let mut list = keys();
    list.push(crate::providers::dlocal_tests::dlocal_keys());
    let providers = Providers::build(list, false, BASE).expect("the providers");
    (
        svc.with_providers(providers, Some(Box::new(http))),
        sent,
        seen,
    )
}

fn pix(payer: Value) -> Request {
    checkout(
        json!({"provider": "dlocal", "method": "pix", "surface": "browser", "country": "BR",
                    "vat_country": "BR", "payer": payer, "shown": shown(1, 34_290, "BRL")}),
    )
}

const NAME: &str = "Ana Testpagadora";
const EMAIL: &str = "ana.d37@example.test";
const DOCUMENT: &str = "53033315550";

#[test]
fn a_method_whose_provider_wants_the_payer_s_identity_takes_exactly_those_fields() {
    let (svc, sent, seen) = server_dlocal(vec![], vec![]);
    let r = ready(svc.handle(
        get("/v1/checkout/options", "tier=1TB&months=12&country=BR"),
        T0,
    ));
    let body = body_of(&r);
    let dlocal = body["offers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["provider"] == "dlocal")
        .cloned()
        .expect("dLocal offered");
    assert_eq!(
        dlocal["methods"][0]["identity_in_app"],
        json!(["name", "email", "national_id"]),
        "{body}"
    );
    let cases = [
        (json!(null), "payer_required", "national_id"),
        (
            json!({"name": NAME, "national_id": DOCUMENT}),
            "payer_required",
            "email",
        ),
        (
            json!({"name": NAME, "email": EMAIL, "national_id": DOCUMENT, "phone": "+55 11 5555 0000"}),
            "payer_unexpected",
            "phone",
        ),
        (
            json!({"name": NAME, "email": "not an address", "national_id": DOCUMENT}),
            "payer_invalid",
            "email",
        ),
    ];
    for (payer, code, field) in cases {
        let r = ready(svc.handle(pix(payer.clone()), T0));
        let body = body_of(&r);
        assert_eq!(
            (r.status, body["error"].as_str()),
            (400, Some(code)),
            "{payer}: {body}"
        );
        assert!(
            body["message"].as_str().is_some_and(|m| m.contains(field)),
            "{body}"
        );
        assert!(
            !body.to_string().contains(NAME) && !body.to_string().contains(DOCUMENT),
            "never echoed: {body}"
        );
    }
    assert!(
        !sqls(&sent)
            .iter()
            .any(|s| s.starts_with("insert into checkouts")),
        "nothing stored"
    );
    assert!(seen.lock().unwrap().is_empty(), "no provider asked");
    // a method whose provider asks on its own page takes none
    let r = ready(svc.handle(
        checkout(
            json!({"provider": "stripe", "method": "card", "surface": "page",
                                              "payer": {"name": NAME}}),
        ),
        T0,
    ));
    assert_eq!(
        (r.status, body_of(&r)["error"].as_str()),
        (400, Some("payer_unexpected"))
    );
}

#[test]
fn the_payer_s_identity_reaches_the_provider_once_and_is_stored_logged_and_answered_nowhere() {
    let logs = crate::tests::captured_logs();
    let session = json!({"id": "D-4-pq1", "status": "PENDING", "redirect_url": "https://sandbox.dlocal.com/collect/pay/pay/M-1"});
    let (svc, sent, seen) = server_dlocal(vec![], vec![("/payments", 200, session)]);
    let r = ready(svc.handle(
        pix(json!({"name": NAME, "email": EMAIL, "national_id": DOCUMENT})),
        T0,
    ));
    let answer = body_of(&r);
    assert_eq!(r.status, 201, "{answer}");
    assert_eq!(
        (answer["currency"].as_str(), answer["amount_cents"].as_i64()),
        (Some("BRL"), Some(34_290))
    );
    assert_eq!(answer["surface"]["kind"], "browser");
    let reference = args_of(&sent, "insert into checkouts")
        .into_iter()
        .find(|a| a.starts_with("pr_"))
        .expect("its reference");
    // dLocal's notification of the payment, the payer's details in it as dLocal sends them
    let stored = vec![
        ("id", json!("ck_dl")),
        ("status", json!("pending")),
        ("tier", json!("1TB")),
        ("months", json!(12)),
        ("amount_cents", json!(34_290)),
        ("currency", json!("BRL")),
        ("vat_country", json!("BR")),
        ("provider", json!("dlocal")),
        ("provider_ref", json!(reference.clone())),
        ("provider_method", json!("pix")),
        ("provider_session", json!("D-4-pq1")),
        ("recurring", json!(0)),
        ("mandate_ref", Value::Null),
        ("issue_key_hash", Value::Null),
        ("claim_key", Value::Null),
    ];
    let (hook_svc, hook_sent, _) = server_dlocal(
        vec![
            ("where provider = ? and provider_ref", vec![stored.clone()]),
            ("select * from checkouts where id", vec![stored]),
        ],
        vec![],
    );
    let date = "2026-10-06T03:00:00.000Z";
    let body = serde_json::to_vec(&crate::providers::dlocal_tests::paid(&reference)).unwrap();
    let sig = crate::providers::dlocal::signature("dlocal-secret", "dlocal-login", date, &body);
    let hook = Request {
        headers: vec![
            ("X-Date".into(), date.into()),
            (
                "Authorization".into(),
                format!("V2-HMAC-SHA256, Signature: {sig}"),
            ),
        ],
        body,
        ..post("/v1/webhook/dlocal", "")
    };
    let r = ready(hook_svc.handle(hook, T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(body_of(&r)["applied"], 1);
    // stored: never, in any statement of either run
    let stored_text = format!("{:?}{:?}", sent.lock().unwrap(), hook_sent.lock().unwrap());
    for secret in [NAME, EMAIL, DOCUMENT] {
        assert!(
            !stored_text.contains(secret),
            "{secret} reached the database"
        );
        assert!(
            !answer.to_string().contains(secret),
            "{secret} was answered"
        );
        let logged = logs.lock().unwrap_or_else(|p| p.into_inner()).join("\n");
        assert!(!logged.contains(secret), "{secret} was logged");
    }
    // passed through: in the one request to dLocal that wants it, and in no other
    let calls = seen.lock().unwrap().clone();
    let carrying: Vec<&(String, String, String)> =
        calls.iter().filter(|(_, _, b)| b.contains(NAME)).collect();
    assert_eq!(carrying.len(), 1, "{calls:?}");
    assert!(
        carrying[0].1.ends_with("/payments")
            && carrying[0].2.contains(EMAIL)
            && carrying[0].2.contains(DOCUMENT)
    );
}

#[test]
fn a_hosted_page_on_a_host_nobody_named_is_never_handed_to_the_app() {
    let session = json!({"id": "D-4-x", "status": "PENDING", "redirect_url": "https://pay.example.net/collect/M-1"});
    let (svc, sent, _) = server_dlocal(vec![], vec![("/payments", 200, session)]);
    let r = ready(svc.handle(
        pix(json!({"name": NAME, "email": EMAIL, "national_id": DOCUMENT})),
        T0,
    ));
    let body = body_of(&r);
    assert_eq!(
        (r.status, body["error"].as_str()),
        (502, Some("provider_unavailable")),
        "{body}"
    );
    assert!(
        !body.to_string().contains("pay.example.net"),
        "never handed out: {body}"
    );
    assert!(
        sqls(&sent)
            .iter()
            .any(|s| s.starts_with("update checkouts set status = 'expired'")),
        "the checkout ends"
    );
}

#[test]
fn a_live_provider_whose_page_hosts_only_a_live_account_confirms_must_have_them_set() {
    let live = Secrets {
        mode: Mode::Live,
        ..crate::providers::dlocal_tests::dlocal_keys()
    };
    let err = Providers::build(vec![live.clone()], false, BASE).expect_err("no live page hosts");
    assert!(err.contains("PROVIDER_DLOCAL_PAGE_HOSTS"), "{err}");
    let set = Secrets {
        page_hosts: vec!["pay.dlocal.com".into()],
        ..live
    };
    assert!(Providers::build(vec![set], false, BASE).is_ok());
    for bad in [
        "https://pay.dlocal.com/x",
        "pay.dlocal.com:443",
        "*",
        "pay dlocal.com",
    ] {
        let k = Secrets {
            page_hosts: vec![bad.into()],
            ..crate::providers::dlocal_tests::dlocal_keys()
        };
        assert!(
            Providers::build(vec![k], false, BASE).is_err(),
            "{bad}: a host or *.domain"
        );
    }
}

// ---- EBANX: its page asks what our request does not carry; its notification is only a hint ----

/// A server with Stripe, GoCardless and EBANX (Pix switched on) selling the ladder frozen into
/// reais too.
fn server_ebanx(
    more: Vec<(&'static str, Vec<Row>)>,
    api: Vec<(&'static str, u16, Value)>,
) -> (Service<Scripted>, Arc<Mutex<Vec<Value>>>, Seen) {
    let conv = azul_pay_methods::currency::CurrencyConverter::default();
    let ladder =
        azlin_proto::prices::freeze_currencies(&decided(1, 0), &conv, &["BRL".to_string()])
            .expect("frozen");
    let mut answers = more;
    answers.extend(priced_answers(&[(ladder, true)]));
    let (svc, sent) = priced(answers);
    let seen: Seen = Arc::default();
    let http = Api {
        answers: api,
        seen: seen.clone(),
    };
    let mut list = keys();
    let v = crate::tests::rsa_vectors::NOTIFY_PUB;
    list.push(Secrets {
        notify_key: Some(azlin_proto::b64(v)),
        notify_fingerprint: Some(crate::tests::rsa_vectors::NOTIFY_FINGERPRINT.into()),
        ..crate::providers::ebanx_tests::ebanx_keys()
    });
    let providers = Providers::build(list, false, BASE)
        .expect("the providers")
        .with_rsa(Arc::new(crate::tests::TestRsa));
    (
        svc.with_providers(providers, Some(Box::new(http))),
        sent,
        seen,
    )
}

const EBANX_HASH: &str = "5ef6208cc0ae84cee0a3850148e1417a0a2e70495c6b2807";

#[test]
fn a_pix_through_ebanx_carries_the_payer_s_name_and_email_and_its_page_asks_the_rest() {
    let page = json!({"payment": {"hash": EBANX_HASH, "status": "OP"}, "status": "SUCCESS",
                      "redirect_url": format!("https://sandbox.ebanxpay.com/checkout?hash={EBANX_HASH}")});
    let (svc, sent, seen) = server_ebanx(vec![], vec![("/ws/request", 200, page)]);
    let r = ready(svc.handle(
        get("/v1/checkout/options", "tier=1TB&months=12&country=BR"),
        T0,
    ));
    let body = body_of(&r);
    let ebanx = body["offers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["provider"] == "ebanx")
        .cloned()
        .expect("EBANX offered");
    assert_eq!(
        ebanx["methods"][0]["identity_in_app"],
        json!(["name", "email"]),
        "{body}"
    );
    let r = ready(svc.handle(checkout(json!({"provider": "ebanx", "method": "pix", "surface": "browser", "country": "BR",
                                              "vat_country": "BR", "payer": {"name": NAME, "email": EMAIL, "national_id": DOCUMENT}})), T0));
    assert_eq!(
        (r.status, body_of(&r)["error"].as_str()),
        (400, Some("payer_unexpected")),
        "its page asks the CPF itself"
    );
    let r = ready(svc.handle(checkout(json!({"provider": "ebanx", "method": "pix", "surface": "browser", "country": "BR",
                                              "vat_country": "BR", "payer": {"name": NAME, "email": EMAIL},
                                              "shown": shown(1, 34_290, "BRL")})), T0));
    let answer = body_of(&r);
    assert_eq!(r.status, 201, "{answer}");
    assert_eq!(
        (answer["currency"].as_str(), answer["amount_cents"].as_i64()),
        (Some("BRL"), Some(34_290))
    );
    let stored_text = format!("{:?}", sent.lock().unwrap());
    assert!(
        !stored_text.contains(NAME) && !stored_text.contains(EMAIL),
        "nothing of the payer stored"
    );
    assert!(
        !answer.to_string().contains(NAME) && !answer.to_string().contains(EMAIL),
        "nor answered"
    );
    let calls = seen.lock().unwrap().clone();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(
        calls[0].1.ends_with("/ws/request")
            && calls[0].2.contains(NAME)
            && calls[0].2.contains(EMAIL)
    );
}

#[test]
fn an_ebanx_notification_is_read_back_from_ebanx_and_nothing_of_the_payer_is_kept() {
    let logs = crate::tests::captured_logs();
    let reference = "pr_ebanxabcdefghijklmnopqrstu";
    let stored = vec![
        ("id", json!("ck_eb")),
        ("status", json!("pending")),
        ("tier", json!("1TB")),
        ("months", json!(12)),
        ("amount_cents", json!(34_290)),
        ("currency", json!("BRL")),
        ("vat_country", json!("BR")),
        ("provider", json!("ebanx")),
        ("provider_ref", json!(reference)),
        ("provider_method", json!("pix")),
        ("provider_session", json!(EBANX_HASH)),
        ("recurring", json!(0)),
        ("mandate_ref", Value::Null),
        ("issue_key_hash", Value::Null),
        ("claim_key", Value::Null),
    ];
    let mut query = crate::providers::ebanx_tests::queried(reference);
    query["payment"]["refunds"] = json!([]);
    let (svc, sent, seen) = server_ebanx(
        vec![
            ("where provider = ? and provider_ref", vec![stored.clone()]),
            ("select * from checkouts where id", vec![stored]),
        ],
        vec![("/ws/query", 200, query)],
    );
    let form =
        format!("operation=payment_status_change&notification_type=update&hash_codes={EBANX_HASH}");
    let signed = crate::tests::rsa_vectors::sign_notification(form.as_bytes());
    let hook = |token: Option<&str>, signature: &str, fingerprint: &str| Request {
        query: token.map(|t| format!("token={t}")),
        headers: vec![
            (
                "Content-Type".into(),
                "application/x-www-form-urlencoded".into(),
            ),
            ("X-Signature-Type".into(), "rsa,sha1".into()),
            ("X-Signature-Fingerprint".into(), fingerprint.into()),
            ("X-Signature-Content".into(), signature.into()),
        ],
        body: form.as_bytes().to_vec(),
        ..post("/v1/webhook/ebanx", "")
    };
    let fp = crate::tests::rsa_vectors::NOTIFY_FINGERPRINT;
    // without our token, without EBANX's signature, or signed by another key: nothing is read, a
    // stranger cannot make us ask EBANX
    let forged = crate::tests::rsa_vectors::sign_notification(b"another body");
    for (token, sig, fingerprint) in [
        (Some("guess"), signed.as_str(), fp),
        (Some("ebanx-hook-token"), forged.as_str(), fp),
        (Some("ebanx-hook-token"), "", fp),
        (Some("ebanx-hook-token"), signed.as_str(), "0000"),
    ] {
        let r = ready(svc.handle(hook(token, sig, fingerprint), T0));
        assert_eq!(r.status, 401, "{token:?} {fingerprint}: {}", body_of(&r));
    }
    assert!(seen.lock().unwrap().is_empty());
    let r = ready(svc.handle(hook(Some("ebanx-hook-token"), &signed, fp), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(body_of(&r)["applied"], 1, "{}", body_of(&r));
    let calls = seen.lock().unwrap().clone();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(calls[0].1.ends_with("/ws/query"));
    assert!(
        sqls(&sent)
            .iter()
            .any(|s| s.starts_with("update checkouts set status = 'approved'")),
        "approved from EBANX's answer"
    );
    // EBANX's answer carries the payer's details: none of them is stored or logged
    let stored_text = format!("{:?}", sent.lock().unwrap());
    let logged = logs.lock().unwrap_or_else(|p| p.into_inner()).join("\n");
    for secret in [
        "Ana Testpagadora",
        "ana.d37@example.test",
        "85351346893",
        "5511955550000",
    ] {
        assert!(
            !stored_text.contains(secret),
            "{secret} reached the database"
        );
        assert!(!logged.contains(secret), "{secret} was logged");
    }
}

const REVERSAL_INSERT: &str =
    "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref, action)";
const NO_MONEY_INSERT: &str =
    "insert into payment_events(at, checkout_id, kind, amount_cents, reason)";

#[test]
fn a_failed_renewal_debit_reverses_only_a_credited_month() {
    let failed = json!({"id": "pi_r2", "object": "payment_intent", "amount": 599,
                        "metadata": {"provider_ref": REF},
                        "last_payment_error": {"code": "payment_method_provider_decline"}});
    let plan = row("approved", "stripe", "sepa_debit", true);
    // a month never credited: not paid, nothing to reverse, the plan stays as it is
    let (svc, sent, _) = server(
        vec![("where provider = ? and provider_ref", vec![plan.clone()])],
        vec![],
    );
    let r = ready(svc.handle(
        stripe_hook("payment_intent.payment_failed", failed.clone()),
        T0,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let declined = args_of(&sent, NO_MONEY_INSERT);
    assert!(declined.contains(&"declined".to_string()), "{declined:?}");
    let all = sqls(&sent);
    assert!(
        !all.iter().any(|s| s.starts_with(REVERSAL_INSERT)),
        "an unpaid month reverses nothing: {all:#?}"
    );
    assert!(
        !all.iter()
            .any(|s| s.starts_with("update checkouts set status")),
        "the plan is not reversed for one unpaid month: {all:#?}"
    );
    // a month that was credited: its money goes back, as a SEPA return of that month - when the
    // provider's own read of the failed payment (MONEY2-1) says it did not succeed
    let (svc, sent, _) = server(
        vec![
            ("where provider = ? and provider_ref", vec![plan]),
            (
                "kind = 'paid' and provider_ref",
                vec![vec![("seen", json!(1))]],
            ),
        ],
        vec![(
            "payment_intents/pi_r2",
            200,
            intent_read("pi_r2", "requires_payment_method"),
        )],
    );
    let r = ready(svc.handle(stripe_hook("payment_intent.payment_failed", failed), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let reversal = args_of(&sent, REVERSAL_INSERT);
    assert!(
        reversal.contains(&"sepa_return".to_string()) && reversal.contains(&"599".to_string()),
        "{reversal:?}"
    );
    assert!(
        !sqls(&sent).iter().any(|s| s.starts_with(NO_MONEY_INSERT)),
        "a credited month is reversed, not declined"
    );
}

// ---- on a real SQLite (TESTREVIEW27: the guards in the SQL run) --------------------------------

/// A server with both providers on a real SQLite with control.sql, and the database.
fn sqlite_server() -> (Service<crate::sqlite_db::Sqlite>, crate::sqlite_db::Sqlite) {
    let (svc, db) = crate::sqlite_db::sqlite_service();
    let http = Api {
        answers: vec![],
        seen: Arc::default(),
    };
    let list = Providers::build(keys(), false, BASE).expect("the providers");
    (svc.with_providers(list, Some(Box::new(http))), db)
}

/// A signed Stripe event `id` of `kind` about `object`.
fn stripe_event(id: &str, kind: &str, object: Value) -> Request {
    let body = serde_json::to_vec(&json!({"id": id, "object": "event", "created": T0 - 5,
                                          "type": kind, "data": {"object": object}}))
    .unwrap();
    Request {
        headers: vec![(
            "Stripe-Signature".into(),
            stripe::sign("whsec_routes", T0, &body),
        )],
        body,
        ..post("/v1/webhook/stripe", "")
    }
}

/// Checkout `ck_routes` of [`REF`] at stripe: `status`, a monthly plan (599 cents a month) or
/// prepaid (5999), in euros, with its app's claim key (CLAIM CONTRACT v1): the claim secret
/// that opens its sealed signup.
fn checkout_row(db: &crate::sqlite_db::Sqlite, status: &str, recurring: bool) -> [u8; 32] {
    checkout_at(db, "stripe", "card", status, recurring)
}

/// [`checkout_row`] at `provider`, paid by `method` there.
fn checkout_at(
    db: &crate::sqlite_db::Sqlite,
    provider: &str,
    method: &str,
    status: &str,
    recurring: bool,
) -> [u8; 32] {
    let (months, amount) = if recurring { (1, 599) } else { (12, 5999) };
    let (secret, public) = azlin_proto::claim::generate();
    // an approved checkout was approved some time: the approval stamps its day (a restore, MONEY3-5,
    // approves again only a checkout that was)
    let approved_at = (status == "approved").then(|| azlin_proto::time::day_start(T0 - 86_400));
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency, provider, provider_ref, provider_method, recurring, claim_key, approved_at) values('ck_routes', '1TB', 'card', {months}, {amount}, 'DE', 190, '{status}', {}, 'EUR', '{provider}', '{REF}', '{method}', {}, '{}', {})",
        T0 - 86_400,
        i64::from(recurring),
        crate::claim_key_tests::row("ck_routes", &public),
        approved_at.map_or("null".to_string(), |d| d.to_string())
    ));
    secret
}

fn months_of(db: &crate::sqlite_db::Sqlite) -> Option<String> {
    db.column("select months from checkouts where id = 'ck_routes'")[0].clone()
}

fn invoice() -> Value {
    json!({"id": "in_1", "object": "invoice", "amount_paid": 599, "currency": "eur",
           "billing_reason": "subscription_cycle",
           "parent": {"subscription_details": {"subscription": "sub_1", "metadata": {"provider_ref": REF}}}})
}

/// TESTREVIEW27: the same month delivered twice (two event ids, one invoice) books one paid row
/// and one month.
#[test]
fn the_same_month_delivered_twice_books_one_paid_row() {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "approved", true);
    for (id, at) in [("evt_a", T0), ("evt_b", T0 + 60)] {
        let r = ready(svc.handle(stripe_event(id, "invoice.paid", invoice()), at));
        assert_eq!(r.status, 200, "{id}: {}", body_of(&r));
    }
    let paid = "from payment_events where kind = 'paid' and provider_ref = 'in_1'";
    assert_eq!(db.count(paid), 1);
    assert_eq!(months_of(&db).as_deref(), Some("2"), "one month more");
}

/// ARCH27 K2-17 (TESTREVIEW27 provider_routes_tests.rs:2858): two deliveries of one event at
/// once, for an effect with no key of its own - an underpaid session's decline, which no unique
/// index would stop. The other delivery's decline and its note commit between this one's "seen?"
/// read and its write: this one's note is refused by the other's, and its decline with it - one
/// decline on record - and the provider's retry is a duplicate. Before (the note after the
/// effect), both wrote their decline.
#[test]
fn k2_17_an_effect_with_no_key_of_its_own_delivered_twice_at_once_is_recorded_once() {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "pending", false);
    let day = T0.div_euclid(86_400);
    db.interleave(
        "insert into payment_events(at, checkout_id, kind, amount_cents, reason)",
        &format!(
            "insert into payment_events(at, checkout_id, kind, amount_cents, reason) values({T0}, 'ck_routes', 'declined', 0, 'charged 599 eur, not 5999 eur'); insert into webhook_events(event_id, day) values('stripe:evt_short', {day});"
        ),
    );
    let mut session = completed();
    session["amount_total"] = json!(599);
    session["currency"] = json!("eur");
    let deliver = |at: i64| {
        ready(svc.handle(
            stripe_event("evt_short", "checkout.session.completed", session.clone()),
            at,
        ))
    };
    let r = deliver(T0);
    assert!(r.status >= 500, "refused, for a retry: {}", body_of(&r));
    let declines = "from payment_events where kind = 'declined'";
    assert_eq!(db.count(declines), 1, "one decline on record");
    let r = deliver(T0 + 60);
    assert_eq!(body_of(&r)["duplicates"], 1, "{}", body_of(&r));
    assert_eq!(db.count(declines), 1);
    let status = db.column("select status from checkouts where id = 'ck_routes'");
    assert_eq!(status[0].as_deref(), Some("pending"), "nothing approved");
}

/// ARCH27 K2-17: an event's note is written in its effect's own transaction. An effect that
/// fails leaves no note (the provider's retry applies it), and one that goes in carries it.
#[test]
fn k2_17_a_failed_effect_leaves_no_note_and_the_retry_applies_it() {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "approved", true);
    db.fail_once("update checkouts set months = ?");
    let r = ready(svc.handle(stripe_event("evt_a", "invoice.paid", invoice()), T0));
    assert!(r.status >= 500, "{}", body_of(&r));
    let noted = "from webhook_events where event_id = 'stripe:evt_a'";
    assert_eq!(db.count(noted), 0, "no note without its effect");
    assert_eq!(db.count("from payment_events"), 0, "nothing of the effect");
    let r = ready(svc.handle(stripe_event("evt_a", "invoice.paid", invoice()), T0 + 60));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(body_of(&r)["applied"], 1, "{}", body_of(&r));
    assert_eq!(db.count(noted), 1, "noted with its effect");
    assert_eq!(db.count("from payment_events where kind = 'paid'"), 1);
    assert_eq!(months_of(&db).as_deref(), Some("2"));
}

/// ARCH27 K2-17, the effect with no record of its own: a recurring plan cancelled at the
/// provider, delivered twice at once. The second delivery's note is refused by the first's, and
/// its whole transaction with it: one `recurring_cancelled` event. Before (the id noted after
/// the effect), both wrote theirs.
#[test]
fn k2_17_a_second_delivery_at_once_writes_no_second_effect() {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "approved", true);
    let day = T0.div_euclid(86_400);
    db.interleave(
        "update checkouts set recurring_ended",
        &format!(
            "update checkouts set recurring_ended = {T0} where id = 'ck_routes'; insert into payment_events(at, checkout_id, kind, amount_cents, reason) values({T0}, 'ck_routes', 'recurring_cancelled', 0, 'ended at the provider'); insert into webhook_events(event_id, day) values('stripe:evt_end', {day});"
        ),
    );
    let sub = json!({"id": "sub_1", "object": "subscription", "status": "canceled",
                     "metadata": {"provider_ref": REF}});
    let r = ready(svc.handle(
        stripe_event("evt_end", "customer.subscription.deleted", sub),
        T0,
    ));
    assert!(r.status >= 500, "refused, for a retry: {}", body_of(&r));
    let ended = "from payment_events where kind = 'recurring_cancelled'";
    assert_eq!(db.count(ended), 1, "one cancellation on record");
}

/// TESTREVIEW27 (money), on Turso's SQL: a session paid with a tenth of the price approves
/// nothing - the checkout stays pending, no sale is booked, and the shortfall is on record.
#[test]
fn an_underpaid_session_leaves_its_checkout_pending() {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "pending", false);
    // a drive in the pool and a claim key: a wrong approval would hand it out (TESTREVIEW27
    // provider_routes_tests.rs:2834 - without one it failed before any handoff was written)
    pool_slot(&db);
    let mut session = completed();
    session["amount_total"] = json!(599);
    session["currency"] = json!("eur");
    let r = ready(svc.handle(
        stripe_event("evt_short", "checkout.session.completed", session),
        T0,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let status = db.column("select status from checkouts where id = 'ck_routes'");
    assert_eq!(status[0].as_deref(), Some("pending"), "not approved");
    assert_eq!(
        db.count("from payment_events where kind = 'paid'"),
        0,
        "no sale"
    );
    assert_eq!(db.count("from signup_handoff"), 0, "no drive handed out");
    assert_eq!(
        db.count("from drive_pool"),
        1,
        "the pool's drive stays in the pool"
    );
    let why = db.column("select reason from payment_events where kind = 'declined'");
    assert!(
        why.iter().flatten().any(|w| w.contains("charged 599")),
        "the shortfall on record: {why:?}"
    );
}

/// TESTREVIEW27 (provider_routes_tests.rs:1372): the hourly reconcile reads a voucher session
/// as complete but unpaid at one tick and as paid at a later one. The two reads are two events
/// (the payment's state is in the read's id), so the paid read is applied - not taken for a
/// repeat of the unpaid one for 8 days, by which time the checkout has expired with the money
/// taken.
#[test]
fn the_reconcile_takes_a_session_paid_after_an_earlier_tick_read_it_unpaid() {
    let session = |paid: &str| {
        json!({"id": "cs_a", "object": "checkout.session", "status": "complete",
               "payment_status": paid, "client_reference_id": REF, "amount_total": 5999})
    };
    let read = |paid: &str| {
        let http = Api {
            answers: vec![("checkout/sessions/cs_a", 200, session(paid))],
            seen: Arc::default(),
        };
        let list = Providers::build(keys(), false, BASE).expect("the providers");
        let p = list.get("stripe").expect("stripe");
        ready(p.adapter.fetch(&http, &p.keys, "cs_a", T0)).expect("the session read back")
    };
    let (unpaid, paid) = (read("unpaid"), read("paid"));
    assert!(unpaid.unpaid && !paid.unpaid);
    assert_ne!(unpaid.id, paid.id, "two states, two events");
    assert_eq!(read("paid").id, paid.id, "the same state is the same event");
    // as the reconcile notes them: the unpaid read noted, the paid one is no repeat of it
    let (svc, db) = sqlite_server();
    let first = format!("stripe:{}", unpaid.id);
    db.exec(&format!(
        "insert into webhook_events(event_id, day) values('{first}', {})",
        T0.div_euclid(86_400)
    ));
    let seen_again = ready(crate::payments::webhook_seen(
        &svc.db,
        &format!("stripe:{}", paid.id),
    ));
    assert_eq!(
        seen_again.ok(),
        Some(false),
        "the paid read is not a repeat"
    );
}

/// TESTREVIEW27 (payments.rs:1964): a provider's event older than the replay window is counted
/// stale and applies nothing - no id noted, no checkout touched - and one from up to 300 s ahead
/// (the provider's clock) is still taken; one further ahead is stale too. For GoCardless, whose
/// signature covers the body alone, the window is the only replay guard once the id is gone.
#[test]
fn an_event_older_than_seven_days_is_counted_stale_and_applies_nothing() {
    let approved = row("approved", "gocardless", "bacs_debit", false);
    let deliver = |at: i64| {
        // the debit's failure is read back from GoCardless before it reverses the checkout
        // (MONEY2-1): a payment that reads cancelled did not succeed
        let (svc, sent, _) = server(
            vec![(
                "where provider = ? and provider_ref",
                vec![approved.clone()],
            )],
            vec![("payments/PM1", 200, gc_payment("cancelled", None))],
        );
        let created = azlin_proto::time::rfc3339(at);
        let body = serde_json::to_vec(&json!({"events": [{
            "id": "EV_old", "created_at": created, "resource_type": "payments", "action": "cancelled",
            "links": {"payment": "PM1"}, "resource_metadata": {"provider_ref": REF}}]}))
        .unwrap();
        let hook = Request {
            headers: vec![(
                "Webhook-Signature".into(),
                gocardless::sign("gc-routes", &body),
            )],
            body,
            ..post("/v1/webhook/gocardless", "")
        };
        let r = ready(svc.handle(hook, T0));
        (r, sqls(&sent))
    };
    for (what, at) in [
        ("older than 7 days", T0 - 7 * 86_400 - 1),
        ("more than 300 s ahead", T0 + 301),
    ] {
        let (r, sql) = deliver(at);
        let body = body_of(&r);
        assert_eq!(r.status, 200, "{what}: {body}");
        assert_eq!(body["stale"], 1, "{what}: {body}");
        assert_eq!(body["applied"], 0, "{what}: {body}");
        assert!(
            !sql.iter().any(|s| s.contains("webhook_events")),
            "{what}: no id noted: {sql:#?}"
        );
        assert!(
            !sql.iter().any(|s| s.starts_with("update checkouts")
                || s.starts_with("insert into payment_events")),
            "{what}: nothing applied: {sql:#?}"
        );
    }
    // the window's own edges are inside it
    for (what, at) in [("7 days old", T0 - 7 * 86_400), ("300 s ahead", T0 + 300)] {
        let (r, _) = deliver(at);
        assert_eq!(body_of(&r)["stale"], 0, "{what}: {}", body_of(&r));
    }
}

/// TESTREVIEW27 (purchase.rs:153, out of order), on Turso's SQL: the refund's webhook arrives
/// before the payment's. The refund reverses the pending checkout; the payment then books its
/// sale - once, nothing handed out, the checkout stays reversed - and the journal books the sale
/// and its refund, which net to nothing. Before, the payment found the checkout reversed and
/// booked nothing, and the journal booked the refund of a sale it never had.
#[test]
fn a_refund_delivered_before_its_payment_ends_reversed_with_one_sale_and_one_reversal() {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "pending", false);
    // a drive in the pool: the payment of a reversed checkout must not hand it out
    pool_slot(&db);
    let refund = json!({"id": "re_1", "object": "refund", "amount": 5999, "payment_intent": "pi_w1",
                        "metadata": {"provider_ref": REF}, "status": "succeeded"});
    let r = ready(svc.handle(stripe_event("evt_refund", "refund.created", refund), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let status = || db.column("select status from checkouts where id = 'ck_routes'")[0].clone();
    assert_eq!(status().as_deref(), Some("reversed"));
    let r = ready(svc.handle(
        stripe_event("evt_paid", "checkout.session.completed", completed()),
        T0 + 60,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    // the same payment once more, as its PaymentIntent's own event: no second sale
    let pi = json!({"id": "pi_w1", "object": "payment_intent", "status": "succeeded",
                    "amount": 5999, "amount_received": 5999, "currency": "eur",
                    "metadata": {"provider_ref": REF}});
    let r = ready(svc.handle(
        stripe_event("evt_pi", "payment_intent.succeeded", pi),
        T0 + 120,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(status().as_deref(), Some("reversed"), "stays reversed");
    let paid = "from payment_events where checkout_id = 'ck_routes' and kind = 'paid'";
    assert_eq!(db.count(paid), 1, "one sale");
    let refunds = "from payment_events where checkout_id = 'ck_routes' and kind = 'refund'";
    assert_eq!(db.count(refunds), 1, "one refund");
    assert_eq!(db.count("from signup_handoff"), 0, "nothing handed out");
    assert_eq!(
        db.count("from drive_pool"),
        1,
        "the pool's drive stays in the pool"
    );
    // the books: the sale and its refund, netting to nothing
    let posted = ready(crate::tax::post(&svc.db, &Trust::Anything, T0 + 180)).expect("posted");
    assert_eq!(posted, 2);
    let kinds = db.column("select kind from tax_journal order by seq");
    assert_eq!(
        kinds,
        [Some("sale".to_string()), Some("reversal".to_string())]
    );
    let gross = db.column("select sum(gross_cents) from tax_journal");
    assert_eq!(gross[0].as_deref(), Some("0"), "the money went back");
}

// ---- K2-17 on Turso's SQL: an effect that failed is applied at the provider's retry, once ----

/// Pool drive `d_x` of the 1 TB tier in slot `p_1`, sealed by the test master on the day of
/// `T0`: the drive an approval hands out.
fn pool_slot(db: &crate::sqlite_db::Sqlite) {
    let day = T0.div_euclid(86_400);
    crate::sqlite_db::seed_drive(db, "active", crate::pool::pool_period_until(day), T0);
    db.exec("update drives set tier = '1TB' where id = 'd_x'");
    let master = azlin_proto::master::MasterKey::new(0, [7; 32]);
    let key = crate::pool::pool_key(&master);
    let sealed = crate::pool::seal_slot(&key, "p_1", "d_x", crate::sqlite_db::TOKEN);
    db.exec(&format!(
        "insert into drive_pool(rowid, slot, tier, gen, sealed, day) values(1, 'p_1', '1TB', 0, '{sealed}', {day})"
    ));
}

/// The drive the sealed signup of `ck_routes` hands to the app holding `secret`.
fn handed_out(db: &crate::sqlite_db::Sqlite, secret: &[u8; 32]) -> Value {
    let sealed = db.column("select sealed from signup_handoff where checkout_id = 'ck_routes'");
    let sealed = sealed[0].clone().expect("a sealed signup");
    let plain = azlin_proto::claim::open(
        secret,
        "ck_routes",
        &crate::claim_key_tests::sealed("ck_routes", &sealed),
    )
    .expect("it opens");
    serde_json::from_slice(&plain).expect("the signup")
}

/// TESTREVIEW27 (provider_routes_tests.rs:690), ARCH27 K2-17 with a claim key: the approval that
/// hands out a pool drive fails at its sealed signup. Nothing of it stays - the drive is in its
/// slot (the slot's claim was part of the failed transaction), no note, no sale, the checkout
/// pending with its claim key - and the provider's retry hands out one drive, books one sale and
/// spends the one slot; the next delivery is a duplicate.
/// Before, only a checkout without a claim key (approved without a drive) was redelivered.
#[test]
fn k2_17_an_approval_with_a_claim_key_that_failed_hands_out_one_drive_at_the_retry() {
    let (svc, db) = sqlite_server();
    let secret = checkout_row(&db, "pending", false);
    pool_slot(&db);
    db.fail_once("insert into signup_handoff");
    let deliver = |at: i64| {
        ready(svc.handle(
            stripe_event("evt_paid", "checkout.session.completed", completed()),
            at,
        ))
    };
    let r = deliver(T0);
    assert!(r.status >= 500, "refused, for a retry: {}", body_of(&r));
    let status = || db.column("select status from checkouts where id = 'ck_routes'")[0].clone();
    assert_eq!(status().as_deref(), Some("pending"));
    let tried = db
        .sent
        .lock()
        .unwrap()
        .iter()
        .any(|s| s.starts_with("insert into signup_handoff"));
    assert!(
        tried,
        "the approval reached its sealed signup, where it failed"
    );
    assert_eq!(db.count("from signup_handoff"), 0, "no drive handed out");
    assert_eq!(
        db.count("from webhook_events"),
        0,
        "no note without its effect"
    );
    assert_eq!(db.count("from payment_events"), 0, "no sale");
    // the slot was taken by the transaction that failed: it never left (RF24: nothing is given
    // back under a new slot)
    assert_eq!(db.count("from drive_pool"), 1, "the drive is in the pool");
    assert_eq!(
        db.count("from drive_pool where slot = 'p_1'"),
        1,
        "in the slot it was in"
    );
    assert_eq!(
        db.count("from checkouts where id = 'ck_routes' and claim_key is not null"),
        1,
        "the claim key stays for the retry"
    );
    // the provider's retry
    let r = deliver(T0 + 60);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(body_of(&r)["applied"], 1, "{}", body_of(&r));
    assert_eq!(status().as_deref(), Some("approved"));
    assert_eq!(db.count("from signup_handoff"), 1, "one drive handed out");
    assert_eq!(
        handed_out(&db, &secret)["drive"]["id"],
        "d_x",
        "the pool's drive"
    );
    assert_eq!(
        db.count("from payment_events where kind = 'paid'"),
        1,
        "one sale"
    );
    assert_eq!(db.count("from drive_pool"), 0, "its one slot spent");
    assert_eq!(
        db.count("from webhook_events where event_id = 'stripe:evt_paid'"),
        1
    );
    // the next delivery is a duplicate and hands out nothing more
    let r = deliver(T0 + 120);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(body_of(&r)["duplicates"], 1, "{}", body_of(&r));
    assert_eq!(db.count("from signup_handoff"), 1);
    assert_eq!(db.count("from payment_events where kind = 'paid'"), 1);
}

/// A Stripe refund (`re_1`) of all of `ck_routes`'s payment.
fn refund() -> Value {
    json!({"id": "re_1", "object": "refund", "amount": 5999, "payment_intent": "pi_w1",
           "metadata": {"provider_ref": REF}, "status": "succeeded"})
}

/// A Stripe dispute (`du_1`) of all of `ck_routes`'s payment: it names the PaymentIntent only,
/// which the approval linked to the checkout.
fn dispute() -> Value {
    json!({"id": "du_1", "object": "dispute", "amount": 5999, "payment_intent": "pi_w1",
           "charge": "ch_1", "currency": "eur", "reason": "fraudulent", "status": "needs_response"})
}

/// ARCH27 K2-17 for a reversal (TESTREVIEW27 provider_routes_tests.rs:690): a refund or a
/// chargeback whose write failed - at its row, or at the status after it - leaves nothing, not
/// even its note; the provider's retry records it once and reverses the checkout, and the next
/// delivery is a duplicate. Before, only approvals were redelivered in a test.
#[test]
fn k2_17_a_refund_or_a_chargeback_whose_write_failed_is_recorded_once_at_the_retry() {
    for (kind, event, object, fault) in [
        ("refund", "refund.created", refund(), REVERSAL_INSERT),
        (
            "chargeback",
            "charge.dispute.created",
            dispute(),
            "update checkouts set status = 'reversed'",
        ),
    ] {
        let (svc, db) = sqlite_server();
        checkout_row(&db, "approved", false);
        db.exec(&format!(
            "insert into provider_objects(provider, object_id, checkout_id, day) values('stripe', 'pi_w1', 'ck_routes', {})",
            T0.div_euclid(86_400)
        ));
        db.exec(&format!(
            "insert into payment_events(at, checkout_id, kind, amount_cents) values({}, 'ck_routes', 'paid', 5999)",
            T0 - 86_400
        ));
        db.fail_once(fault);
        let deliver =
            |at: i64| ready(svc.handle(stripe_event("evt_back", event, object.clone()), at));
        let r = deliver(T0);
        assert!(
            r.status >= 500,
            "{kind}: refused, for a retry: {}",
            body_of(&r)
        );
        let status = || db.column("select status from checkouts where id = 'ck_routes'")[0].clone();
        let back = format!("from payment_events where kind = '{kind}'");
        assert_eq!(db.count(&back), 0, "{kind}: nothing of the failed write");
        assert_eq!(status().as_deref(), Some("approved"), "{kind}");
        assert_eq!(db.count("from webhook_events"), 0, "{kind}: no note");
        let r = deliver(T0 + 60);
        assert_eq!(r.status, 200, "{kind}: {}", body_of(&r));
        assert_eq!(body_of(&r)["applied"], 1, "{kind}: {}", body_of(&r));
        assert_eq!(db.count(&back), 1, "{kind}: recorded once");
        assert_eq!(status().as_deref(), Some("reversed"), "{kind}");
        let r = deliver(T0 + 120);
        assert_eq!(body_of(&r)["duplicates"], 1, "{kind}: {}", body_of(&r));
        assert_eq!(db.count(&back), 1, "{kind}: still once");
    }
}

/// K2-17, a GoCardless batch on Turso's SQL (TESTREVIEW27: moved from the script, whose memory
/// of event ids kept only the note after the apply): three payments of a monthly plan confirmed
/// in one delivery, the second one's booking failed. The delivery answers 503 and GoCardless
/// sends the batch again: the first payment (noted in its own transaction) is a duplicate, the
/// second and the third are booked - each payment once, three months more.
#[test]
fn k2_17_a_gocardless_batch_whose_second_event_failed_books_each_payment_once_at_its_retry() {
    const BOOK: &str = "insert into payment_events(at, checkout_id, kind, amount_cents, vat_country, provider_ref)";
    let (svc, db) = sqlite_server();
    checkout_at(&db, "gocardless", "sepa_debit", "approved", true);
    db.fail_nth(BOOK, 2);
    let created = azlin_proto::time::rfc3339(T0 - 5);
    let events: Vec<Value> = ["PM1", "PM2", "PM3"]
        .iter()
        .map(|pm| {
            json!({"id": format!("EV_{pm}"), "created_at": created, "resource_type": "payments",
                   "action": "confirmed", "links": {"payment": pm},
                   "resource_metadata": {"provider_ref": REF}})
        })
        .collect();
    let body = serde_json::to_vec(&json!({ "events": events })).unwrap();
    let deliver = || {
        let hook = Request {
            headers: vec![(
                "Webhook-Signature".into(),
                gocardless::sign("gc-routes", &body),
            )],
            body: body.clone(),
            ..post("/v1/webhook/gocardless", "")
        };
        ready(svc.handle(hook, T0))
    };
    let paid = |pm: &str| {
        db.count(&format!(
            "from payment_events where kind = 'paid' and provider_ref = '{pm}'"
        ))
    };
    let first = deliver();
    assert_eq!(first.status, 503, "{}", body_of(&first));
    assert_eq!((paid("PM1"), paid("PM2"), paid("PM3")), (1, 0, 0));
    assert_eq!(months_of(&db).as_deref(), Some("2"));
    assert_eq!(
        db.count("from webhook_events"),
        1,
        "the first payment's note alone"
    );
    let retry = deliver();
    let reply = body_of(&retry);
    assert_eq!(
        (
            retry.status,
            reply["applied"].as_i64(),
            reply["duplicates"].as_i64()
        ),
        (200, Some(2), Some(1)),
        "{reply}"
    );
    assert_eq!(
        (paid("PM1"), paid("PM2"), paid("PM3")),
        (1, 1, 1),
        "each payment booked once"
    );
    assert_eq!(months_of(&db).as_deref(), Some("4"), "three months more");
    assert_eq!(db.count("from webhook_events"), 3);
}

/// TESTREVIEW27 (redeem_tests.rs:428), ARCH27 K2-16 for an approval. Its transaction - the
/// sealed signup, the sale, the note - went in but the answer was lost: this try's own sealed
/// signup is found, so the approval stands and its drive never goes back to the pool (where it
/// would be handed out to a second customer). A request that never arrived is as unknown to the
/// server: no drive goes back on a guess there either (a pool drive nobody holds costs little),
/// and the provider is told to send it again. Before, only the voucher's lost answer was tested.
#[test]
fn k2_16_an_approval_whose_answer_was_lost_keeps_its_drive() {
    let deliver = |svc: &Service<crate::sqlite_db::Sqlite>| {
        let event = stripe_event("evt_paid", "checkout.session.completed", completed());
        ready(svc.handle(event, T0))
    };
    let status = |db: &crate::sqlite_db::Sqlite| {
        db.column("select status from checkouts where id = 'ck_routes'")[0].clone()
    };
    // applied, its answer lost
    let (svc, db) = sqlite_server();
    let secret = checkout_row(&db, "pending", false);
    pool_slot(&db);
    db.lose_answer_once("insert into signup_handoff");
    let r = deliver(&svc);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    // the answer was lost, and the approval asked whether its own handoff went in (TESTREVIEW27
    // provider_routes_tests.rs:3203: a clean run gives the same rows)
    db.assert_spent();
    let asked = db
        .sent
        .lock()
        .unwrap()
        .iter()
        .any(|s| s.starts_with("select 1 as ours from signup_handoff"));
    assert!(asked, "the lost answer was read back");
    assert_eq!(status(&db).as_deref(), Some("approved"));
    assert_eq!(
        handed_out(&db, &secret)["drive"]["id"],
        "d_x",
        "the drive handed out"
    );
    assert_eq!(db.count("from drive_pool"), 0, "and not back in the pool");
    assert_eq!(db.count("from payment_events where kind = 'paid'"), 1);
    // never arrived
    let (svc, db) = sqlite_server();
    checkout_row(&db, "pending", false);
    pool_slot(&db);
    db.drop_request_once("insert into signup_handoff");
    let r = deliver(&svc);
    assert!(r.status >= 500, "for the provider's retry: {}", body_of(&r));
    db.assert_spent();
    assert_eq!(status(&db).as_deref(), Some("pending"));
    assert_eq!(db.count("from signup_handoff"), 0);
    // the request never arrived, so nothing of it ran - the slot's claim with it: the drive is
    // where it was, and the provider's retry picks it (RF24: no drive is given back on a guess
    // because none is taken on one)
    assert_eq!(db.count("from drive_pool"), 1, "the slot was never taken");
    assert_eq!(db.count("from webhook_events"), 0, "no note");
}

/// The development server's webhook fault the end-to-end K2-17 check arms (TESTREVIEW27
/// money.rs:87): the next delivery of the armed event type fails before its effect - nothing
/// booked, no note - and the provider's retry of that event is applied, which the fault reports
/// (`retry: applied`; the bug K2-17 fixed made it `duplicate`). A production server has no such
/// switch.
#[test]
fn the_dev_webhook_fault_fails_one_delivery_and_reports_its_retry_applied() {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "approved", true);
    let fault = |body: Value| {
        let r = ready(svc.handle(
            post("/v1/dev/fail-next-webhook-apply", &body.to_string()),
            T0,
        ));
        (r.status, body_of(&r))
    };
    assert_eq!(
        fault(json!({"event": "invoice.paid"})).0,
        404,
        "not on a production server"
    );
    svc.cfg.lock().unwrap().dev = true;
    let (status, armed) = fault(json!({"event": "invoice.paid"}));
    assert_eq!(
        (status, armed["armed"].as_str()),
        (200, Some("invoice.paid")),
        "{armed}"
    );
    let deliver = |at: i64| ready(svc.handle(stripe_event("evt_a", "invoice.paid", invoice()), at));
    let r = deliver(T0);
    assert_eq!(r.status, 503, "{}", body_of(&r));
    assert_eq!(db.count("from payment_events"), 0, "nothing booked");
    assert_eq!(db.count("from webhook_events"), 0, "no note");
    let (_, state) = fault(json!({}));
    assert_eq!(state["failed"], "stripe:evt_a", "{state}");
    assert_eq!(state["armed"], Value::Null, "{state}");
    assert_eq!(state["retry"], Value::Null, "{state}");
    let r = deliver(T0 + 2);
    assert_eq!(body_of(&r)["applied"], 1, "{}", body_of(&r));
    assert_eq!(months_of(&db).as_deref(), Some("2"));
    let (_, state) = fault(json!({}));
    assert_eq!(state["retry"], "applied", "{state}");
    // a later delivery of it is a duplicate; the report keeps what the retry was
    let r = deliver(T0 + 4);
    assert_eq!(body_of(&r)["duplicates"], 1, "{}", body_of(&r));
    assert_eq!(fault(json!({})).1["retry"], "applied");
    // the journal of the end-to-end checks: each delivery, the reference it named, its outcome
    let dev_get = |path: &str| {
        let r = ready(svc.handle(get(path, ""), T0 + 6));
        (r.status, body_of(&r))
    };
    let (status, journal) = dev_get("/v1/dev/webhooks");
    assert_eq!(status, 200, "{journal}");
    let mine: Vec<(String, String)> = journal["journal"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|e| e["key"] == "stripe:evt_a" && e["reference"] == REF)
        .map(|e| {
            let field = |k: &str| e[k].as_str().unwrap_or("").to_string();
            (field("type"), field("outcome"))
        })
        .collect();
    let paid = |o: &str| ("invoice.paid".to_string(), o.to_string());
    assert_eq!(
        mine,
        vec![paid("failed"), paid("applied"), paid("duplicate")]
    );
    // the reconcile on demand
    let r = ready(svc.handle(post("/v1/dev/reconcile", "{}"), T0 + 8));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(body_of(&r)["problems"].is_array(), "{}", body_of(&r));
    svc.cfg.lock().unwrap().dev = false;
    assert_eq!(
        dev_get("/v1/dev/webhooks").0,
        404,
        "not on a production server"
    );
    let r = ready(svc.handle(post("/v1/dev/reconcile", "{}"), T0 + 8));
    assert_eq!(r.status, 404);
}

/// A server with both providers on the SQLite database `db` (another server's, its tick state
/// its own), the providers' APIs answering `api`.
fn sqlite_server_on(
    db: &crate::sqlite_db::Sqlite,
    api: Vec<(&'static str, u16, Value)>,
) -> Service<crate::sqlite_db::Sqlite> {
    let http = Api {
        answers: api,
        seen: Arc::default(),
    };
    sqlite_server_over(db, Box::new(http))
}

/// [`sqlite_server_on`] with the providers' transport `http` of the test's own.
fn sqlite_server_over(
    db: &crate::sqlite_db::Sqlite,
    http: Box<dyn crate::providers::Http>,
) -> Service<crate::sqlite_db::Sqlite> {
    let cfg = crate::tests::service(false).config();
    let client = azlin_proto::hrana::Client::new(db.clone(), "http://127.0.0.1:1", None);
    let list = Providers::build(keys(), false, BASE).expect("the providers");
    Service::new(client, cfg).with_providers(list, Some(http))
}

/// TESTREVIEW27 (provider_routes_tests.rs:1372, :2961): the hourly reconcile, run, on Turso's
/// SQL. A Multibanco voucher's session is read as complete but unpaid at one tick and as paid an
/// hour later: the first tick approves nothing, the later one approves the checkout - one drive
/// handed out, one sale - and a third tick reading the same paid session is a repeat. Before, the
/// read's id ignored the payment's state: the paid read was taken for the unpaid one's repeat for
/// 8 days, and the checkout expired with the money taken.
#[test]
fn the_reconcile_approves_a_voucher_paid_after_an_earlier_tick_read_it_unpaid() {
    let (_, db) = sqlite_server();
    let secret = checkout_at(&db, "stripe", "multibanco", "pending", false);
    db.exec("update checkouts set provider_session = 'cs_a' where id = 'ck_routes'");
    pool_slot(&db);
    let session = |paid: &str| {
        json!({"id": "cs_a", "object": "checkout.session", "status": "complete",
               "payment_status": paid, "client_reference_id": REF, "amount_total": 5999,
               "currency": "eur"})
    };
    let tick = |paid: &str, at: i64| {
        let svc = sqlite_server_on(&db, vec![("checkout/sessions/cs_a", 200, session(paid))]);
        ready(crate::providers::routes::reconcile(&svc, at))
    };
    let status = || db.column("select status from checkouts where id = 'ck_routes'")[0].clone();
    let paid = "from payment_events where kind = 'paid'";
    let problems = tick("unpaid", T0);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(status().as_deref(), Some("pending"), "not paid yet");
    assert_eq!(db.count(paid), 0);
    assert_eq!(db.count("from webhook_events"), 1, "the unpaid read noted");
    let problems = tick("paid", T0 + 3600);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(
        status().as_deref(),
        Some("approved"),
        "the paid read approves"
    );
    assert_eq!(db.count(paid), 1, "one sale");
    assert_eq!(handed_out(&db, &secret)["drive"]["id"], "d_x", "one drive");
    // the same paid read an hour later: a repeat
    let problems = tick("paid", T0 + 7200);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(db.count(paid), 1);
    assert_eq!(db.count("from signup_handoff"), 1);
    assert_eq!(db.count("from webhook_events"), 2);
}

/// A monthly plan `id` at Stripe under `reference`, approved, debited from mandate `MD1`, its
/// PaymentIntent `pi` linked and its first month paid.
fn plan_on_md1(db: &crate::sqlite_db::Sqlite, id: &str, reference: &str, pi: &str) {
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency, provider, provider_ref, provider_method, recurring, mandate_ref) values('{id}', '1TB', 'sepa', 1, 599, 'DE', 190, 'approved', {}, 'EUR', 'stripe', '{reference}', 'sepa_debit', 1, 'MD1')",
        T0 - 40 * 86_400
    ));
    db.exec(&format!(
        "insert into provider_objects(provider, object_id, checkout_id, day) values('stripe', '{pi}', '{id}', 0); insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref) values({}, '{id}', 'paid', 599, '{pi}')",
        T0 - 40 * 86_400
    ));
}

/// TESTREVIEW27 (provider_routes_tests.rs:2660, instalment_tests.rs:254, payments.rs:1910),
/// K2-22 across checkouts on Turso's SQL: one payer's plans debited from one mandate, two of them
/// charged back once each. The second chargeback counts the first through the mandate (the join
/// across the checkouts runs) and stops the mandate; the next month the provider says was paid
/// on that mandate adds no month and is booked for the operator, and the payer's third plan on it
/// mints no period token (409 mandate_stopped, nothing counted). Before, the count and the stop were
/// scripted, and a count by checkout alone never stopped a payer who charged back each plan once.
#[test]
fn a_second_chargeback_on_a_mandate_across_two_checkouts_stops_it_and_no_month_follows() {
    let (svc, db) = sqlite_server();
    plan_on_md1(&db, "ck_a", "pr_aaaaaaaaaaaaaaaaaaaaaaaaaa", "pi_a");
    plan_on_md1(&db, "ck_b", "pr_bbbbbbbbbbbbbbbbbbbbbbbbbb", "pi_b");
    // a third plan of the payer on the mandate, never reversed: its period tokens
    plan_on_md1(&db, "ck_c", "pr_cccccccccccccccccccccccccc", "pi_c");
    let (issue_key, issue_hash) = crate::payments::new_issue_key();
    db.exec(&format!(
        "update checkouts set issue_key_hash = '{issue_hash}' where id = 'ck_c'"
    ));
    let issue = || {
        let body = json!({"checkout_id": "ck_c", "issue_key": issue_key, "key_id": "1TB/2026",
                          "blinded": [azlin_proto::b64(b"a blinded message")]});
        let r = ready(svc.handle(post("/v1/tokens/issue", &body.to_string()), T0 + 180));
        let refusal = serde_json::from_slice::<azlin_contract::IssueRefusal>(&r.body).ok();
        (r.status, refusal)
    };
    let stopped = Some(azlin_contract::IssueRefusal::MandateStopped);
    assert_ne!(issue().1, stopped, "a running mandate is not stopped");
    let dispute = |id: &str, pi: &str| {
        json!({"id": id, "object": "dispute", "amount": 599, "payment_intent": pi,
               "currency": "eur", "reason": "fraudulent", "status": "needs_response"})
    };
    let action = |checkout: &str| {
        db.column(&format!(
            "select action from payment_events where checkout_id = '{checkout}' and kind = 'chargeback'"
        ))
    };
    let r = ready(svc.handle(
        stripe_event(
            "evt_du_a",
            "charge.dispute.created",
            dispute("du_a", "pi_a"),
        ),
        T0,
    ));
    assert_eq!(body_of(&r)["applied"], 1, "{}", body_of(&r));
    assert_eq!(
        action("ck_a"),
        vec![None],
        "the first stays open for the operator"
    );
    let r = ready(svc.handle(
        stripe_event(
            "evt_du_b",
            "charge.dispute.created",
            dispute("du_b", "pi_b"),
        ),
        T0 + 60,
    ));
    assert_eq!(body_of(&r)["applied"], 1, "{}", body_of(&r));
    assert_eq!(
        action("ck_b"),
        vec![Some(crate::payments::STOP_MANDATE.to_string())],
        "the second on the mandate stops it"
    );
    // the next month of the other plan, paid at the provider: no month added, and the money the
    // provider took is booked for the operator (REVIEW28-delta MONEY-APPS-7: it was answered
    // "declined" with an amount of 0, and the money was booked nowhere)
    let month = json!({"id": "in_b2", "object": "invoice", "amount_paid": 599, "currency": "eur",
                       "billing_reason": "subscription_cycle",
                       "parent": {"subscription_details": {"subscription": "sub_b",
                                  "metadata": {"provider_ref": "pr_bbbbbbbbbbbbbbbbbbbbbbbbbb"}}}});
    let r = ready(svc.handle(stripe_event("evt_in_b2", "invoice.paid", month), T0 + 120));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let months = db.column("select months from checkouts where id = 'ck_b'");
    assert_eq!(months[0].as_deref(), Some("1"), "no month added");
    let booked = db.column(
        "select action from payment_events where checkout_id = 'ck_b' and kind = 'paid' and provider_ref = 'in_b2'",
    );
    assert_eq!(
        booked,
        vec![Some(Late::Period.as_str().to_string())],
        "the month is booked for refund, not counted"
    );
    assert_eq!(
        db.count("from payment_events where checkout_id = 'ck_b' and kind = 'declined'"),
        0,
        "no amount-0 decline for money that was taken"
    );
    // and the payer's other plan on the stopped mandate mints no period token, counting none
    assert_eq!(issue(), (409, stopped), "no token on a stopped mandate");
    let issued = db.column("select tokens_issued from checkouts where id = 'ck_c'");
    assert_eq!(issued[0].as_deref(), Some("0"), "nothing counted");
}

/// A payer charged back two plans on one mandate, and the mandate is stopped. Then somebody deletes the rows of the two
/// chargebacks. The stop is noted in the other database too, so the payer's third plan still gets no month.
#[test]
fn a_stopped_mandate_stays_stopped_without_its_events() {
    let (svc, db) = sqlite_server();
    let plans = [
        ("ck_a", "pr_aaaaaaaaaaaaaaaaaaaaaaaaaa", "pi_a"),
        ("ck_b", "pr_bbbbbbbbbbbbbbbbbbbbbbbbbb", "pi_b"),
        ("ck_c", "pr_cccccccccccccccccccccccccc", "pi_c"),
    ];
    for (id, reference, pi) in plans {
        plan_on_md1(&db, id, reference, pi);
    }
    let (issue_key, issue_hash) = crate::payments::new_issue_key();
    db.exec(&format!(
        "update checkouts set issue_key_hash = '{issue_hash}' where id = 'ck_c'"
    ));
    let issue = |now| {
        let body = json!({"checkout_id": "ck_c", "issue_key": issue_key, "key_id": "1TB/2026",
                          "blinded": [azlin_proto::b64(b"a blinded message")]});
        let r = ready(svc.handle(post("/v1/tokens/issue", &body.to_string()), now));
        serde_json::from_slice::<azlin_contract::IssueRefusal>(&r.body).ok()
    };
    let stopped = Some(azlin_contract::IssueRefusal::MandateStopped);
    for (n, (id, pi)) in [("du_a", "pi_a"), ("du_b", "pi_b")].into_iter().enumerate() {
        assert_ne!(issue(T0), stopped, "one chargeback stops no mandate");
        let dispute = json!({"id": id, "object": "dispute", "amount": 599, "payment_intent": pi,
                             "currency": "eur", "reason": "fraudulent", "status": "needs_response"});
        let event = stripe_event(&format!("evt_{n}"), "charge.dispute.created", dispute);
        let r = ready(svc.handle(event, T0));
        assert_eq!(body_of(&r)["applied"], 1, "{}", body_of(&r));
    }
    assert_eq!(issue(T0 + 60), stopped);
    db.exec("delete from payment_events");
    assert_eq!(
        issue(T0 + 120),
        stopped,
        "the events are gone, the note is not"
    );
    assert_eq!(
        db.column("select tokens_issued from checkouts where id = 'ck_c'"),
        vec![Some("0".to_string())]
    );
    // the note does not say whose mandate it is
    assert_eq!(db.tables_holding("MD1"), vec!["checkouts".to_string()]);
}

/// MONEY5-7 (the old code: `mandate_stopped` read every event that carried the stop word, a reversal
/// a correction answers included, so the stop a dispute the merchant won - or a refund that failed -
/// had carried stayed for good: every month of every checkout on the mandate refused with a final
/// word, every new payment declined, and no command lifts it). Two plans of one payer's mandate `MD1`
/// are charged back once each; the second chargeback is a repeat and stops the mandate, and the
/// payer's prepaid year on it is refused its month 2 (`mandate_stopped`). The merchant wins the
/// SECOND dispute (`charge.dispute.closed`, won): that reversal did not stand and the stop it carried
/// goes with it - the same ask now gets its month, counted once. The control: where the FIRST
/// dispute is the one won, the stop sits on the second chargeback, which stands, and the mandate
/// stays stopped (a restore lifts the stop of its own reversal and no other). Entered through the
/// provider's webhook and the issue route.
#[test]
fn x_delta_money5_7_a_mandate_whose_stopping_reversal_was_restored_runs_again_and_gets_its_next_month(
) {
    let dispute = |id: &str, pi: &str, status: &str| {
        json!({"id": id, "object": "dispute", "amount": 599, "payment_intent": pi,
               "currency": "eur", "reason": "fraudulent", "status": status})
    };
    // the payer's two plans charged back once each, and a prepaid year on the mandate (month 1
    // issued 40 days ago, month 2 due); the second chargeback stops the mandate
    let stopped_mandate = || {
        let (svc, db) = sqlite_server();
        plan_on_md1(&db, "ck_a", "pr_aaaaaaaaaaaaaaaaaaaaaaaaaa", "pi_a");
        plan_on_md1(&db, "ck_b", "pr_bbbbbbbbbbbbbbbbbbbbbbbbbb", "pi_b");
        let day = azlin_proto::time::day_start(T0 - 40 * 86_400);
        // approved before they were reversed: a restore approves again only such a checkout
        db.exec(&format!(
            "update checkouts set approved_at = {day} where id in ('ck_a', 'ck_b')"
        ));
        let (issue_key, issue_hash) = crate::payments::new_issue_key();
        db.exec(&format!(
            "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, approved_at, tokens_issued, currency, provider, provider_ref, provider_method, recurring, mandate_ref, issue_key_hash) values('ck_c', '1TB', 'sepa', 12, 5999, 'DE', 190, 'approved', {day}, {day}, 1, 'EUR', 'stripe', 'pr_cccccccccccccccccccccccccc', 'sepa_debit', 0, 'MD1', '{issue_hash}')"
        ));
        for (event, du, pi, at) in [
            ("evt_du_a", "du_a", "pi_a", T0),
            ("evt_du_b", "du_b", "pi_b", T0 + 60),
        ] {
            let r = ready(svc.handle(
                stripe_event(
                    event,
                    "charge.dispute.created",
                    dispute(du, pi, "needs_response"),
                ),
                at,
            ));
            assert_eq!(body_of(&r)["applied"], 1, "{}", body_of(&r));
        }
        assert_eq!(
            db.column("select action from payment_events where checkout_id = 'ck_b' and kind = 'chargeback'"),
            vec![Some(crate::payments::STOP_MANDATE.to_string())],
            "setup: the second chargeback on the mandate stops it"
        );
        svc.cfg.lock().unwrap().year = 2026;
        let issuer = crate::blind::Issuer::generate_dev().expect("an issuer key");
        let pem = issuer.public_pem().expect("a pem");
        svc.state
            .lock()
            .unwrap()
            .issuer_keys
            .insert("1TB/2026".into(), issuer);
        (svc, db, pem, issue_key)
    };
    let issue = |svc: &Service<crate::sqlite_db::Sqlite>, pem: &str, key: &str, at: i64| {
        let (_, blinded) = crate::blind::client_blind(pem, "1TB", 2026).expect("blinded");
        let body = json!({"checkout_id": "ck_c", "issue_key": key, "key_id": "1TB/2026",
                          "blinded": [blinded]});
        ready(svc.handle(post("/v1/tokens/issue", &body.to_string()), at))
    };
    let refusal =
        |r: &crate::Response| serde_json::from_slice::<azlin_contract::IssueRefusal>(&r.body).ok();
    let issued = |db: &crate::sqlite_db::Sqlite| {
        db.column("select tokens_issued from checkouts where id = 'ck_c'")[0].clone()
    };
    let stopped = Some(azlin_contract::IssueRefusal::MandateStopped);

    // the second dispute is won: the stop it carried goes with it
    let (svc, db, pem, key) = stopped_mandate();
    let r = issue(&svc, &pem, &key, T0 + 90);
    assert_eq!(
        (r.status, refusal(&r)),
        (409, stopped.clone()),
        "setup: stopped"
    );
    assert_eq!(issued(&db).as_deref(), Some("1"), "nothing counted");
    let r = ready(svc.handle(
        stripe_event(
            "evt_du_b_won",
            "charge.dispute.closed",
            dispute("du_b", "pi_b", "won"),
        ),
        T0 + 120,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        db.column("select status from checkouts where id = 'ck_b'")[0].as_deref(),
        Some("approved"),
        "the dispute the merchant won left its checkout reversed"
    );
    let r = issue(&svc, &pem, &key, T0 + 150);
    assert_eq!(
        (r.status, refusal(&r)),
        (200, None),
        "the mandate is still stopped by a reversal that did not stand: {}",
        body_of(&r)
    );
    assert_eq!(
        body_of(&r)["blind_signatures"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(
        issued(&db).as_deref(),
        Some("2"),
        "the month is counted once"
    );

    // the control: the FIRST dispute won - the stop sits on the second, which stands
    let (svc, db, pem, key) = stopped_mandate();
    let r = ready(svc.handle(
        stripe_event(
            "evt_du_a_won",
            "charge.dispute.closed",
            dispute("du_a", "pi_a", "won"),
        ),
        T0 + 120,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let r = issue(&svc, &pem, &key, T0 + 150);
    assert_eq!(
        (r.status, refusal(&r)),
        (409, stopped),
        "a stop on a reversal that stands is lifted by nothing else: {}",
        body_of(&r)
    );
    assert_eq!(issued(&db).as_deref(), Some("1"), "nothing counted");
}

/// TESTREVIEW27 (time.rs:160): a provider's event stamped in its local time is as old as it is.
/// GoCardless's payment confirmed an hour ago, written at +02:00, is fresh and books its month.
/// Before, the offset was dropped: the event read as an hour ahead - past the 300 s a provider's
/// clock may run ahead - and was refused as stale, the month never booked.
#[test]
fn an_event_stamped_with_an_offset_is_as_old_as_it_is() {
    let (svc, db) = sqlite_server();
    checkout_at(&db, "gocardless", "sepa_debit", "approved", true);
    // an hour before T0, as a clock two hours east of UTC writes it
    let (y, m, d, hh, mm, ss) = azlin_proto::time::parts(T0 - 3600 + 7200);
    let created = format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}.000+02:00");
    let body = serde_json::to_vec(&json!({"events": [{
        "id": "EV_PM1", "created_at": created, "resource_type": "payments", "action": "confirmed",
        "links": {"payment": "PM1"}, "resource_metadata": {"provider_ref": REF}}]}))
    .unwrap();
    let hook = Request {
        headers: vec![(
            "Webhook-Signature".into(),
            gocardless::sign("gc-routes", &body),
        )],
        body,
        ..post("/v1/webhook/gocardless", "")
    };
    let r = ready(svc.handle(hook, T0));
    let answer = body_of(&r);
    assert_eq!(r.status, 200, "{answer}");
    assert_eq!(
        (answer["stale"].as_i64(), answer["applied"].as_i64()),
        (Some(0), Some(1)),
        "{answer}"
    );
    assert_eq!(months_of(&db).as_deref(), Some("2"), "its month booked");
}

/// TESTREVIEW27 (provider_tests.rs:375, existing): a webhook body signed for one provider and
/// posted to another provider's route is refused with that route's own status (GoCardless 498,
/// Stripe 401), and so is a GoCardless delivery whose header is missing, empty or cut short -
/// each with nothing recorded on Turso's SQL: no event id, no payment, no month.
#[test]
fn a_webhook_signed_for_another_provider_or_without_its_whole_header_records_nothing() {
    let (svc, db) = sqlite_server();
    checkout_at(&db, "gocardless", "sepa_debit", "approved", true);
    let created = azlin_proto::time::rfc3339(T0 - 5);
    let gc_body = serde_json::to_vec(&json!({"events": [{
        "id": "EV_PM1", "created_at": created, "resource_type": "payments", "action": "confirmed",
        "links": {"payment": "PM1"}, "resource_metadata": {"provider_ref": REF}}]}))
    .unwrap();
    let gc_signature = gocardless::sign("gc-routes", &gc_body);
    let to = |path: &str, header: Option<(&str, String)>, body: &[u8]| Request {
        headers: header
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
        body: body.to_vec(),
        ..post(path, "")
    };
    let stripe_body = serde_json::to_vec(&json!({"id": "evt_x", "object": "event",
        "created": T0 - 5, "type": "invoice.paid", "data": {"object": invoice()}}))
    .unwrap();
    let stripe_signature = stripe::sign("whsec_routes", T0, &stripe_body);
    let half = gc_signature[..gc_signature.len() / 2].to_string();
    let cases = [
        (
            "Stripe's signature at GoCardless's route",
            to(
                "/v1/webhook/gocardless",
                Some(("Webhook-Signature", stripe_signature.clone())),
                &stripe_body,
            ),
            498,
        ),
        (
            "GoCardless's signature at Stripe's route",
            to(
                "/v1/webhook/stripe",
                Some(("Stripe-Signature", gc_signature.clone())),
                &gc_body,
            ),
            401,
        ),
        (
            "no header",
            to("/v1/webhook/gocardless", None, &gc_body),
            498,
        ),
        (
            "an empty header",
            to(
                "/v1/webhook/gocardless",
                Some(("Webhook-Signature", String::new())),
                &gc_body,
            ),
            498,
        ),
        (
            "a header cut short",
            to(
                "/v1/webhook/gocardless",
                Some(("Webhook-Signature", half)),
                &gc_body,
            ),
            498,
        ),
    ];
    for (what, req, status) in cases {
        let r = ready(svc.handle(req, T0));
        assert_eq!(r.status, status, "{what}: {}", body_of(&r));
        assert_eq!(body_of(&r)["error"], "bad_signature", "{what}");
        assert_eq!(db.count("from webhook_events"), 0, "{what}: no event id");
        assert_eq!(db.count("from payment_events"), 0, "{what}: no payment");
        assert_eq!(months_of(&db).as_deref(), Some("1"), "{what}: no month");
    }
    // the control: the same GoCardless delivery, whole, books its month
    let r = ready(svc.handle(
        to(
            "/v1/webhook/gocardless",
            Some(("Webhook-Signature", gc_signature)),
            &gc_body,
        ),
        T0,
    ));
    assert_eq!(body_of(&r)["applied"], 1, "{}", body_of(&r));
    assert_eq!(months_of(&db).as_deref(), Some("2"));
}

// ---- the once-tests on Turso's SQL (TESTREVIEW27 lib.rs:1500: moved off the script) ----------

/// A signed Stripe event approves the checkout its reference names, once: delivered again (the
/// provider's retry), one approval, one drive handed out, one sale, one note; the session and its
/// PaymentIntent linked to the checkout; the payer's email stored in no table. The script
/// checked the statements one delivery sent; here the rows two deliveries left.
#[test]
fn a_signed_stripe_event_approves_the_checkout_its_reference_names_once() {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "pending", false);
    pool_slot(&db);
    for at in [T0, T0 + 60] {
        let r = ready(svc.handle(
            stripe_event("evt_w1", "checkout.session.completed", completed()),
            at,
        ));
        assert_eq!(r.status, 200, "{}", body_of(&r));
    }
    let status = db.column("select status from checkouts where id = 'ck_routes'");
    assert_eq!(status[0].as_deref(), Some("approved"));
    assert_eq!(
        db.count("from payment_events where kind = 'paid'"),
        1,
        "one sale"
    );
    assert_eq!(db.count("from signup_handoff"), 1, "one drive handed out");
    assert_eq!(db.count("from drive_pool"), 0);
    assert_eq!(
        db.count("from webhook_events where event_id = 'stripe:evt_w1'"),
        1,
        "noted once"
    );
    assert!(
        db.count("from provider_objects where checkout_id = 'ck_routes' and object_id in ('cs_a', 'pi_w1')") >= 1,
        "the session or its PaymentIntent linked"
    );
    assert_eq!(
        db.tables_holding("payer@example.com"),
        Vec::<String>::new(),
        "nothing of the payer is stored"
    );
}

/// An event noted before changes nothing: answered as a duplicate, and not one row of the
/// database changes - no link, no mandate, no tax evidence, no note.
#[test]
fn an_event_seen_before_changes_nothing() {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "pending", false);
    db.exec(&format!(
        "insert into webhook_events(event_id, day) values('stripe:evt_w1', {})",
        T0.div_euclid(86_400)
    ));
    let before = db.changes();
    let r = ready(svc.handle(
        stripe_event("evt_w1", "checkout.session.completed", completed()),
        T0,
    ));
    let body = body_of(&r);
    assert_eq!(
        (r.status, body["duplicates"].as_i64()),
        (200, Some(1)),
        "{body}"
    );
    assert_eq!(db.changes(), before, "a seen event wrote");
    let status = db.column("select status from checkouts where id = 'ck_routes'");
    assert_eq!(status[0].as_deref(), Some("pending"));
}

/// A refund the operator asked for (`azctl payments refund`) is handled at once - its own
/// decision, never a repeat - so it stops no mandate though the checkout was reversed before;
/// the same refund nobody asked for is the repeat that stops it (the control).
#[test]
fn a_refund_the_operator_asked_for_is_handled_at_once_and_stops_no_mandate() {
    let action = |asked: bool| {
        let (svc, db) = sqlite_server();
        checkout_row(&db, "approved", false);
        // an earlier reversal of the same checkout: a repeat would stop its mandate
        db.exec(&format!(
            "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref) values({}, 'ck_routes', 'chargeback', 1000, 'du_0')",
            T0 - 86_400
        ));
        if asked {
            db.exec(&format!(
                "insert into refund_requests(checkout_id, payment, cents, day) values('ck_routes', 'pi_w1', 5999, {})",
                T0.div_euclid(86_400)
            ));
        }
        let r = ready(svc.handle(stripe_event("evt_re", "refund.created", refund()), T0));
        assert_eq!(r.status, 200, "{}", body_of(&r));
        let refunds = db.column("select action from payment_events where kind = 'refund'");
        assert_eq!(refunds.len(), 1, "one refund recorded: {refunds:?}");
        refunds[0].clone().unwrap_or_default()
    };
    assert_eq!(
        action(true),
        crate::payments::REFUNDED_ON_REQUEST,
        "handled, not open, no stop"
    );
    assert_eq!(
        action(false),
        crate::payments::STOP_MANDATE,
        "the control: a repeat nobody asked for stops the mandate"
    );
}

/// A dispute finds its checkout through the PaymentIntent the approval linked and reverses it,
/// once: the same dispute from another event (a read-back) records nothing again.
#[test]
fn a_dispute_finds_its_checkout_through_the_payment_intent_and_reverses_it_once() {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "approved", false);
    db.exec(&format!(
        "insert into provider_objects(provider, object_id, checkout_id, day) values('stripe', 'pi_w1', 'ck_routes', {})",
        T0.div_euclid(86_400)
    ));
    for (event, at) in [("evt_du", T0), ("evt_du_read_back", T0 + 60)] {
        let r = ready(svc.handle(stripe_event(event, "charge.dispute.created", dispute()), at));
        assert_eq!(r.status, 200, "{event}: {}", body_of(&r));
    }
    assert_eq!(
        db.count("from payment_events where kind = 'chargeback' and provider_ref = 'du_1'"),
        1,
        "reversed once"
    );
    let status = db.column("select status from checkouts where id = 'ck_routes'");
    assert_eq!(status[0].as_deref(), Some("reversed"));
}

/// An abandon whose answer was lost, asked again with its key, gets its first answer - the
/// provider not asked again, the checkout not written again.
#[test]
fn an_abandon_asked_again_with_its_key_gets_its_first_answer() {
    use crate::grant_tests::{keyed, KEY};
    let (_, db) = sqlite_server();
    checkout_row(&db, "pending", false);
    db.exec(
        "update checkouts set provider_session = 'cs_a', claim_key = null where id = 'ck_routes'",
    );
    let seen: Seen = Arc::default();
    let http = Api {
        answers: vec![(
            "cs_a/expire",
            200,
            json!({"id": "cs_a", "status": "expired"}),
        )],
        seen: seen.clone(),
    };
    let cfg = crate::tests::service(false).config();
    let client = azlin_proto::hrana::Client::new(db.clone(), "http://127.0.0.1:1", None);
    let list = Providers::build(keys(), false, BASE).expect("the providers");
    let svc = Service::new(client, cfg).with_providers(list, Some(Box::new(http)));
    let abandon = || keyed(post("/v1/checkout/ck_routes/abandon", "{}"), KEY);
    let r = ready(svc.handle(abandon(), T0));
    let first = body_of(&r);
    assert_eq!(
        (r.status, first["status"].as_str()),
        (200, Some("expired")),
        "{first}"
    );
    assert_eq!(
        db.count("from idempotent_answers"),
        1,
        "the answer kept with the expiry"
    );
    let asked = seen.lock().unwrap().len();
    let before = db.changes();
    let r = ready(svc.handle(abandon(), T0 + 60));
    assert_eq!((r.status, body_of(&r)), (200, first));
    assert_eq!(seen.lock().unwrap().len(), asked, "no provider asked again");
    assert_eq!(db.changes(), before, "nothing written again");
}

// ---- K5: a failed read is never a default (OUTCOME27, TESTREVIEW27) -----------------------------

/// [`server`] whose database refuses every statement containing one of `fail`, and what took
/// effect there.
fn server_failing(
    more: Vec<(&'static str, Vec<Row>)>,
    api: Vec<(&'static str, u16, Value)>,
    fail: Vec<&'static str>,
) -> (Service<Scripted>, Arc<Mutex<Vec<String>>>, Seen) {
    let mut answers = more;
    answers.extend(priced_answers(&[(decided(1, 0), true)]));
    let (svc, _, _, applied) = crate::tests::scripted_failing(answers, fail);
    {
        let mut cfg = svc.cfg.lock().unwrap();
        let year = cfg.year;
        for id in crate::tiers::known_tier_ids() {
            cfg.issuer_keys
                .insert(format!("{id}/{year}"), "a key".into());
        }
    }
    let svc = svc.with_prices(crate::price_tests::prices_cfg());
    let seen: Seen = Arc::default();
    let http = Api {
        answers: api,
        seen: seen.clone(),
    };
    let list = Providers::build(keys(), false, BASE).expect("the providers");
    (
        svc.with_providers(list, Some(Box::new(http))),
        applied,
        seen,
    )
}

/// K5 (routes.rs apply): a dispute whose PaymentIntent cannot be read now (Stripe answers 503)
/// is no event "for no checkout of ours". Before the fix the failed read was skipped, the event
/// answered 200 as unknown and was kept, and the chargeback was never booked. Now the webhook
/// fails, so Stripe sends it again.
#[test]
fn a_dispute_whose_payment_intent_read_fails_is_retried_not_dropped() {
    let dispute = json!({"id": "du_1", "object": "dispute", "amount": 5999, "charge": "ch_1",
                         "payment_intent": "pi_w1", "reason": "fraudulent"});
    let (svc, sent, seen) = server(vec![], vec![("payment_intents/pi_w1", 503, json!({}))]);
    let r = ready(svc.handle(stripe_hook("charge.dispute.created", dispute), T0));
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .any(|(_, url, _)| url.contains("payment_intents/pi_w1")),
        "setup: the PaymentIntent was asked for and did not answer (the fault fired)"
    );
    assert!(
        r.status >= 500,
        "K5: a dispute whose PaymentIntent read failed is answered {} (kept as unknown): {}",
        r.status,
        body_of(&r)
    );
    assert!(
        args_of(
            &sent,
            "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref, action)"
        )
        .is_empty(),
        "nothing is booked from a guess"
    );
}

/// K5-11 at the webhook: the operator's own refund is told apart from a customer's reversal by
/// a `refund_requests` read. When that read fails, the webhook fails and nothing is booked; before
/// the fix the refund was booked as a customer reversal, and after an earlier one the mandate was
/// stopped.
#[test]
fn a_refund_requests_read_error_fails_the_webhook_and_records_no_reversal() {
    let approved = row("approved", "stripe", "card", false);
    let refund = json!({"id": "re_1", "object": "refund", "amount": 5999, "payment_intent": "pi_w1",
                        "metadata": {"provider_ref": REF}, "status": "succeeded"});
    let (svc, applied, _) = server_failing(
        vec![
            (
                "where provider = ? and provider_ref",
                vec![approved.clone()],
            ),
            ("from provider_objects po join checkouts", vec![approved]),
            (
                "select count(*) as n from payment_events pe join checkouts",
                vec![vec![("n", json!(1))]],
            ),
        ],
        vec![],
        vec!["from refund_requests"],
    );
    let r = ready(svc.handle(stripe_hook("refund.created", refund), T0));
    assert!(
        r.status >= 500,
        "K5-11: a refund whose refund_requests read failed is answered {}: {}",
        r.status,
        body_of(&r)
    );
    let applied = applied.lock().unwrap().clone();
    assert!(
        !applied
            .iter()
            .any(|s| s.contains("insert into payment_events")),
        "K5-11: the refund was booked as a customer reversal: {applied:#?}"
    );
}

/// A GoCardless refund event (refunds.created) carries no amount: the refund's record is read
/// for it. K5: a read that gives none (404) books nothing at the checkout's whole price, which
/// reversed the checkout for a partial refund; a read that answers books what it says.
#[test]
fn a_gocardless_refund_is_booked_with_the_amount_read_back() {
    let approved = row_in("approved", "gocardless", "sepa_debit", false, "EUR", 4999);
    let hook = || {
        let created = azlin_proto::time::rfc3339(T0 - 5);
        let body = serde_json::to_vec(&json!({"events": [{
            "id": "EV_refund", "created_at": created, "resource_type": "refunds", "action": "created",
            "links": {"refund": "RF1", "payment": "PM1"}, "resource_metadata": {"provider_ref": REF},
            "details": {"cause": "refund_created"}}]}))
        .unwrap();
        Request {
            headers: vec![(
                "Webhook-Signature".into(),
                gocardless::sign("gc-routes", &body),
            )],
            body,
            ..post("/v1/webhook/gocardless", "")
        }
    };
    let rf = json!({"refunds": {"id": "RF1", "amount": 1000, "currency": "EUR",
                                "created_at": azlin_proto::time::rfc3339(T0 - 30),
                                "links": {"payment": "PM1"}, "metadata": {"provider_ref": REF}}});
    let answers = || {
        vec![
            (
                "where provider = ? and provider_ref",
                vec![approved.clone()],
            ),
            (
                "from provider_objects po join checkouts",
                vec![approved.clone()],
            ),
        ]
    };
    let (svc, sent, seen) = server(answers(), vec![("refunds/RF1", 200, rf)]);
    let r = ready(svc.handle(hook(), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .any(|(_, u, _)| u.contains("refunds/RF1")),
        "setup: the refund's record is read"
    );
    let booked = args_of(
        &sent,
        "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref, action)",
    );
    assert!(
        booked.contains(&"1000".to_string()) && !booked.contains(&"4999".to_string()),
        "the refund is booked with the amount read back: {booked:?}"
    );
    // the record does not read: nothing is booked, least of all the whole price
    let (svc, sent, _) = server(
        answers(),
        vec![("refunds/RF1", 404, json!({"error": {"code": 404}}))],
    );
    let r = ready(svc.handle(hook(), T0));
    assert!(
        r.status >= 500,
        "K5: an unread refund amount is answered {}: {}",
        r.status,
        body_of(&r)
    );
    assert!(
        args_of(
            &sent,
            "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref, action)"
        )
        .is_empty(),
        "K5: a refund whose amount was not read is booked (at the whole price)"
    );
}

/// K5 (TESTREVIEW27): money that arrives for a checkout the reconcile expired (a transfer or a
/// voucher paid late) is booked for the operator to refund or approve. Before the fix the Paid
/// branch approved only a pending checkout and answered "settled" with nothing written: the money
/// was taken and nothing booked. A second event for the same money books nothing more.
#[test]
fn a_payment_arriving_after_its_checkout_expired_is_booked_for_refund() {
    let expired = row("expired", "stripe", "customer_balance", false);
    let intent = json!({"id": "pi_w1", "object": "payment_intent", "amount": 5999,
                        "status": "succeeded", "metadata": {"provider_ref": REF}});
    let (svc, sent, _) = server(
        vec![("where provider = ? and provider_ref", vec![expired])],
        vec![],
    );
    let r = ready(svc.handle(stripe_hook("payment_intent.succeeded", intent), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let booked = args_of(
        &sent,
        "insert into payment_events(at, checkout_id, kind, amount_cents, vat_country, provider_ref, action)",
    );
    assert!(
        booked.contains(&"5999".to_string()),
        "K5: money for an expired checkout was answered settled and booked nowhere: {booked:?}"
    );
    assert!(
        booked.iter().any(|a| a == Late::Payment.as_str()),
        "the event tells the operator to refund or approve it: {booked:?}"
    );
    assert!(
        !sqls(&sent)
            .iter()
            .any(|s| s.starts_with("update checkouts set status = 'approved'")),
        "an expired checkout is not approved behind the operator's back"
    );
}

// ---- REVIEW28 T1-1: a surface switch must not close the checkout it switches ----

/// Stripe's `checkout.session.expired` object for session `id` of the checkout [`REF`].
fn session_expired(id: &str) -> Value {
    json!({"id": id, "object": "checkout.session", "client_reference_id": REF,
           "metadata": {"provider_ref": REF}, "status": "expired"})
}

/// The session the stored checkout `ck_routes` is on.
fn session_of(db: &crate::sqlite_db::Sqlite) -> Option<String> {
    db.column("select provider_session from checkouts where id = 'ck_routes'")[0].clone()
}

/// The status of the stored checkout `ck_routes`.
fn status_of(db: &crate::sqlite_db::Sqlite) -> Option<String> {
    db.column("select status from checkouts where id = 'ck_routes'")[0].clone()
}

/// A pending prepaid Stripe card checkout on session `cs_a`, a drive in the pool, switched to its
/// page by the app: it is on `cs_b` now. The server, the database and the app's claim secret.
fn switched_to_cs_b() -> (
    Service<crate::sqlite_db::Sqlite>,
    crate::sqlite_db::Sqlite,
    [u8; 32],
) {
    switched_between("cs_a", "cs_b")
}

/// [`switched_to_cs_b`] for any two session ids: the checkout is on `old`, the app switches it to
/// its page, Stripe makes `new` and expires `old` (REVIEW28-delta MONEY-APPS-2 runs it with the 66
/// characters Stripe's session ids have).
fn switched_between(
    old: &'static str,
    new: &'static str,
) -> (
    Service<crate::sqlite_db::Sqlite>,
    crate::sqlite_db::Sqlite,
    [u8; 32],
) {
    let db = crate::sqlite_db::Sqlite::new();
    let secret = checkout_at(&db, "stripe", "card", "pending", false);
    db.exec(&format!(
        "update checkouts set provider_session = '{old}' where id = 'ck_routes'"
    ));
    pool_slot(&db);
    let svc = sqlite_server_on(
        &db,
        vec![
            ("/expire", 200, json!({"id": old, "status": "expired"})),
            (
                "checkout/sessions",
                200,
                json!({"id": new, "url": format!("https://checkout.stripe.com/c/pay/{new}")}),
            ),
        ],
    );
    let r = ready(svc.handle(
        post("/v1/checkout/ck_routes/surface", r#"{"kind": "page"}"#),
        T0,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(session_of(&db).as_deref(), Some(new));
    (svc, db, secret)
}

/// REVIEW28 T1-1 (the checkout of a customer who pays anyway): a surface switch expires the
/// session it replaces, and Stripe sends `checkout.session.expired` for it. The event names the
/// checkout (both sessions carry its reference), and it used to close it: the live replacement
/// session could still be paid, the app dropped its claim key at the "expired" answer, and the
/// payer was charged with no drive. An expiry now closes a checkout only on the session the
/// checkout is on; a payment on the replacement approves it and the app opens its drive.
#[test]
fn t1_1_the_expiry_of_a_session_a_switch_replaced_does_not_close_the_checkout() {
    let (svc, db, secret) = switched_to_cs_b();
    let r = ready(svc.handle(
        stripe_event(
            "evt_exp_a",
            "checkout.session.expired",
            session_expired("cs_a"),
        ),
        T0 + 2,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("pending"),
        "the checkout lives on cs_b"
    );
    // the event was taken: its redelivery is a duplicate, not a second try
    let again = ready(svc.handle(
        stripe_event(
            "evt_exp_a",
            "checkout.session.expired",
            session_expired("cs_a"),
        ),
        T0 + 3,
    ));
    assert_eq!(body_of(&again)["duplicates"], 1, "{}", body_of(&again));
    // the payer pays on cs_b: approved, one drive handed out
    let mut paid = completed();
    paid["id"] = json!("cs_b");
    let r = ready(svc.handle(
        stripe_event("evt_paid_b", "checkout.session.completed", paid),
        T0 + 60,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(status_of(&db).as_deref(), Some("approved"));
    assert_eq!(db.count("from signup_handoff"), 1, "one drive handed out");
    assert_eq!(handed_out(&db, &secret)["drive"]["id"], "d_x");
    // the natural expiry of cs_b after the payment leaves it approved
    let r = ready(svc.handle(
        stripe_event(
            "evt_exp_b",
            "checkout.session.expired",
            session_expired("cs_b"),
        ),
        T0 + 120,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(status_of(&db).as_deref(), Some("approved"));
    // the control: nobody pays, cs_b runs out after its hour, and that closes the checkout
    let (svc, db, _) = switched_to_cs_b();
    let r = ready(svc.handle(
        stripe_event(
            "evt_exp_b",
            "checkout.session.expired",
            session_expired("cs_b"),
        ),
        T0 + 60,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(status_of(&db).as_deref(), Some("expired"));
}

/// A provider API for the race of REVIEW28 T1-1: when `cs_a` is expired it notes which session the
/// checkout is on at that moment and delivers Stripe's event for the expiry at once, to another
/// server on the same database (the event may be handled by another isolate while the switch is
/// still running). Every call is answered, the doubles never wait.
struct ExpiryRace {
    db: crate::sqlite_db::Sqlite,
    /// For each expiry of `cs_a`: the checkout's session then, and the status the event got.
    seen: Arc<Mutex<Vec<(Option<String>, u16)>>>,
}

impl AcmeHttp for ExpiryRace {
    fn send<'a>(&'a self, req: HttpRequest<'a>) -> BoxFut<'a, Result<Reply, String>> {
        let answer = if req.url.ends_with("/cs_a/expire") {
            let on = session_of(&self.db);
            let other = sqlite_server_on(&self.db, vec![]);
            let event = stripe_event(
                "evt_exp_a",
                "checkout.session.expired",
                session_expired("cs_a"),
            );
            let r = ready(other.handle(event, T0 + 1));
            self.seen.lock().unwrap().push((on, r.status));
            json!({"id": "cs_a", "status": "expired"})
        } else {
            json!({"id": "cs_b", "url": "https://checkout.stripe.com/c/pay/cs_b"})
        };
        Box::pin(async move {
            Ok(Reply {
                status: 200,
                headers: vec![],
                body: serde_json::to_vec(&answer).unwrap(),
            })
        })
    }
}

/// REVIEW28 T1-1, the race: Stripe's event for the expiry of the replaced session may be handled
/// by another isolate the moment the session expires. The route therefore expires it only after
/// the checkout names the new one; before, the adapter expired it first, the event found the
/// checkout still on `cs_a` and closed it.
#[test]
fn t1_1_the_checkout_names_the_new_session_before_the_old_one_is_expired() {
    let db = crate::sqlite_db::Sqlite::new();
    checkout_at(&db, "stripe", "card", "pending", false);
    db.exec("update checkouts set provider_session = 'cs_a' where id = 'ck_routes'");
    pool_slot(&db);
    let race = ExpiryRace {
        db: db.clone(),
        seen: Arc::default(),
    };
    let seen = race.seen.clone();
    let svc = sqlite_server_over(&db, Box::new(race));
    let r = ready(svc.handle(
        post("/v1/checkout/ck_routes/surface", r#"{"kind": "page"}"#),
        T0,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        *seen.lock().unwrap(),
        [(Some("cs_b".to_string()), 200)],
        "cs_a was expired once, with the checkout already on cs_b, and its event was taken"
    );
    assert_eq!(session_of(&db).as_deref(), Some("cs_b"));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("pending"),
        "the replaced session's expiry closed nothing"
    );
}

/// REVIEW28 T1-1: an expiry closes a checkout only on its current session. One for another
/// session is taken (noted, a redelivery is a duplicate) and changes nothing; a checkout with no
/// session yet closes on any, and so does an outcome of an adapter that names none.
#[test]
fn t1_1_an_expiry_closes_a_checkout_only_on_its_current_session() {
    let db = crate::sqlite_db::Sqlite::new();
    let svc = sqlite_server_on(&db, vec![]);
    checkout_at(&db, "stripe", "card", "pending", false);
    db.exec("update checkouts set provider_session = 'cs_b' where id = 'ck_routes'");
    let deliver = |id: &str, session: &str, at: i64| {
        ready(svc.handle(
            stripe_event(id, "checkout.session.expired", session_expired(session)),
            at,
        ))
    };
    let r = deliver("evt_exp_a", "cs_a", T0);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(body_of(&r)["applied"], 1, "{}", body_of(&r));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("pending"),
        "not its session"
    );
    assert_eq!(
        db.count("from webhook_events where event_id = 'stripe:evt_exp_a'"),
        1,
        "the event is noted"
    );
    let r = deliver("evt_exp_a", "cs_a", T0 + 1);
    assert_eq!(body_of(&r)["duplicates"], 1, "{}", body_of(&r));
    assert_eq!(status_of(&db).as_deref(), Some("pending"));
    let r = deliver("evt_exp_b", "cs_b", T0 + 2);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("expired"),
        "its own session"
    );
    // no session stored yet: any expiry of the checkout closes it, as before
    db.exec(
        "update checkouts set status = 'pending', provider_session = null where id = 'ck_routes'",
    );
    let r = deliver("evt_exp_c", "cs_c", T0 + 3);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(status_of(&db).as_deref(), Some("expired"));
    // an adapter whose events name no session (KOMOJU, dLocal): the expiry closes it as before
    db.exec(
        "update checkouts set status = 'pending', provider_session = 'cs_b' where id = 'ck_routes'",
    );
    let ev = crate::providers::ProviderEvent {
        id: "evt_exp_d".into(),
        created_at: T0,
        kind: "payment.expired".into(),
        provider_ref: Some(REF.into()),
        ..Default::default()
    };
    let o = crate::providers::Outcome::of(&ev, crate::providers::OutcomeKind::Expired);
    assert_eq!(o.session, None);
    let p = svc.providers.get("stripe").expect("stripe");
    let note = crate::payments::webhook_note("stripe:evt_exp_d", T0 + 4);
    let done = ready(crate::providers::routes::apply(&svc, p, &o, T0 + 4, &note));
    assert_eq!(done.ok(), Some("expired"));
    assert_eq!(status_of(&db).as_deref(), Some("expired"));
}

/// REVIEW28 T1-1, the other end of the route: the old session was paid while the app switched.
/// Its expiry is refused (`session_complete`), the checkout goes back to that session (the
/// reconcile reads `provider_session`, and its webhook approves the checkout) and the app is told
/// the checkout is closed to switching, not that it has a new page.
#[test]
fn t1_1_a_switched_checkout_whose_old_session_was_paid_goes_back_to_it() {
    let pending = row("pending", "stripe", "card", false);
    let (svc, sent, seen) = server(
        vec![("select * from checkouts where id", vec![pending])],
        vec![
            (
                "cs_a/expire",
                400,
                json!({"error": {"type": "invalid_request_error", "code": "checkout_session_not_expirable"}}),
            ),
            (
                "checkout/sessions/cs_a",
                200,
                json!({"id": "cs_a", "status": "complete"}),
            ),
            (
                "checkout/sessions",
                200,
                json!({"id": "cs_b", "url": "https://checkout.stripe.com/c/pay/cs_b"}),
            ),
        ],
    );
    let r = ready(svc.handle(
        post("/v1/checkout/ck_routes/surface", r#"{"kind": "page"}"#),
        T0,
    ));
    let body = body_of(&r);
    assert_eq!(
        (r.status, body["error"].as_str()),
        (409, Some("checkout_closed")),
        "{body}"
    );
    let back = args_of(
        &sent,
        "update checkouts set provider_session = ? where id = ? and provider_session = ?",
    );
    assert_eq!(
        back,
        ["cs_a", "ck_routes", "cs_b"],
        "back to the paid session"
    );
    let urls: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|(_, u, _)| u.clone())
        .collect();
    assert!(
        urls.iter().any(|u| u.ends_with("/v1/checkout/sessions")),
        "the new session was made first: {urls:?}"
    );
}

// ---- REVIEW28-delta MONEY-APPS-2: Stripe's session ids are 66 characters ------------------------

/// Stripe's documented Checkout Session id (https://docs.stripe.com/api/checkout/sessions/object,
/// read 2026-11-07, `cs_test_` and 58 characters) as a live account's: 66. The longest session id
/// any other test here uses is 9 characters.
const LIVE_66: &str = "cs_live_a11YYufWQzNY63zpQ6QSNRQhkUpVph4WRmzW0zWJO2znZKdVujZ0N0S22u";
/// The session a switch replaced.
const LIVE_66_OLD: &str = "cs_live_b22ZZvgXRaOZ74aqR7RTSORiLvVqWi5XSnaX1aXKP3aoALeWvkA1O1T33v";

/// `r` on provider session `session`.
fn on_session(mut r: Row, session: &str) -> Row {
    for (k, v) in r.iter_mut() {
        if *k == "provider_session" {
            *v = json!(session);
        }
    }
    r
}

/// MONEY-APPS-2, the checkout: Stripe makes a session with a 66-character id, the route stores it
/// and links it. With `clean_id` at 64 the adapter said "a session without an id", the route
/// expired the new checkout and answered 502 `provider_unavailable`: no Stripe checkout could start.
#[test]
fn x_delta_money_apps_2_a_checkout_opens_on_a_66_character_stripe_session() {
    assert_eq!(LIVE_66.len(), 66);
    let session = json!({"id": LIVE_66, "object": "checkout.session", "status": "open",
                         "url": format!("https://checkout.stripe.com/c/pay/{LIVE_66}"),
                         "expires_at": T0 + 3600});
    let (svc, sent, _) = server(vec![], vec![("checkout/sessions", 200, session)]);
    let r = ready(svc.handle(
        checkout(json!({"provider": "stripe", "method": "card", "surface": "page"})),
        T0,
    ));
    let body = body_of(&r);
    assert_eq!(
        (r.status, body["error"].as_str()),
        (201, None),
        "a Stripe checkout starts: {body}"
    );
    let stored = args_of(&sent, "update checkouts set provider_session");
    assert_eq!(
        stored.first().map(String::as_str),
        Some(LIVE_66),
        "{stored:?}"
    );
    let linked = args_of(&sent, "insert or ignore into provider_objects");
    assert!(
        linked.iter().any(|a| a == LIVE_66),
        "the session is linked: {linked:?}"
    );
    assert!(
        !sqls(&sent)
            .iter()
            .any(|s| s.starts_with("update checkouts set status = 'expired'")),
        "the checkout stays open"
    );
}

/// MONEY-APPS-2, the T1-1 guard on real ids (the `t1_1_*` tests with 66-character sessions): a
/// switch makes the new session and expires the old one through the route; Stripe's event for the
/// old session's expiry names a session the checkout is no longer on and closes nothing; the
/// payment on the new session approves it; the new session's own expiry closes an unpaid one.
/// With the ids dropped at 64 the switch itself failed, and an expiry event carried no session, so
/// the guard compared nothing and closed the checkout that was being paid.
#[test]
fn x_delta_money_apps_2_the_t1_1_guard_holds_on_66_character_session_ids() {
    let (svc, db, secret) = switched_between(LIVE_66_OLD, LIVE_66);
    let r = ready(svc.handle(
        stripe_event(
            "evt_exp_a",
            "checkout.session.expired",
            session_expired(LIVE_66_OLD),
        ),
        T0 + 2,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("pending"),
        "the checkout lives on the new session"
    );
    let mut paid = completed();
    paid["id"] = json!(LIVE_66);
    let r = ready(svc.handle(
        stripe_event("evt_paid_b", "checkout.session.completed", paid),
        T0 + 60,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(status_of(&db).as_deref(), Some("approved"));
    assert_eq!(handed_out(&db, &secret)["drive"]["id"], "d_x", "one drive");
    // the control: nobody pays, the new session runs out, and that closes the checkout
    let (svc, db, _) = switched_between(LIVE_66_OLD, LIVE_66);
    let r = ready(svc.handle(
        stripe_event(
            "evt_exp_b",
            "checkout.session.expired",
            session_expired(LIVE_66),
        ),
        T0 + 60,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(status_of(&db).as_deref(), Some("expired"));
}

/// MONEY-APPS-2, the abandon: the popover closed, the route expires the session by its id. A
/// 66-character one was refused as "not a session id" (502), so a forgotten tab stayed payable.
#[test]
fn x_delta_money_apps_2_an_abandon_expires_a_66_character_stripe_session() {
    let pending = on_session(row("pending", "stripe", "card", false), LIVE_66);
    let (svc, sent, seen) = server(
        vec![("select * from checkouts where id", vec![pending])],
        vec![("/expire", 200, json!({"id": LIVE_66, "status": "expired"}))],
    );
    let r = ready(svc.handle(post("/v1/checkout/ck_routes/abandon", "{}"), T0));
    let body = body_of(&r);
    assert_eq!(
        (r.status, body["status"].as_str()),
        (200, Some("expired")),
        "{body}"
    );
    let urls: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|(_, u, _)| u.clone())
        .collect();
    assert_eq!(
        urls,
        [format!(
            "https://api.stripe.com/v1/checkout/sessions/{LIVE_66}/expire"
        )]
    );
    assert!(sqls(&sent)
        .iter()
        .any(|s| s.starts_with("update checkouts set status = 'expired'")));
}

/// MONEY-APPS-2, the reconcile: a pending checkout on a 66-character session is read back by that
/// id. `fetch` refused it ("not an object id"), so a payment whose webhook was lost was never found
/// and the checkout expired after eight days with the money taken.
#[test]
fn x_delta_money_apps_2_the_reconcile_reads_back_a_66_character_stripe_session() {
    let pending = on_session(row("pending", "stripe", "card", false), LIVE_66);
    let (svc, sent, seen) = server(
        vec![
            (
                "where status = 'pending' and provider in",
                vec![pending.clone()],
            ),
            ("where provider = ? and provider_ref", vec![pending.clone()]),
            ("select * from checkouts where id", vec![pending]),
        ],
        vec![(
            "checkout/sessions/",
            200,
            json!({"id": LIVE_66, "object": "checkout.session", "status": "complete",
                   "payment_status": "paid", "client_reference_id": REF, "amount_total": 5999}),
        )],
    );
    ready(svc.tick(T0, &crate::SchedulerToken::scheduler()));
    assert!(
        seen.lock().unwrap().iter().any(|(m, u, _)| m == "GET"
            && u.ends_with(&format!("/v1/checkout/sessions/{LIVE_66}"))),
        "the session was read back: {:?}",
        seen.lock().unwrap()
    );
    let all = sqls(&sent);
    assert!(
        all.iter()
            .any(|s| s.starts_with("update checkouts set status = 'approved'")),
        "{all:#?}"
    );
}

// ---- REVIEW28-delta MONEY-APPS-6, -7, -8: sessions left open, a month, a second payment ---------

/// Links `objects` to `ck_routes` at stripe, in that order (the link order is the table's), on
/// `day`.
fn link_on(db: &crate::sqlite_db::Sqlite, objects: &[&str], day: i64) {
    for o in objects {
        db.exec(&format!(
            "insert into provider_objects(provider, object_id, checkout_id, day) values('stripe', '{o}', 'ck_routes', {day})"
        ));
    }
}

/// [`link_on`] the day of `T0`.
fn link_in_order(db: &crate::sqlite_db::Sqlite, objects: &[&str]) {
    link_on(db, objects, T0.div_euclid(86_400));
}

/// A server on `db` whose provider API answers `answers`, and what it was sent as
/// `(method, url)`.
fn spied_server(
    db: &crate::sqlite_db::Sqlite,
    answers: Vec<(&'static str, u16, Value)>,
) -> (Service<crate::sqlite_db::Sqlite>, Seen) {
    let seen: Seen = Arc::default();
    let api = Api {
        answers,
        seen: seen.clone(),
    };
    (sqlite_server_over(db, Box::new(api)), seen)
}

/// The `(method, url)` of every call [`spied_server`] saw.
fn calls(seen: &Seen) -> Vec<(String, String)> {
    seen.lock()
        .unwrap()
        .iter()
        .map(|(m, u, _)| (m.clone(), u.clone()))
        .collect()
}

/// A Checkout Session as Stripe answers a read of it.
fn open_session(id: &str) -> Value {
    json!({"id": id, "object": "checkout.session", "status": "open",
           "client_reference_id": REF})
}

const SESSIONS: &str = "https://api.stripe.com/v1/checkout/sessions";

/// MONEY-APPS-6, the sweep (REVIEW28 T1-1 step 7): the switch expires the replaced session after
/// the new one is stored and only logs a failure of that expiry, so the old session stayed payable
/// for its hour beside the new one. The hourly reconcile ends every session of a pending checkout
/// but the one it is on - and reads that one - and ends nothing of a checkout with one session or
/// of sessions older than their hour.
#[test]
fn x_delta_money_apps_6_the_reconcile_ends_a_session_a_switch_could_not_expire() {
    let db = crate::sqlite_db::Sqlite::new();
    checkout_at(&db, "stripe", "card", "pending", false);
    link_in_order(&db, &["cs_old", "cs_new"]);
    db.exec("update checkouts set provider_session = 'cs_new' where id = 'ck_routes'");
    let answers = || {
        vec![
            (
                "cs_old/expire",
                200,
                json!({"id": "cs_old", "status": "expired"}),
            ),
            ("checkout/sessions/cs_new", 200, open_session("cs_new")),
        ]
    };
    let (svc, seen) = spied_server(&db, answers());
    let problems = ready(crate::providers::routes::reconcile(&svc, T0));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(
        calls(&seen),
        [
            ("POST".to_string(), format!("{SESSIONS}/cs_old/expire")),
            ("GET".to_string(), format!("{SESSIONS}/cs_new")),
        ],
        "the replaced session is ended, the current one only read"
    );
    assert_eq!(status_of(&db).as_deref(), Some("pending"));
    assert_eq!(session_of(&db).as_deref(), Some("cs_new"));
    // a checkout with one session has nothing to end
    let single = crate::sqlite_db::Sqlite::new();
    checkout_at(&single, "stripe", "card", "pending", false);
    link_in_order(&single, &["cs_new", "pi_1"]);
    single.exec("update checkouts set provider_session = 'cs_new' where id = 'ck_routes'");
    let (svc, seen) = spied_server(&single, answers());
    assert!(ready(crate::providers::routes::reconcile(&svc, T0)).is_empty());
    assert_eq!(
        calls(&seen),
        [("GET".to_string(), format!("{SESSIONS}/cs_new"))]
    );
    // and a session linked days ago ended within its hour: no call is made for it again
    let old = crate::sqlite_db::Sqlite::new();
    checkout_at(&old, "stripe", "card", "pending", false);
    link_on(&old, &["cs_old"], T0.div_euclid(86_400) - 5);
    link_in_order(&old, &["cs_new"]);
    old.exec("update checkouts set provider_session = 'cs_new' where id = 'ck_routes'");
    let (svc, seen) = spied_server(&old, answers());
    assert!(ready(crate::providers::routes::reconcile(&svc, T0)).is_empty());
    assert_eq!(
        calls(&seen),
        [("GET".to_string(), format!("{SESSIONS}/cs_new"))]
    );
}

/// MONEY-APPS-6, the sweep never ends the session the checkout is on: after a switch whose old
/// session was found paid the checkout goes back to it (`provider_session` = the old one) and the
/// new one is the replaced one.
#[test]
fn x_delta_money_apps_6_the_sweep_ends_the_other_session_whichever_way_the_switch_went() {
    let db = crate::sqlite_db::Sqlite::new();
    checkout_at(&db, "stripe", "card", "pending", false);
    link_in_order(&db, &["cs_old", "cs_new"]);
    db.exec("update checkouts set provider_session = 'cs_old' where id = 'ck_routes'");
    let (svc, seen) = spied_server(
        &db,
        vec![
            (
                "cs_new/expire",
                200,
                json!({"id": "cs_new", "status": "expired"}),
            ),
            ("checkout/sessions/cs_old", 200, open_session("cs_old")),
        ],
    );
    let problems = ready(crate::providers::routes::reconcile(&svc, T0));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(
        calls(&seen),
        [
            ("POST".to_string(), format!("{SESSIONS}/cs_new/expire")),
            ("GET".to_string(), format!("{SESSIONS}/cs_old")),
        ]
    );
}

/// MONEY-APPS-6, the sweep finds the replaced session paid (the payer paid in the old tab and its
/// webhook was lost): the expiry is refused as `session_complete`, the checkout goes back to that
/// session, as the switch does, and the read of the same run approves it - one drive, one sale.
#[test]
fn x_delta_money_apps_6_a_replaced_session_the_sweep_finds_paid_approves_the_checkout() {
    let db = crate::sqlite_db::Sqlite::new();
    let secret = checkout_at(&db, "stripe", "card", "pending", false);
    pool_slot(&db);
    link_in_order(&db, &["cs_old", "cs_new"]);
    db.exec("update checkouts set provider_session = 'cs_new' where id = 'ck_routes'");
    let (svc, seen) = spied_server(
        &db,
        vec![
            (
                "cs_old/expire",
                400,
                json!({"error": {"type": "invalid_request_error", "code": "checkout_session_not_expirable"}}),
            ),
            (
                "checkout/sessions/cs_old",
                200,
                json!({"id": "cs_old", "object": "checkout.session", "status": "complete",
                       "payment_status": "paid", "client_reference_id": REF,
                       "amount_total": 5999, "payment_intent": "pi_1"}),
            ),
            ("checkout/sessions/cs_new", 200, open_session("cs_new")),
        ],
    );
    let problems = ready(crate::providers::routes::reconcile(&svc, T0));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(
        status_of(&db).as_deref(),
        Some("approved"),
        "{:?}",
        calls(&seen)
    );
    assert_eq!(
        session_of(&db).as_deref(),
        Some("cs_old"),
        "back to the paid session"
    );
    assert_eq!(
        db.count("from payment_events where kind = 'paid'"),
        1,
        "one sale"
    );
    assert_eq!(handed_out(&db, &secret)["drive"]["id"], "d_x", "one drive");
}

/// A Stripe read of payment `id` in `state` (`succeeded`, `processing`, a payment that never went
/// through).
fn intent_read(id: &str, state: &str) -> Value {
    json!({"id": id, "object": "payment_intent", "status": state, "amount": 5999,
           "currency": "eur", "metadata": {"provider_ref": REF}})
}

/// A prepaid checkout approved by its first payment (its sale booked, `pi_1`), with the sessions
/// `cs_old` and `cs_new` and the payment linked.
fn paid_once_db() -> crate::sqlite_db::Sqlite {
    let db = crate::sqlite_db::Sqlite::new();
    checkout_at(&db, "stripe", "card", "approved", false);
    link_in_order(&db, &["cs_old", "pi_1", "cs_new"]);
    db.exec("update checkouts set provider_session = 'cs_new' where id = 'ck_routes'");
    db.exec(&format!(
        "insert into payment_events(at, checkout_id, kind, amount_cents, vat_country) values({}, 'ck_routes', 'paid', 5999, 'DE')",
        azlin_proto::time::day_start(T0 - 3600)
    ));
    db
}

/// [`paid_once_db`] on a server whose provider API answers a read of `pi_1` as `state`.
fn paid_once(
    state: &str,
) -> (
    Service<crate::sqlite_db::Sqlite>,
    crate::sqlite_db::Sqlite,
    Seen,
) {
    let db = paid_once_db();
    let (svc, seen) = spied_server(
        &db,
        vec![("payment_intents/pi_1", 200, intent_read("pi_1", state))],
    );
    (svc, db, seen)
}

/// Stripe's `payment_intent.succeeded` for payment `id` of [`REF`]'s checkout.
fn intent_paid(svc: &Service<crate::sqlite_db::Sqlite>, event: &str, id: &str, at: i64) {
    let object = json!({"id": id, "object": "payment_intent", "amount": 5999, "currency": "eur",
                        "status": "succeeded", "metadata": {"provider_ref": REF}});
    let r = ready(svc.handle(stripe_event(event, "payment_intent.succeeded", object), at));
    assert_eq!(r.status, 200, "{event}: {}", body_of(&r));
}

/// The `paid` rows of `ck_routes` as `(provider_ref, action)`.
fn paid_rows(db: &crate::sqlite_db::Sqlite) -> Vec<(Option<String>, Option<String>)> {
    let refs = db.column("select provider_ref from payment_events where checkout_id = 'ck_routes' and kind = 'paid' order by id");
    let actions = db.column("select action from payment_events where checkout_id = 'ck_routes' and kind = 'paid' order by id");
    refs.into_iter().zip(actions).collect()
}

/// MONEY-APPS-6, the second payment: the payer paid in the replaced session as well as in the new
/// one. The second session's `payment_intent.succeeded` reached the `Paid` arm with the checkout
/// approved and ended "settled" - the payer was charged twice and neither the books nor the
/// operator saw it. A payment object linked after another one that succeeded too is the second
/// payment: booked as a `paid` row keyed by that payment, with the action that tells the operator
/// to refund it; the first payment's own event books nothing; a redelivery under another event id
/// books nothing more.
#[test]
fn x_delta_money_apps_6_a_second_payment_of_an_approved_checkout_is_booked_for_refund() {
    let (svc, db, seen) = paid_once("succeeded");
    intent_paid(&svc, "evt_pi_1", "pi_1", T0);
    assert!(
        calls(&seen).is_empty(),
        "the first payment reads nothing: {:?}",
        calls(&seen)
    );
    assert_eq!(paid_rows(&db), [(None, None)], "the sale stands alone");
    intent_paid(&svc, "evt_pi_2", "pi_2", T0 + 60);
    assert_eq!(
        paid_rows(&db),
        [
            (None, None),
            (
                Some("pi_2".to_string()),
                Some(crate::payments::LATE_SECOND_PAYMENT.to_string())
            ),
        ],
        "the second payment is booked for the operator, keyed by the payment"
    );
    assert_eq!(
        calls(&seen),
        [(
            "GET".to_string(),
            "https://api.stripe.com/v1/payment_intents/pi_1?expand%5B%5D=latest_charge.balance_transaction".to_string()
        )],
        "the earlier payment was read back"
    );
    // the same payment under another event id: once per payment
    intent_paid(&svc, "evt_pi_2_again", "pi_2", T0 + 120);
    assert_eq!(db.count("from payment_events where kind = 'paid'"), 2);
    assert_eq!(status_of(&db).as_deref(), Some("approved"));
}

/// MONEY-APPS-6, whichever event comes first: the second session's payment event delivered before
/// the first's flags the payment linked later, and the first's own event books nothing - one
/// payment is the sale, one is the late money.
#[test]
fn x_delta_money_apps_6_exactly_one_of_two_payments_is_the_late_one_in_either_order() {
    let (svc, db, _) = paid_once("succeeded");
    intent_paid(&svc, "evt_pi_2", "pi_2", T0);
    intent_paid(&svc, "evt_pi_1", "pi_1", T0 + 60);
    assert_eq!(
        paid_rows(&db),
        [
            (None, None),
            (
                Some("pi_2".to_string()),
                Some(crate::payments::LATE_SECOND_PAYMENT.to_string())
            ),
        ]
    );
}

/// MONEY-APPS-6, the order the link order does not tell: the checkout was approved by `pi_2` while
/// `pi_1`, linked first, was still processing; `pi_1` succeeds later. Its event finds `pi_2`
/// succeeded and not booked as a second payment, so `pi_1` is the one booked for refund - one of the
/// two, not none; and `pi_2`'s event delivered again finds `pi_1` booked and books nothing.
#[test]
fn x_delta_money_apps_6_a_payment_that_succeeds_after_the_other_was_taken_is_the_one_booked() {
    let db = paid_once_db();
    let (svc, _) = spied_server(
        &db,
        vec![(
            "payment_intents/pi_1",
            200,
            intent_read("pi_1", "processing"),
        )],
    );
    intent_paid(&svc, "evt_pi_2", "pi_2", T0);
    assert_eq!(paid_rows(&db), [(None, None)], "pi_1 is not a payment yet");
    let (svc, _) = spied_server(
        &db,
        vec![(
            "payment_intents/pi_2",
            200,
            intent_read("pi_2", "succeeded"),
        )],
    );
    intent_paid(&svc, "evt_pi_1", "pi_1", T0 + 60);
    assert_eq!(
        paid_rows(&db),
        [
            (None, None),
            (
                Some("pi_1".to_string()),
                Some(crate::payments::LATE_SECOND_PAYMENT.to_string())
            ),
        ],
        "the payment that came second in time is the one booked"
    );
    let (svc, _) = spied_server(
        &db,
        vec![(
            "payment_intents/pi_1",
            200,
            intent_read("pi_1", "succeeded"),
        )],
    );
    intent_paid(&svc, "evt_pi_2_again", "pi_2", T0 + 120);
    assert_eq!(db.count("from payment_events where kind = 'paid'"), 2);
}

/// MONEY-APPS-6: the event that approves a checkout carries the payment that is its sale, never a
/// second payment - even when another payment object linked before it has succeeded already and its
/// own event is still to come. (The approval wrote the event's note; a second write of it would
/// have failed the event and lost the booking.) The other payment's event finds the sale taken and
/// is the one booked.
#[test]
fn x_delta_money_apps_6_the_event_that_approves_a_checkout_is_never_its_second_payment() {
    let db = crate::sqlite_db::Sqlite::new();
    let secret = checkout_at(&db, "stripe", "card", "pending", false);
    pool_slot(&db);
    link_in_order(&db, &["cs_old", "pi_1", "cs_new"]);
    db.exec("update checkouts set provider_session = 'cs_new' where id = 'ck_routes'");
    let (svc, seen) = spied_server(
        &db,
        vec![
            (
                "payment_intents/pi_1",
                200,
                intent_read("pi_1", "succeeded"),
            ),
            (
                "payment_intents/pi_2",
                200,
                intent_read("pi_2", "succeeded"),
            ),
        ],
    );
    intent_paid(&svc, "evt_pi_2", "pi_2", T0);
    assert_eq!(status_of(&db).as_deref(), Some("approved"));
    assert_eq!(handed_out(&db, &secret)["drive"]["id"], "d_x");
    assert_eq!(
        paid_rows(&db),
        [(None, None)],
        "the approval's sale, nothing more"
    );
    assert!(
        calls(&seen).is_empty(),
        "nothing was read for the approving payment"
    );
    intent_paid(&svc, "evt_pi_1", "pi_1", T0 + 60);
    assert_eq!(
        paid_rows(&db),
        [
            (None, None),
            (
                Some("pi_1".to_string()),
                Some(crate::payments::LATE_SECOND_PAYMENT.to_string())
            ),
        ],
        "the payment whose event came after the approval is the second"
    );
}

/// MONEY-APPS-6, no false second payment: an earlier payment object that never succeeded (a card
/// that was declined in the first session) is no payment, and nothing is booked.
#[test]
fn x_delta_money_apps_6_an_earlier_payment_that_never_succeeded_makes_no_second_payment() {
    let (svc, db, seen) = paid_once("requires_payment_method");
    intent_paid(&svc, "evt_pi_2", "pi_2", T0);
    assert_eq!(calls(&seen).len(), 1, "the earlier object was read");
    assert_eq!(paid_rows(&db), [(None, None)], "nothing booked");
}

/// MONEY-APPS-6, a read of the earlier payment that may work later fails the event, so the
/// provider sends it again and it is judged then; nothing is booked by a guess.
#[test]
fn x_delta_money_apps_6_an_earlier_payment_that_cannot_be_read_fails_the_event_for_a_retry() {
    let (_, db, _) = paid_once("succeeded");
    let (svc, _) = spied_server(&db, vec![("payment_intents/pi_1", 503, json!({}))]);
    let object = json!({"id": "pi_2", "object": "payment_intent", "amount": 5999, "currency": "eur",
                        "status": "succeeded", "metadata": {"provider_ref": REF}});
    let r = ready(svc.handle(
        stripe_event("evt_pi_2", "payment_intent.succeeded", object),
        T0,
    ));
    assert!(r.status >= 500, "{}", body_of(&r));
    assert_eq!(paid_rows(&db), [(None, None)]);
    assert_eq!(
        db.count("from webhook_events where event_id = 'stripe:evt_pi_2'"),
        0,
        "not noted: the retry is taken"
    );
}

/// MONEY-APPS-6, the remedy the action names: refunding the second payment (a refund of its
/// whole amount, `azctl payments refund` of the late row) must not reverse the checkout whose
/// first payment is good - that would stop the months the payer paid once. The refunds reverse it
/// when they reach what was paid in all.
#[test]
fn x_delta_money_apps_6_refunding_the_second_payment_leaves_the_checkout_approved() {
    let (svc, db, _) = paid_once("succeeded");
    intent_paid(&svc, "evt_pi_2", "pi_2", T0);
    let refund = |id: &str, pi: &str| {
        json!({"id": id, "object": "refund", "amount": 5999, "currency": "eur",
               "payment_intent": pi, "metadata": {"provider_ref": REF}, "status": "succeeded"})
    };
    let r = ready(svc.handle(
        stripe_event("evt_re_2", "refund.created", refund("re_2", "pi_2")),
        T0 + 60,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(db.count("from payment_events where kind = 'refund'"), 1);
    assert_eq!(
        status_of(&db).as_deref(),
        Some("approved"),
        "the first payment stands: the checkout is not reversed by the refund of the second"
    );
    // the refund of the first payment too: everything paid is back
    let r = ready(svc.handle(
        stripe_event("evt_re_1", "refund.created", refund("re_1", "pi_1")),
        T0 + 120,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(status_of(&db).as_deref(), Some("reversed"));
}

/// X-DELTA-NODE8-1, through the real webhook: a decision on a second payment never writes over its word. `payments keep`
/// wrote its decision over the late word of a second payment, and that word is data the books read: `base_sql` (what the
/// checkout was paid for: the sale and the second payments) and `second_payment` (which payments are booked as second).
/// After a keep the provider's refund of the extra payment reversed the whole checkout, and a delayed event of the sale
/// payment booked the sale as a second payment. Since X-DELTA-NODE9-2 a second payment CAN be kept - the decision is written
/// beside its word, in `reason` - and the word stays: the refund of it leaves the checkout approved and the sale payment's
/// late event books nothing.
#[test]
fn x_delta_node8_1_a_decision_on_a_second_payment_leaves_its_word_so_its_refund_leaves_the_sale_and_the_sale_payment_books_nothing(
) {
    let (svc, db, _) = paid_once("succeeded");
    intent_paid(&svc, "evt_pi_2", "pi_2", T0);
    let second_id: i64 = db
        .column("select id from payment_events where checkout_id = 'ck_routes' and provider_ref = 'pi_2'")
        .first()
        .and_then(Option::as_ref)
        .and_then(|id| id.parse().ok())
        .expect("the second payment's event");
    assert_eq!(
        paid_rows(&db),
        [
            (None, None),
            (
                Some("pi_2".to_string()),
                Some(crate::payments::LATE_SECOND_PAYMENT.to_string())
            ),
        ],
        "the second payment is booked for the refund"
    );
    // the operator decides on it: one row changes, the decision is written beside the word, and the word stays
    assert_eq!(
        keep_rows(&svc, second_id, Some("served by hand")),
        1,
        "a second payment takes the decision"
    );
    assert_eq!(
        paid_rows(&db)[1].1.as_deref(),
        Some(crate::payments::LATE_SECOND_PAYMENT),
        "its word stays: the books read it"
    );
    // the provider's refund of the extra payment leaves the checkout the payer paid once
    let refund = json!({"id": "re_2", "object": "refund", "amount": 5999, "currency": "eur",
                        "payment_intent": "pi_2", "metadata": {"provider_ref": REF}, "status": "succeeded"});
    let r = ready(svc.handle(stripe_event("evt_re_2", "refund.created", refund), T0 + 60));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(db.count("from payment_events where kind = 'refund'"), 1);
    assert_eq!(
        status_of(&db).as_deref(),
        Some("approved"),
        "the sale stands: the refund of the second payment does not reverse it"
    );
    // a delayed event of the sale payment books nothing (the second payment's word still says it is the second)
    intent_paid(&svc, "evt_pi_1_late", "pi_1", T0 + 120);
    assert_eq!(
        paid_rows(&db).len(),
        2,
        "the sale payment is not booked as a second payment: {:?}",
        paid_rows(&db)
    );
}

/// A Stripe refund `id` of the whole price of payment `pi` of [`REF`]'s checkout.
fn refund_of_payment(id: &str, pi: &str) -> Value {
    json!({"id": id, "object": "refund", "amount": 5999, "currency": "eur",
           "payment_intent": pi, "metadata": {"provider_ref": REF}, "status": "succeeded"})
}

/// The refunds booked for `ck_routes`.
fn refund_rows(db: &crate::sqlite_db::Sqlite) -> i64 {
    db.count("from payment_events where checkout_id = 'ck_routes' and kind = 'refund'")
}

/// X-DELTA-NODE9-3, through the real webhook, in the order X-DELTA-NODE8-1 did not cover: the payer paid
/// twice (`pi_1` the sale, `pi_2` extra); `pi_2`'s own event failed its first delivery (the server answers 5xx
/// while it cannot read `pi_1`, or there is an outage) and the provider will send it again hours later; the
/// operator refunds `pi_2` in the dashboard and its `refund.created` comes FIRST. The books judge a refund
/// against what the checkout was paid for - the price and the second payments booked so far - and no second
/// payment was booked: the refund of 5999 reached the base of 5999 and the sale the payer paid once and was
/// served was reversed, its months stopped; `pi_2`'s retried event then found a reversed checkout, booked
/// nothing, and its money was on no row. The refund waits now: 503 and nothing booked (its id is not noted,
/// so the provider's retry is taken), the retried event of `pi_2` is booked as the second payment, and the
/// refund sent again is booked against both payments and leaves the sale. On the old code the first
/// assertion fails: the refund answers 200 and reverses the checkout.
#[test]
fn x_delta_node9_3_a_refund_of_the_extra_payment_that_comes_before_its_own_event_waits_and_the_sale_stands(
) {
    let (svc, db, _) = paid_once("succeeded");
    let refund = refund_of_payment("re_2", "pi_2");
    let held = ready(svc.handle(
        stripe_event("evt_re_2", "refund.created", refund.clone()),
        T0 + 60,
    ));
    assert_eq!(
        held.status,
        503,
        "the refund waits for its payment's event: {}",
        body_of(&held)
    );
    assert_eq!(body_of(&held)["error"], "payment_not_booked");
    assert_eq!(refund_rows(&db), 0, "no refund is booked while it waits");
    assert_eq!(
        status_of(&db).as_deref(),
        Some("approved"),
        "the sale the payer paid once stands"
    );
    assert_eq!(
        db.count("from webhook_events where event_id = 'stripe:evt_re_2'"),
        0,
        "its id is not noted: the provider's retry is taken"
    );
    // the extra payment's own event, retried: booked as the second payment
    intent_paid(&svc, "evt_pi_2", "pi_2", T0 + 120);
    assert_eq!(
        paid_rows(&db),
        [
            (None, None),
            (
                Some("pi_2".to_string()),
                Some(crate::payments::LATE_SECOND_PAYMENT.to_string())
            ),
        ],
        "the extra payment is on a row of its own"
    );
    // the provider sends the refund again: booked against what was paid in all, the sale stands
    let again = ready(svc.handle(stripe_event("evt_re_2", "refund.created", refund), T0 + 180));
    assert_eq!(again.status, 200, "{}", body_of(&again));
    assert_eq!(
        refund_rows(&db),
        1,
        "the refund is booked once its payment is"
    );
    assert_eq!(
        status_of(&db).as_deref(),
        Some("approved"),
        "5999 of the 11998 paid went back: the sale stands"
    );
    // the control: the refund of the SALE payment, once the extra one is booked, books at once and leaves the
    // checkout as well - nothing else waits
    let sale = ready(svc.handle(
        stripe_event(
            "evt_re_1",
            "refund.created",
            refund_of_payment("re_1", "pi_1"),
        ),
        T0 + 240,
    ));
    assert_eq!(sale.status, 200, "{}", body_of(&sale));
    assert_eq!(refund_rows(&db), 2);
    assert_eq!(
        status_of(&db).as_deref(),
        Some("reversed"),
        "both payments are back: the checkout is reversed"
    );
}

/// X-DELTA-NODE9-3, the controls: a refund waits for a payment's event only when the payment is one of two that
/// succeeded. The refund of the checkout's ONE payment reverses it at once (nothing else is linked), as it
/// always did; and a refund whose other payment never succeeded (an attempt that did not go through) is no refund
/// of one of two.
#[test]
fn x_delta_node9_3_a_refund_of_the_only_payment_and_one_whose_other_payment_never_succeeded_book_at_once(
) {
    // the checkout's one payment
    let (svc, db, seen) = paid_once("succeeded");
    let r = ready(svc.handle(
        stripe_event(
            "evt_re_1",
            "refund.created",
            refund_of_payment("re_1", "pi_1"),
        ),
        T0 + 60,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(refund_rows(&db), 1);
    assert_eq!(status_of(&db).as_deref(), Some("reversed"));
    assert!(
        calls(&seen).is_empty(),
        "nothing to read back for one payment: {:?}",
        calls(&seen)
    );
    // a payment that never succeeded beside it
    let (svc, db, seen) = paid_once("requires_payment_method");
    let r = ready(svc.handle(
        stripe_event(
            "evt_re_2",
            "refund.created",
            refund_of_payment("re_2", "pi_2"),
        ),
        T0 + 60,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(refund_rows(&db), 1, "no second payment, no waiting");
    assert_eq!(
        calls(&seen).len(),
        1,
        "the other payment was read back: {:?}",
        calls(&seen)
    );
}

/// X-DELTA-NODE9-3, the read-failure cell: the other payment cannot be read back (the provider answers 5xx) -
/// the refund is NOT booked on a guess that it is the only payment: the event fails for the provider's retry
/// and nothing is written, no note either.
#[test]
fn x_delta_node9_3_a_refund_whose_other_payment_cannot_be_read_fails_for_a_retry_and_books_nothing()
{
    let (_, db, _) = paid_once("succeeded");
    let (svc, _) = spied_server(&db, vec![("payment_intents/pi_1", 503, json!({}))]);
    let r = ready(svc.handle(
        stripe_event(
            "evt_re_2",
            "refund.created",
            refund_of_payment("re_2", "pi_2"),
        ),
        T0 + 60,
    ));
    assert!(r.status >= 500, "{}", body_of(&r));
    assert_eq!(refund_rows(&db), 0, "nothing booked by a guess");
    assert_eq!(status_of(&db).as_deref(), Some("approved"));
    assert_eq!(
        db.count("from webhook_events where event_id = 'stripe:evt_re_2'"),
        0,
        "not noted: the retry is taken"
    );
}

/// An approved plan of [`REF`] on mandate `MD1`, whose mandate was stopped by a reversal of
/// another checkout of it (`other`).
fn plan_with_stopped_mandate(db: &crate::sqlite_db::Sqlite, status: &str) {
    checkout_row(db, status, true);
    db.exec("update checkouts set mandate_ref = 'MD1' where id = 'ck_routes'");
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, currency, provider, provider_ref, recurring, mandate_ref) values('ck_other', '1TB', 'sepa_debit', 1, 599, 'reversed', {}, 'EUR', 'stripe', 'pr_otherrrrrrrrrrrrrrrrrrrrrr', 1, 'MD1')",
        T0 - 86_400
    ));
    db.exec(&format!(
        "insert into payment_events(at, checkout_id, kind, amount_cents, action) values({}, 'ck_other', 'chargeback', 599, '{}')",
        T0 - 3600,
        crate::payments::STOP_MANDATE
    ));
}

/// MONEY-APPS-7: a plan its reversal ended whose mandate was stopped by a second reversal. The
/// provider's subscription goes on billing; each `invoice.paid` with an amount is money collected.
/// It was answered "mandate stopped" with an amount-0 `declined` event - no sale, no action, nothing
/// flagged. It is booked for the operator now, once per invoice, and counts no month.
#[test]
fn x_delta_money_apps_7_a_month_collected_for_a_reversed_plan_with_a_stopped_mandate_is_booked() {
    let (svc, db) = sqlite_server();
    plan_with_stopped_mandate(&db, "reversed");
    let deliver = |id: &str, at: i64| {
        let r = ready(svc.handle(stripe_event(id, "invoice.paid", invoice()), at));
        assert_eq!(r.status, 200, "{id}: {}", body_of(&r));
        body_of(&r)
    };
    deliver("evt_a", T0);
    assert_eq!(months_of(&db).as_deref(), Some("1"), "no month counted");
    assert_eq!(
        month_booked(&db),
        (1, Some(Late::Period.as_str().to_string())),
        "the money is booked for the operator"
    );
    assert_eq!(
        db.count("from payment_events where checkout_id = 'ck_routes' and kind = 'declined'"),
        0,
        "no amount-0 decline stands for money that was taken"
    );
    // the same invoice under another event id books nothing more
    deliver("evt_b", T0 + 60);
    assert_eq!(month_booked(&db).0, 1, "once per invoice");
}

/// MONEY-APPS-7, the twin: the same month for an APPROVED plan whose mandate was stopped (by the
/// operator, or by the reversals of its other checkouts) was declined with an amount of 0 by
/// `credit_period`'s stopped branch. The money is booked, no month counted.
#[test]
fn x_delta_money_apps_7_a_month_collected_under_a_stopped_mandate_of_an_approved_plan_is_booked() {
    let (svc, db) = sqlite_server();
    plan_with_stopped_mandate(&db, "approved");
    let r = ready(svc.handle(stripe_event("evt_a", "invoice.paid", invoice()), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(months_of(&db).as_deref(), Some("1"), "no month counted");
    assert_eq!(
        month_booked(&db),
        (1, Some(Late::Period.as_str().to_string()))
    );
    assert_eq!(
        db.count("from payment_events where checkout_id = 'ck_routes' and kind = 'declined'"),
        0
    );
}

/// MONEY-APPS-8: `invoice.paid` for month N on one isolate and a chargeback (or the refund of the
/// whole month) on another. The first read the plan `approved`, the second committed `reversed`, and
/// the first counted the month on the status it had read and wrote a `paid` row with no action -
/// REVIEW28 T1-10's outcome with nothing flagged. The month's write is a compare-and-set on the
/// status now: refused, nothing written, and the month is judged again on the plan as it is - booked
/// for the operator, counted nowhere.
#[test]
fn x_delta_money_apps_8_a_month_is_not_counted_on_a_plan_reversed_meanwhile() {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "approved", true);
    db.interleave(
        "update checkouts set months",
        "update checkouts set status = 'reversed' where id = 'ck_routes'",
    );
    let r = ready(svc.handle(stripe_event("evt_a", "invoice.paid", invoice()), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    db.assert_spent();
    assert_eq!(status_of(&db).as_deref(), Some("reversed"));
    assert_eq!(months_of(&db).as_deref(), Some("1"), "no month counted");
    assert_eq!(
        month_booked(&db),
        (1, Some(Late::Period.as_str().to_string())),
        "booked for the operator, with the action"
    );
}

/// MONEY-APPS-8, the same root on a prepaid checkout: a payment whose checkout expired between the
/// read that found it `pending` and the approval is judged on `pending` and ended "settled" with
/// nothing written. The checkout is read again after the approval: the money is late money.
#[test]
fn x_delta_money_apps_8_a_payment_for_a_checkout_that_expired_meanwhile_is_booked_for_refund() {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "pending", false);
    db.interleave(
        "select * from checkouts where id",
        "update checkouts set status = 'expired' where id = 'ck_routes'",
    );
    intent_paid(&svc, "evt_pi_1", "pi_1", T0);
    db.assert_spent();
    assert_eq!(status_of(&db).as_deref(), Some("expired"));
    assert_eq!(
        paid_rows(&db),
        [(
            Some(REF.to_string()),
            Some(Late::Payment.as_str().to_string())
        )],
        "the money is booked for the operator to refund"
    );
}

// ---- REVIEW28 T1-10: a month of a plan its reversal ended -------------------------------------

/// What `payment_events` holds for the paid month `in_1`: its count and its action.
fn month_booked(db: &crate::sqlite_db::Sqlite) -> (i64, Option<String>) {
    let paid = "from payment_events where kind = 'paid' and provider_ref = 'in_1'";
    let action = db
        .column("select action from payment_events where kind = 'paid' and provider_ref = 'in_1'");
    (db.count(paid), action.first().cloned().flatten())
}

/// REVIEW28 T1-10: a plan whose month was refunded is `reversed` (a refund of its one month
/// reaches its amount), but the provider's subscription goes on. The next paid month was counted
/// (`months + 1`) with nothing flagged: `issue` hands out nothing for a reversed checkout, so the
/// payer was charged every month for nothing and the operator was told the plan was dead. It is
/// booked for the operator now, like money for an expired checkout, and counts as no month - once
/// per invoice.
#[test]
fn t1_10_a_month_of_a_reversed_plan_is_booked_for_refund_not_counted() {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "reversed", true);
    let deliver = |id: &str, at: i64| {
        let r = ready(svc.handle(stripe_event(id, "invoice.paid", invoice()), at));
        assert_eq!(r.status, 200, "{id}: {}", body_of(&r));
    };
    deliver("evt_a", T0);
    assert_eq!(months_of(&db).as_deref(), Some("1"), "no month counted");
    assert_eq!(
        month_booked(&db),
        (1, Some(Late::Period.as_str().to_string())),
        "booked for the operator"
    );
    // the same invoice under another event id adds neither a row nor a month
    deliver("evt_b", T0 + 60);
    assert_eq!(months_of(&db).as_deref(), Some("1"));
    assert_eq!(month_booked(&db).0, 1, "once per invoice");
    // the control: the same delivery to an approved plan still adds the month
    let (svc, db) = sqlite_server();
    checkout_row(&db, "approved", true);
    let r = ready(svc.handle(stripe_event("evt_a", "invoice.paid", invoice()), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(months_of(&db).as_deref(), Some("2"), "an approved plan");
    assert_eq!(month_booked(&db), (1, None), "booked as a month, no action");
}

/// REVIEW28 T1-10, the other way in: the plan reaches `reversed` through a refund of its whole
/// month (what `azctl payments refund` of a month does), and the next invoice is a late payment
/// all the same.
#[test]
fn t1_10_a_plan_refunded_for_its_month_books_the_next_month_for_refund() {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "approved", true);
    db.exec(&format!(
        "insert into provider_objects(provider, object_id, checkout_id, day) values('stripe', 'pi_p1', 'ck_routes', {})",
        T0.div_euclid(86_400)
    ));
    db.exec(&format!(
        "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref) values({}, 'ck_routes', 'paid', 599, 'in_0')",
        T0 - 86_400
    ));
    let refund = json!({"id": "re_p1", "object": "refund", "amount": 599, "payment_intent": "pi_p1",
                        "metadata": {"provider_ref": REF}, "status": "succeeded"});
    let r = ready(svc.handle(stripe_event("evt_refund", "refund.created", refund), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("reversed"),
        "one month reaches the plan's amount"
    );
    let r = ready(svc.handle(stripe_event("evt_a", "invoice.paid", invoice()), T0 + 60));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(months_of(&db).as_deref(), Some("1"), "no month counted");
    assert_eq!(
        month_booked(&db),
        (1, Some(Late::Period.as_str().to_string()))
    );
}

// ---- REVIEW28 T1-6: no log line names a checkout ----------------------------------------------

/// REVIEW28 T1-6 (D37): a checkout id next to the second of its payment ties the payer to the
/// drive, so the token server's log lines say the code and the amount and never the checkout - the
/// booked row names it for the operator. A short payment, money for a closed checkout and a
/// payment after the reversal each logged `ck_...` before.
#[test]
fn t1_6_no_log_line_names_a_checkout() {
    let logs = crate::tests::captured_logs();
    let id = "ck_t1x6neverinalogline";
    // a checkout of that id in `status`, on a server of its own
    let checkout_in = |status: &str| {
        let (svc, db) = sqlite_server();
        checkout_row(&db, status, false);
        db.exec(&format!(
            "update checkouts set id = '{id}' where id = 'ck_routes'"
        ));
        (svc, db)
    };
    let deliver = |svc: &Service<crate::sqlite_db::Sqlite>, event: &str, kind: &str, o: Value| {
        let r = ready(svc.handle(stripe_event(event, kind, o), T0));
        assert_eq!(r.status, 200, "{event}: {}", body_of(&r));
    };
    // a short payment: a tenth of the price approves nothing
    let (svc, _) = checkout_in("pending");
    let mut short = completed();
    short["amount_total"] = json!(599);
    deliver(&svc, "evt_short", "checkout.session.completed", short);
    // money for a checkout that closed without it
    let (svc, _) = checkout_in("expired");
    let intent = json!({"id": "pi_w1", "object": "payment_intent", "amount": 5999,
                        "status": "succeeded", "metadata": {"provider_ref": REF}});
    deliver(&svc, "evt_late", "payment_intent.succeeded", intent);
    // a payment of a checkout its reversal reached first
    let (svc, db) = checkout_in("reversed");
    deliver(&svc, "evt_paid", "checkout.session.completed", completed());
    assert_eq!(
        db.count("from payment_events where kind = 'paid'"),
        1,
        "the sale is booked"
    );
    let lines = logs.lock().unwrap_or_else(|p| p.into_inner()).clone();
    assert!(
        !lines.iter().any(|l| l.contains(id)),
        "a log line names the checkout: {lines:?}"
    );
    for what in [
        "nothing approved",
        "booked for a refund",
        "reversed before its payment",
    ] {
        assert!(
            lines.iter().any(|l| l.contains(what)),
            "{what} is logged: {lines:?}"
        );
    }
}

// ---- REVIEW28 P1-1 / P1-2: an approval's BEGIN refused, and its COMMIT that failed after it went in ----

/// REVIEW28 P1-1: the database refused the approval's `BEGIN IMMEDIATE` (a checkpoint holds the
/// write slot): nothing ran, so the drive the approval picked is in its slot still and the
/// provider's retry hands it out. Read as "the transaction did not commit" (maybe applied) the
/// drive that had been taken was kept: a pool drive nobody held, counted as sold quota for ever
/// (ARCH28 RF24: the slot is taken by the transaction that failed, so nothing is given back).
#[test]
fn p1_1_an_approval_whose_begin_failed_leaves_its_drive_in_the_pool() {
    let (svc, db) = sqlite_server();
    let secret = checkout_row(&db, "pending", false);
    pool_slot(&db);
    db.refuse_begin_once("insert into signup_handoff");
    let deliver = |at: i64| {
        ready(svc.handle(
            stripe_event("evt_paid", "checkout.session.completed", completed()),
            at,
        ))
    };
    let r = deliver(T0);
    assert!(r.status >= 500, "refused, for a retry: {}", body_of(&r));
    db.assert_spent();
    assert_eq!(status_of(&db).as_deref(), Some("pending"));
    assert_eq!(db.count("from signup_handoff"), 0, "no drive handed out");
    assert_eq!(db.count("from drive_pool"), 1, "the drive is in the pool");
    assert_eq!(
        db.count("from drive_pool where slot = 'p_1'"),
        1,
        "in the slot it was in"
    );
    // the provider's retry
    let r = deliver(T0 + 60);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(body_of(&r)["applied"], 1, "{}", body_of(&r));
    assert_eq!(status_of(&db).as_deref(), Some("approved"));
    assert_eq!(db.count("from signup_handoff"), 1, "one drive handed out");
    assert_eq!(handed_out(&db, &secret)["drive"]["id"], "d_x");
    assert_eq!(db.count("from drive_pool"), 0, "its one slot spent");
}

/// REVIEW28 P1-2: the approval's COMMIT failed with a disk error after the transaction went in
/// (the ROLLBACK that follows finds no transaction to end): the outcome is unknown, so the
/// approval asks whether its own handoff is there, finds it and stands - the drive it took is not
/// put back into the pool, where a second customer would get it. Before, a COMMIT error was
/// always "surely undone" and the pool drive named by the committed handoff went back.
#[test]
fn p1_2_an_approval_whose_commit_errored_after_it_committed_keeps_its_drive() {
    let (svc, db) = sqlite_server();
    let secret = checkout_row(&db, "pending", false);
    pool_slot(&db);
    db.commit_fails_after_committing_once("insert into signup_handoff");
    let r = ready(svc.handle(
        stripe_event("evt_paid", "checkout.session.completed", completed()),
        T0,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    db.assert_spent();
    assert_eq!(status_of(&db).as_deref(), Some("approved"));
    assert_eq!(
        handed_out(&db, &secret)["drive"]["id"],
        "d_x",
        "the drive handed out"
    );
    assert_eq!(db.count("from drive_pool"), 0, "and not back in the pool");
    assert_eq!(db.count("from payment_events where kind = 'paid'"), 1);
}

// ---- REVIEW28 T2-3: the business field is a VAT ID or nothing ---------------------------------

/// REVIEW28 T2-3: `business_vat_id` is a VAT ID's shape or the checkout is refused (400
/// `bad_vat_id`, nothing stored), and what is stored is the ID as the books keep it. Anyone could
/// send any text; one starting "de" was booked as a German business at 19 % whatever the buyer's
/// country, in a journal that cannot be corrected.
#[test]
fn t2_3_a_checkout_with_a_business_vat_id_that_is_no_vat_id_is_refused() {
    let long = "d".repeat(300);
    for text in ["demo", "de", "Deutsche Bank, Hauptstr. 1", long.as_str()] {
        let (svc, sent, _) = server_with(frozen_ladder(), vec![], vec![]);
        let req = checkout(json!({"vat_country": "FR", "country": "FR", "business_vat_id": text}));
        let r = ready(svc.handle(req, T0));
        let body = body_of(&r);
        assert_eq!(
            (r.status, body["error"].as_str()),
            (400, Some("bad_vat_id")),
            "{text:?}: {body}"
        );
        assert!(
            !sqls(&sent)
                .iter()
                .any(|s| s.starts_with("insert into checkouts")),
            "{text:?}: no checkout is stored"
        );
    }
    // a VAT ID's shape in any spelling is stored as the books keep it
    for text in ["de123456789", "DE 123 456 789", "DE.123-456-789"] {
        let (svc, sent, _) = server_with(frozen_ladder(), vec![], vec![]);
        let req = checkout(json!({"vat_country": "DE", "country": "DE", "business_vat_id": text}));
        let r = ready(svc.handle(req, T0));
        assert_eq!(r.status, 201, "{text:?}: {}", body_of(&r));
        let stored = args_of(&sent, "insert into checkouts");
        assert!(
            stored.contains(&"DE123456789".to_string()),
            "{text:?}: {stored:?}"
        );
    }
    // no ID: absent, null or blank
    for fields in [
        json!({}),
        json!({"business_vat_id": null}),
        json!({"business_vat_id": "  "}),
    ] {
        let (svc, sent, _) = server_with(frozen_ladder(), vec![], vec![]);
        let r = ready(svc.handle(checkout(fields.clone()), T0));
        assert_eq!(r.status, 201, "{fields}: {}", body_of(&r));
        assert!(sqls(&sent)
            .iter()
            .any(|s| s.starts_with("insert into checkouts")));
    }
}

/// REVIEW28 T1-8: a 250 KiB `business_vat_id` is refused with a 400 and stored nowhere (a VAT ID
/// is two letters and 2 to 12 letters or digits); the body cap was the only bound before.
#[test]
fn t1_8_a_business_vat_id_of_a_quarter_megabyte_is_refused_not_stored() {
    let (svc, sent, _) = server_with(frozen_ladder(), vec![], vec![]);
    let huge = format!("DE{}", "1".repeat(250 * 1024));
    let req = checkout(json!({"vat_country": "DE", "country": "DE", "business_vat_id": huge}));
    let r = ready(svc.handle(req, T0));
    assert_eq!(r.status, 400, "{}", body_of(&r));
    assert!(!sqls(&sent)
        .iter()
        .any(|s| s.starts_with("insert into checkouts")));
}

/// REVIEW28 T2-3: a German ID nobody confirmed no longer makes a business, so it no longer
/// bypasses the operator's per-country sales block either: a payer in a blocked third country who
/// writes one in the business field is refused like any other from there. Before, it was booked as
/// a German domestic sale and the country check never ran.
#[test]
fn t2_3_a_third_country_payer_with_a_german_id_is_still_refused_when_the_operator_blocked_the_country(
) {
    let blocked = vec![(
        "from tax_settings",
        vec![vec![("key", json!("policy:US")), ("value", json!("block"))]],
    )];
    let (svc, sent, _) = server_with(frozen_ladder(), blocked, vec![]);
    let req = checkout(json!({"vat_country": "US", "country": "US",
                              "business_vat_id": "DE123456789"}));
    let r = ready(svc.handle(req, T0));
    let body = body_of(&r);
    assert_eq!(
        (r.status, body["error"].as_str()),
        (403, Some("blocked_country")),
        "{body}"
    );
    assert!(!sqls(&sent)
        .iter()
        .any(|s| s.starts_with("insert into checkouts")));
}

// ---- ARCH28 RF24: an approval, cut at every request -----------------------------------------------

/// What an approval keeps whole in every state it can be left in: ready slots plus handoffs are
/// the one slot there was (a drive taken and nowhere makes 0, a drive handed out and still ready
/// makes 2), and the checkout's status, its handoff and its sale are one fact.
fn approval_holds(db: &crate::sqlite_db::Sqlite) -> Result<(), String> {
    let slots = db.count("from drive_pool");
    let handoffs = db.count("from signup_handoff where checkout_id = 'ck_routes'");
    let approved = db.count("from checkouts where id = 'ck_routes' and status = 'approved'");
    let sales = db.count("from payment_events where checkout_id = 'ck_routes' and kind = 'paid'");
    if slots + handoffs != 1 {
        return Err(format!(
            "ready slots {slots} + handoffs {handoffs} are not the 1 slot there was: a drive was taken and is nowhere, or handed out and still ready"
        ));
    }
    if approved != handoffs || sales != handoffs {
        return Err(format!(
            "the approval is half written: {approved} approved, {handoffs} handoff(s), {sales} sale(s)"
        ));
    }
    Ok(())
}

/// REVIEW28 X-AR1-9, ARCH28 RF24 (the conservation law of AR1-3): the approval of a checkout of a
/// pool drive, cut at every one of its requests three ways (the database fails it, its answer is
/// lost, it never arrives), leaves the pool and the handoffs adding up - ready slots plus drives
/// named by a handoff are the slots there were - and the provider's redelivery reaches the end the
/// clean run reached: one handoff, one sale, no slot. Before, the slot was deleted by a request of
/// its own, ahead of the approval's transaction: a cut after it (a request that never arrived, an
/// invocation cut, a BEGIN refused) left a drive taken and nowhere.
#[test]
fn x_ar1_9_an_approval_cut_at_every_request_conserves_its_slot_and_its_handoff() {
    use crate::cuts::every_cut;
    use crate::sqlite_db::Sqlite;
    let approve = |_: &Sqlite, svc: &Service<Sqlite>| -> Result<(), String> {
        ready(crate::payments::approve_noted(
            svc,
            "ck_routes",
            None,
            true,
            T0,
            None,
        ))
        .map_err(|e| crate::error_code(&e))
    };
    let ran = every_cut(
        "approve_noted",
        || {
            let (svc, db) = sqlite_server();
            checkout_row(&db, "pending", false);
            pool_slot(&db);
            (db, svc)
        },
        approve,
        approve,
        |db, _| approval_holds(db),
        |db, _| {
            format!(
                "slots {} handoffs {} approved {} sales {}",
                db.count("from drive_pool"),
                db.count("from signup_handoff"),
                db.count("from checkouts where id = 'ck_routes' and status = 'approved'"),
                db.count("from payment_events where kind = 'paid'")
            )
        },
    );
    assert!(ran.requests >= 5, "{ran:?}");
}

// ---- MONEY2-1: a failure event is no return of a payment that was served ---------------------------

/// Stripe's `payment_intent.payment_failed` object for `pi_w1` of [`REF`]'s checkout: a card that
/// did not pass 3-D Secure.
fn pi_failed() -> Value {
    json!({"id": "pi_w1", "object": "payment_intent", "amount": 5999, "currency": "eur",
           "metadata": {"provider_ref": REF},
           "last_payment_error": {"code": "authentication_required"}})
}

/// The provider's own read of `pi_w1` as `state` (`succeeded`, `processing`,
/// `requires_payment_method`).
fn pi_state(state: &str) -> Vec<(&'static str, u16, Value)> {
    vec![("payment_intents/pi_w1", 200, intent_read("pi_w1", state))]
}

/// The kinds of the reversals booked for `ck_routes`.
fn reversals_of(db: &crate::sqlite_db::Sqlite) -> Vec<Option<String>> {
    db.column("select kind from payment_events where checkout_id = 'ck_routes' and kind in ('sepa_return', 'chargeback', 'refund') order by id")
}

/// MONEY2-1 (the old code: the `Failed` arm of `apply` reversed an approved non-recurring checkout
/// with no look at its method): the payer's first card attempt fails (3-D Secure not finished), they
/// pay with another card in the same Checkout Session - Stripe keeps one PaymentIntent - and the
/// delivery of the first attempt's `payment_intent.payment_failed` is answered 503 and retried
/// after the payment approved the checkout. Entered through the webhook route. The checkout stays
/// approved (`issue` refuses every checkout that is not: the unissued months are still served),
/// no reversal is booked and the books hold the sale alone; the failure is on record as an
/// attempt's decline. On the old code the checkout was `reversed` and a `sepa_return` of the whole
/// price was booked for a card.
#[test]
fn x_delta_money2_1_a_card_failure_delivered_after_the_approval_reverses_nothing() {
    let (svc, db) = sqlite_server();
    let secret = checkout_row(&db, "pending", false);
    pool_slot(&db);
    let r = ready(svc.handle(
        stripe_event("evt_paid", "checkout.session.completed", completed()),
        T0 + 30,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(status_of(&db).as_deref(), Some("approved"), "setup: paid");
    assert_eq!(handed_out(&db, &secret)["drive"]["id"], "d_x", "setup");
    // the retried failure of the earlier attempt
    let r = ready(svc.handle(
        stripe_event("evt_failed", "payment_intent.payment_failed", pi_failed()),
        T0 + 60,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("approved"),
        "a paid card checkout was reversed by an earlier attempt's failure event"
    );
    assert_eq!(
        reversals_of(&db),
        Vec::<Option<String>>::new(),
        "a SEPA return was booked for a card"
    );
    assert_eq!(
        db.count("from signup_handoff"),
        1,
        "the drive is still handed out"
    );
    // the books: the sale, and no return taking it back
    ready(crate::tax::post(&svc.db, &Trust::Anything, T0 + 180)).expect("posted");
    assert_eq!(
        db.column("select kind from tax_journal order by seq"),
        [Some("sale".to_string())],
        "the sale alone"
    );
    // the attempt's failure is on record, once; its redelivery is a duplicate
    assert_eq!(db.count("from payment_events where kind = 'declined'"), 1);
    let again = ready(svc.handle(
        stripe_event("evt_failed", "payment_intent.payment_failed", pi_failed()),
        T0 + 90,
    ));
    assert_eq!(body_of(&again)["duplicates"], 1, "{}", body_of(&again));
    assert_eq!(status_of(&db).as_deref(), Some("approved"));
}

/// MONEY2-1, the order: the failure comes first (the payer may try again: the checkout stays open
/// and the decline is its poll's reason), the success approves it, and then the same failure is
/// delivered again - under its own event id (a replay) and under a new one (Stripe sends one
/// `payment_intent.payment_failed` per failed attempt, all about one PaymentIntent). The checkout
/// stays approved with one sale through all of it.
#[test]
fn x_delta_money2_1_a_card_failure_before_the_payment_and_its_replays_after_it_leave_it_approved() {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "pending", false);
    pool_slot(&db);
    let r = ready(svc.handle(
        stripe_event("evt_fail_1", "payment_intent.payment_failed", pi_failed()),
        T0,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("pending"),
        "the payer may try again"
    );
    assert_eq!(db.count("from payment_events where kind = 'declined'"), 1);
    let r = ready(svc.handle(
        stripe_event("evt_paid", "checkout.session.completed", completed()),
        T0 + 30,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(status_of(&db).as_deref(), Some("approved"));
    // the replay of the first failure, and another failed attempt of the same PaymentIntent
    for (id, at) in [("evt_fail_1", T0 + 60), ("evt_fail_2", T0 + 90)] {
        let r = ready(svc.handle(
            stripe_event(id, "payment_intent.payment_failed", pi_failed()),
            at,
        ));
        assert_eq!(r.status, 200, "{id}: {}", body_of(&r));
        assert_eq!(
            status_of(&db).as_deref(),
            Some("approved"),
            "{id}: reversed a paid checkout"
        );
    }
    assert_eq!(reversals_of(&db), Vec::<Option<String>>::new());
    assert_eq!(
        db.count("from payment_events where kind = 'paid'"),
        1,
        "one sale"
    );
    assert_eq!(db.count("from signup_handoff"), 1, "one drive");
}

/// MONEY2-1, the debit that does come back: an approved SEPA checkout (approved in good faith when
/// the debit was submitted) whose `payment_intent.payment_failed` the provider's own read confirms
/// (the PaymentIntent needs a new payment method) is reversed as a SEPA return, as before. The
/// same event for a debit whose PaymentIntent reads `succeeded` or `processing` (the failure of an
/// earlier attempt, delivered late) reverses nothing.
#[test]
fn x_delta_money2_1_a_debit_comes_back_only_when_the_provider_s_read_says_it_failed() {
    let run = |state: &str| {
        let db = crate::sqlite_db::Sqlite::new();
        checkout_at(&db, "stripe", "sepa_debit", "approved", false);
        let svc = sqlite_server_on(&db, pi_state(state));
        let r = ready(svc.handle(
            stripe_event("evt_failed", "payment_intent.payment_failed", pi_failed()),
            T0,
        ));
        assert_eq!(r.status, 200, "{state}: {}", body_of(&r));
        db
    };
    let db = run("requires_payment_method");
    assert_eq!(
        status_of(&db).as_deref(),
        Some("reversed"),
        "the debit came back"
    );
    assert_eq!(reversals_of(&db), [Some("sepa_return".to_string())]);
    for state in ["succeeded", "processing"] {
        let db = run(state);
        assert_eq!(
            status_of(&db).as_deref(),
            Some("approved"),
            "{state}: the provider says it did not fail"
        );
        assert_eq!(reversals_of(&db), Vec::<Option<String>>::new(), "{state}");
        assert_eq!(
            db.count("from payment_events where kind = 'declined'"),
            1,
            "{state}"
        );
    }
}

/// MONEY2-1, a provider that does not answer: the failure of an approved debit is not decided on a
/// read that did not happen. The event fails (the provider sends it again), nothing is written -
/// not the reversal, not the note - and the retry, with the provider back, reverses it once.
#[test]
fn x_delta_money2_1_a_failed_debit_whose_read_does_not_answer_is_retried_not_decided() {
    let db = crate::sqlite_db::Sqlite::new();
    checkout_at(&db, "stripe", "sepa_debit", "approved", false);
    let down = sqlite_server_on(&db, vec![("payment_intents/pi_w1", 503, json!({}))]);
    let r = ready(down.handle(
        stripe_event("evt_failed", "payment_intent.payment_failed", pi_failed()),
        T0,
    ));
    assert!(r.status >= 500, "refused, for a retry: {}", body_of(&r));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("approved"),
        "nothing decided"
    );
    assert_eq!(reversals_of(&db), Vec::<Option<String>>::new());
    assert_eq!(
        db.count("from webhook_events"),
        0,
        "no note without its effect"
    );
    let up = sqlite_server_on(&db, pi_state("requires_payment_method"));
    let r = ready(up.handle(
        stripe_event("evt_failed", "payment_intent.payment_failed", pi_failed()),
        T0 + 60,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(status_of(&db).as_deref(), Some("reversed"));
    assert_eq!(reversals_of(&db), [Some("sepa_return".to_string())], "once");
}

/// The order is ended while its debit is on its way, and then it comes back: the books say so, once, and no refund is
/// due of money that never arrived. A failure the provider's own read does not confirm books nothing.
#[test]
fn a_debit_that_comes_back_after_its_order_was_ended_leaves_no_refund_to_send() {
    for (state, returns) in [("requires_payment_method", 1), ("processing", 0)] {
        let db = crate::sqlite_db::Sqlite::new();
        checkout_at(&db, "stripe", "sepa_debit", "approved", false);
        db.exec(&format!(
            "delete from payment_events; \
             insert into payment_events(at, checkout_id, kind, amount_cents, vat_country) values({T0}, 'ck_routes', 'paid', 5999, 'DE'); \
             insert into ended_orders(checkout_id, day, done) values('ck_routes', 0, 1); \
             update checkouts set status = 'reversed'"
        ));
        let svc = sqlite_server_on(&db, pi_state(state));
        for event in ["evt_failed", "evt_failed_again"] {
            let r = ready(svc.handle(
                stripe_event(event, "payment_intent.payment_failed", pi_failed()),
                T0,
            ));
            assert_eq!(r.status, 200, "{state}: {}", body_of(&r));
        }
        assert_eq!(reversals_of(&db).len(), returns, "{state}");
        let books = crate::ending::Books {
            biz: &svc.dbs.biz,
            accounts: &svc.dbs.accounts,
            ctl: &svc.dbs.ctl,
        };
        let order = ready(crate::ending::order(books, "ck_routes")).expect("the books");
        let due = crate::ending::due(&order.expect("the order"), 0);
        assert_eq!(due == 0, returns == 1, "{state}: {due}");
        assert_eq!(status_of(&db).as_deref(), Some("reversed"));
    }
}

// ---- MONEY2-2: a paid cash buyer's hand-over outlives a card payer's --------------------------------

/// The cash checkout `ck_routes` (price 5999) activated at `T0` with `paid` cents counted, through the
/// production path `azctl payments cash activate` takes (the operator's signed `paid` event on
/// `/v1/webhook/provider`, ten days after the order): a `paid` below the price is an `--accept-short`
/// activation.
fn approved_cash_paying(
    paid: i64,
) -> (Service<crate::sqlite_db::Sqlite>, crate::sqlite_db::Sqlite) {
    let (svc, db) = sqlite_server();
    pool_slot(&db);
    let (_, public) = azlin_proto::claim::generate();
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency, claim_key) values('ck_routes', '1TB', 'cash', 12, 5999, 'DE', 190, 'awaiting_cash', {}, 'EUR', '{}')",
        T0 - 10 * 86_400,
        crate::claim_key_tests::row("ck_routes", &public)
    ));
    svc.cfg.lock().unwrap().webhook_secret = Some("whsec_cash".into());
    let body = json!({"event": "paid", "event_id": "cash-ck_routes", "created_at": T0,
                      "checkout_id": "ck_routes", "amount_cents": paid, "provider_ref": "cash"})
    .to_string();
    let sig = crate::payments::webhook_signature("whsec_cash", body.as_bytes());
    let event = Request {
        headers: vec![(crate::payments::SIGNATURE_HEADER.into(), sig)],
        ..post("/v1/webhook/provider", &body)
    };
    let r = ready(svc.handle(event, T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(status_of(&db).as_deref(), Some("approved"), "cash: setup");
    (svc, db)
}

/// A checkout `ck_routes` paid and approved at `T0` through the production path of its method, on
/// a database of its own with one pool drive: a card (Stripe's `checkout.session.completed`) or
/// cash by post (the operator's signed `paid` event on `/v1/webhook/provider`, as `azctl payments
/// cash activate` posts it, ten days after the order).
fn approved_at_t0(method: &str) -> (Service<crate::sqlite_db::Sqlite>, crate::sqlite_db::Sqlite) {
    if method == "cash" {
        return approved_cash_paying(5999);
    }
    let (svc, db) = sqlite_server();
    pool_slot(&db);
    checkout_row(&db, "pending", false);
    let r = ready(svc.handle(
        stripe_event("evt_paid", "checkout.session.completed", completed()),
        T0,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("approved"),
        "{method}: setup"
    );
    (svc, db)
}

/// What a poll of `ck_routes` `days` days after the approval answers: its status and whether the
/// sealed signup is still there.
fn poll_after(svc: &Service<crate::sqlite_db::Sqlite>, days: i64) -> (String, bool) {
    let at = T0 + days * 86_400;
    ready(crate::payments::purge_handoffs(svc, at));
    let r = ready(svc.handle(get("/v1/checkout/ck_routes", ""), at));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let body = body_of(&r);
    (
        body["status"].as_str().unwrap_or("").to_string(),
        body["sealed_signup"].is_string(),
    )
}

/// MONEY2-2 (the old code: every sealed signup was purged 30 days after the approval's day): a
/// buyer posts cash and goes away, the operator opens the post and activates the checkout, and the
/// buyer's app is not run for a month (a holiday, a replaced computer). The approval nulled the
/// claim key, so nothing can seal the signup again: purged on day 31 the drive was orphaned. The
/// tick's `purge_handoffs` keeps a cash buyer's signup for 120 days from the approval, and a card
/// payer's - whose app polls within seconds - still goes after 30.
#[test]
fn x_delta_money2_2_a_paid_cash_buyer_s_signup_is_kept_past_the_card_payer_s_thirty_days() {
    let (svc, _) = approved_at_t0("cash");
    assert_eq!(
        poll_after(&svc, 30),
        ("approved".to_string(), true),
        "day 30"
    );
    assert_eq!(
        poll_after(&svc, 31),
        ("approved".to_string(), true),
        "day 31: a paid cash buyer's drive was purged"
    );
    assert_eq!(
        poll_after(&svc, 120),
        ("approved".to_string(), true),
        "day 120"
    );
    assert_eq!(
        poll_after(&svc, 121),
        ("approved".to_string(), false),
        "past its own period the signup goes too"
    );
    // the control: a card payer's signup is purged after 30 days, as before
    let (svc, _) = approved_at_t0("card");
    assert_eq!(
        poll_after(&svc, 30),
        ("approved".to_string(), true),
        "card, day 30"
    );
    assert_eq!(
        poll_after(&svc, 31),
        ("approved".to_string(), false),
        "card, day 31"
    );
}

// ---- MONEY2-3: the receipt is there when the first poll sees the approval --------------------------

/// MONEY2-3 (the old code: the approval booked no sale in the journal, the 5-minute tick did, and
/// the receipt a poll answers is read from the journal): a card payer pays, the webhook approves
/// the checkout within a second, and the app - polling every three seconds - sees `approved`, claims
/// the drive and records its paid record from that one answer. The chance that a tick ran inside
/// those seconds is about one in a hundred, so the answer's receipt was `None` and the record said
/// "no sale was booked". Entered through the webhook route and the poll route: the first poll
/// after the approval, before any tick, names the amount, the VAT rate and the country; the tick
/// that runs after finds the sale booked and books nothing twice - the journal holds the one entry
/// and the receipt is the same. This holds where nothing more is to be learned about the country:
/// the card's own country is on record already (its `charge.succeeded` came first); the order where
/// the instrument arrives after the approval is MONEY3-3's, below.
#[test]
fn x_delta_money2_3_the_first_poll_after_an_approval_names_the_sale_before_any_tick() {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "pending", false);
    pool_slot(&db);
    db.exec(&format!(
        "insert into tax_evidence(checkout_id, item, country, day) values('ck_routes', 'declared', 'DE', {0}), ('ck_routes', 'instrument', 'DE', {0})",
        T0.div_euclid(86_400)
    ));
    let r = ready(svc.handle(
        stripe_event("evt_paid", "checkout.session.completed", completed()),
        T0,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    // the app's first poll, three seconds later: no tick has run
    let first = body_of(&ready(
        svc.handle(get("/v1/checkout/ck_routes", ""), T0 + 3),
    ));
    assert_eq!(first["status"], "approved", "{first}");
    let receipt = first["receipt"].clone();
    assert!(
        receipt.is_object(),
        "the sale is not booked yet, so the receipt is None and the app records no sale: {first}"
    );
    assert_eq!(receipt["gross_cents"], 5999, "{receipt}");
    assert_eq!(receipt["rate_permille"], 190, "{receipt}");
    assert_eq!(receipt["country"], "DE", "{receipt}");
    assert_eq!(receipt["currency"], "EUR", "{receipt}");
    assert_eq!(receipt["checkout_id"], "ck_routes", "{receipt}");
    // the tick: the sale is booked already, once
    let problems = ready(crate::tax::tick(&svc.db, &Trust::Anything, T0 + 300));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(db.count("from tax_journal"), 1, "one sale, booked once");
    let after = body_of(&ready(
        svc.handle(get("/v1/checkout/ck_routes", ""), T0 + 301),
    ));
    assert_eq!(after["receipt"], receipt, "the same entry the tick found");
    // a second approval event of the same payment books nothing more
    let pi = json!({"id": "pi_w1", "object": "payment_intent", "status": "succeeded",
                    "amount": 5999, "amount_received": 5999, "currency": "eur",
                    "metadata": {"provider_ref": REF}});
    let r = ready(svc.handle(
        stripe_event("evt_pi", "payment_intent.succeeded", pi),
        T0 + 250,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(db.count("from tax_journal"), 1, "no double booking");
}

// ---- MONEY2-6: two renewals of one price lock, paid ------------------------------------------------

const REF_R1: &str = "pr_r1aaaaaaaaaaaaaaaaaaaaaaaaa";
const REF_R2: &str = "pr_r2aaaaaaaaaaaaaaaaaaaaaaaaa";

/// The earlier checkout `ck_earlier` (approved, 12 months, its price lock named for `holder`) and
/// two pending renewals of it, `ck_r1` and `ck_r2`, each with its own claim key and reference.
/// The two renewals were made one after the other and the second took the lock's name from the
/// first (`claim_lock` takes it from a holder that is not paid).
fn two_renewals_of_one_lock(
    holder: &str,
) -> (Service<crate::sqlite_db::Sqlite>, crate::sqlite_db::Sqlite) {
    let (svc, db) = sqlite_server();
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, approved_at, currency, provider, provider_ref, provider_method, issue_key_hash, renewed_by) values('ck_earlier', '1TB', 'card', 12, 5999, 'DE', 190, 'approved', {}, {}, 'EUR', 'stripe', 'pr_earlieraaaaaaaaaaaaaaaaaaaa', 'card', 'h', '{holder}')",
        T0 - 300 * 86_400,
        T0 - 300 * 86_400
    ));
    for (id, reference) in [("ck_r1", REF_R1), ("ck_r2", REF_R2)] {
        let (_, public) = azlin_proto::claim::generate();
        db.exec(&format!(
            "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency, provider, provider_ref, provider_method, recurring, claim_key, renews) values('{id}', '1TB', 'card', 12, 5999, 'DE', 190, 'pending', {}, 'EUR', 'stripe', '{reference}', 'card', 0, '{}', 'ck_earlier')",
            T0 - 3_600,
            crate::claim_key_tests::row(id, &public)
        ));
    }
    (svc, db)
}

/// Stripe's `payment_intent.succeeded` for the renewal named by `reference`.
fn renewal_paid(
    svc: &Service<crate::sqlite_db::Sqlite>,
    event: &str,
    pi: &str,
    reference: &str,
    at: i64,
) -> Value {
    let object = json!({"id": pi, "object": "payment_intent", "amount": 5999, "currency": "eur",
                        "status": "succeeded", "metadata": {"provider_ref": reference}});
    let r = ready(svc.handle(stripe_event(event, "payment_intent.succeeded", object), at));
    assert_eq!(r.status, 200, "{event}: {}", body_of(&r));
    body_of(&r)
}

fn status_is(db: &crate::sqlite_db::Sqlite, id: &str) -> Option<String> {
    db.column(&format!("select status from checkouts where id = '{id}'"))[0].clone()
}

/// MONEY2-6 (the old code: `claim_lock` lets a second renewal take the lock's name from a pending
/// first one, and `approve_noted` never looked at the name): the buyer made two renewals of one
/// drive's lock (two computers, a window and the CLI) and paid both. Both were approved at the
/// locked price - the lower price used twice. The first renewal PAID takes the lock in its
/// approval's own transaction; the other, paid after it, is closed as declined and its payment is
/// booked as money for a closed checkout, for the operator to refund; nothing is handed out for it.
/// Entered through the webhook route.
#[test]
fn x_delta_money2_6_two_renewals_of_one_lock_paid_approve_one_and_book_the_other_for_refund() {
    // the lock names ck_r2 (the second renewal took it); ck_r1 is paid first
    let (svc, db) = two_renewals_of_one_lock("ck_r2");
    renewal_paid(&svc, "evt_r1", "pi_r1", REF_R1, T0);
    assert_eq!(status_is(&db, "ck_r1").as_deref(), Some("approved"));
    assert_eq!(
        db.column("select renewed_by from checkouts where id = 'ck_earlier'"),
        [Some("ck_r1".to_string())],
        "the lock goes to the renewal that was paid"
    );
    renewal_paid(&svc, "evt_r2", "pi_r2", REF_R2, T0 + 60);
    assert_eq!(
        status_is(&db, "ck_r2").as_deref(),
        Some("declined"),
        "the second renewal of one lock was approved at the locked price too"
    );
    assert_eq!(
        db.count("from signup_handoff where checkout_id = 'ck_r2'"),
        0,
        "nothing is handed out for it"
    );
    assert_eq!(
        db.count("from signup_handoff where checkout_id = 'ck_r1'"),
        1
    );
    // its money is booked for the operator to refund, once
    let late = db
        .column("select action from payment_events where checkout_id = 'ck_r2' and kind = 'paid'");
    assert_eq!(
        late,
        [Some(Late::Payment.as_str().to_string())],
        "booked for a refund"
    );
    // its other event for the same payment adds nothing
    let session = json!({"id": "cs_r2", "object": "checkout.session", "client_reference_id": REF_R2,
                         "metadata": {"provider_ref": REF_R2}, "payment_intent": "pi_r2",
                         "payment_status": "paid", "status": "complete", "amount_total": 5999});
    let r = ready(svc.handle(
        stripe_event("evt_r2_cs", "checkout.session.completed", session),
        T0 + 90,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        db.count("from payment_events where checkout_id = 'ck_r2' and kind = 'paid'"),
        1
    );
    assert_eq!(status_is(&db, "ck_r2").as_deref(), Some("declined"));
}

/// MONEY2-6, no customer loss: the lock's name is a pending renewal's that never pays (the second
/// computer's window was closed), and the renewal that IS paid is approved - a pending holder does
/// not block the paid one. A third renewal made afterwards is refused: the lock is used.
#[test]
fn x_delta_money2_6_a_pending_holder_that_never_pays_does_not_block_the_renewal_that_is_paid() {
    let (svc, db) = two_renewals_of_one_lock("ck_r2");
    renewal_paid(&svc, "evt_r1", "pi_r1", REF_R1, T0);
    assert_eq!(status_is(&db, "ck_r1").as_deref(), Some("approved"));
    assert_eq!(
        status_is(&db, "ck_r2").as_deref(),
        Some("pending"),
        "never paid"
    );
    assert_eq!(
        db.count("from signup_handoff where checkout_id = 'ck_r1'"),
        1
    );
    assert_eq!(
        db.count("from payment_events where checkout_id = 'ck_r1' and kind = 'paid'"),
        1,
        "one sale"
    );
    // the same order the other way round: the renewal that holds the name is paid first
    let (svc, db) = two_renewals_of_one_lock("ck_r2");
    renewal_paid(&svc, "evt_r2", "pi_r2", REF_R2, T0);
    assert_eq!(status_is(&db, "ck_r2").as_deref(), Some("approved"));
    renewal_paid(&svc, "evt_r1", "pi_r1", REF_R1, T0 + 60);
    assert_eq!(status_is(&db, "ck_r1").as_deref(), Some("declined"));
}

// ---- MONEY2-1 (the restore) and MONEY2-9: a reversal that did not stand -------------------------------

/// A Stripe refund `re_1` of all of `ck_routes`'s payment, as `status` says it came to.
fn refund_as(status: &str) -> Value {
    let mut r = refund();
    r["status"] = json!(status);
    r
}

/// A Stripe dispute `du_1` of all of `ck_routes`'s payment, closed as `status`.
fn dispute_as(status: &str) -> Value {
    let mut d = dispute();
    d["status"] = json!(status);
    d
}

/// `ck_routes` approved through Stripe's webhook, with its PaymentIntent linked and its sale in the
/// journal; the server and the database.
fn approved_card() -> (Service<crate::sqlite_db::Sqlite>, crate::sqlite_db::Sqlite) {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "pending", false);
    pool_slot(&db);
    let r = ready(svc.handle(
        stripe_event("evt_paid", "checkout.session.completed", completed()),
        T0,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(status_of(&db).as_deref(), Some("approved"), "setup");
    (svc, db)
}

/// The id of the newest reversal event of `ck_routes` of `kind`.
fn reversal_id(db: &crate::sqlite_db::Sqlite, kind: &str) -> i64 {
    db.column(&format!(
        "select max(id) from payment_events where checkout_id = 'ck_routes' and kind = '{kind}'"
    ))[0]
        .as_deref()
        .and_then(|n| n.parse().ok())
        .expect("a reversal event")
}

/// MONEY2-1, the restore of a wrong reversal that exists already: a paid checkout reversed by a
/// chargeback is approved again in ONE transaction with the books' correction - a `paid` event of the
/// same amount naming the reversal, which the tick books as a sale after the reversal's entry (the
/// journal is append-only: the entries stay, the net is the money that never went back); the reversal
/// is marked handled; a second restore writes nothing; and a refund that follows is counted against
/// what the payer paid, not against the restored one.
#[test]
fn x_delta_money2_1_a_restored_reversal_approves_the_checkout_again_and_books_its_correction() {
    let (svc, db) = approved_card();
    let r = ready(svc.handle(
        stripe_event("evt_dispute", "charge.dispute.created", dispute()),
        T0 + 30,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(status_of(&db).as_deref(), Some("reversed"), "setup");
    let event = reversal_id(&db, "chargeback");
    let done = ready(crate::payments::restore_reversal(
        &svc.db,
        event,
        crate::payments::Dated::Worker(azlin_proto::units::UnixSecs::new(T0 + 60)),
        None,
    ));
    assert_eq!(
        done.ok(),
        Some(crate::payments::Restored::Booked { approved: true })
    );
    assert_eq!(status_of(&db).as_deref(), Some("approved"));
    let kept = db.column(&format!(
        "select action from payment_events where kind = 'paid' and provider_ref = 'restore:{event}'"
    ));
    assert_eq!(
        kept,
        [Some(crate::payments::RESTORED_RETURN.to_string())],
        "the correction of a chargeback"
    );
    assert_eq!(
        db.column(&format!(
            "select action from payment_events where id = {event}"
        )),
        [Some(crate::payments::RESTORED_MARK.to_string())],
        "the reversal is handled: no page waits for it"
    );
    // the books: the sale, the reversal, the correction - the net is the sale
    ready(crate::tax::post(&svc.db, &Trust::Anything, T0 + 90)).expect("posted");
    assert_eq!(
        db.column("select kind from tax_journal order by seq"),
        [
            Some("sale".to_string()),
            Some("reversal".to_string()),
            Some("sale".to_string())
        ]
    );
    assert_eq!(
        db.column("select sum(gross_cents) from tax_journal")[0].as_deref(),
        Some("5999"),
        "the money never went back"
    );
    // once: a second restore finds the correction
    let again = ready(crate::payments::restore_reversal(
        &svc.db,
        event,
        crate::payments::Dated::Worker(azlin_proto::units::UnixSecs::new(T0 + 120)),
        None,
    ));
    assert_eq!(again.ok(), Some(crate::payments::Restored::Nothing));
    assert_eq!(db.count("from payment_events where kind = 'paid'"), 2);
    // a restored refund raises what the refunds must reach: a goodwill refund of a tenth does not
    // reverse the checkout again
    let (svc, db) = approved_card();
    let full = json!({"id": "re_full", "object": "refund", "amount": 5999, "payment_intent": "pi_w1",
                      "metadata": {"provider_ref": REF}, "status": "succeeded"});
    ready(svc.handle(stripe_event("evt_re_full", "refund.created", full), T0 + 30));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("reversed"),
        "setup: refunded in full"
    );
    let event = reversal_id(&db, "refund");
    ready(crate::payments::restore_reversal(
        &svc.db,
        event,
        crate::payments::Dated::Worker(azlin_proto::units::UnixSecs::new(T0 + 60)),
        None,
    ))
    .expect("restored");
    assert_eq!(status_of(&db).as_deref(), Some("approved"));
    let tenth = json!({"id": "re_tenth", "object": "refund", "amount": 599, "payment_intent": "pi_w1",
                       "metadata": {"provider_ref": REF}, "status": "succeeded"});
    ready(svc.handle(
        stripe_event("evt_re_tenth", "refund.created", tenth),
        T0 + 90,
    ));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("approved"),
        "a refund of a tenth, after a restored full refund, reversed the checkout again"
    );
}

/// MONEY2-1: a checkout with two reversals is approved again only when both are restored.
#[test]
fn x_delta_money2_1_a_checkout_with_two_reversals_is_approved_again_only_when_both_are_restored() {
    let (svc, db) = approved_card();
    let refunded = json!({"id": "re_1", "object": "refund", "amount": 5999, "payment_intent": "pi_w1",
                          "metadata": {"provider_ref": REF}, "status": "succeeded"});
    ready(svc.handle(stripe_event("evt_re", "refund.created", refunded), T0 + 30));
    ready(svc.handle(
        stripe_event("evt_du", "charge.dispute.created", dispute()),
        T0 + 60,
    ));
    let (refund_event, dispute_event) =
        (reversal_id(&db, "refund"), reversal_id(&db, "chargeback"));
    let first = ready(crate::payments::restore_reversal(
        &svc.db,
        refund_event,
        crate::payments::Dated::Worker(azlin_proto::units::UnixSecs::new(T0 + 90)),
        None,
    ));
    assert_eq!(
        first.ok(),
        Some(crate::payments::Restored::Booked { approved: false }),
        "the chargeback still stands"
    );
    assert_eq!(status_of(&db).as_deref(), Some("reversed"));
    let second = ready(crate::payments::restore_reversal(
        &svc.db,
        dispute_event,
        crate::payments::Dated::Worker(azlin_proto::units::UnixSecs::new(T0 + 120)),
        None,
    ));
    assert_eq!(
        second.ok(),
        Some(crate::payments::Restored::Booked { approved: true })
    );
    assert_eq!(status_of(&db).as_deref(), Some("approved"));
    // a payment event is no reversal: nothing is written
    let paid = db.column("select min(id) from payment_events where kind = 'paid'")[0]
        .as_deref()
        .and_then(|n| n.parse::<i64>().ok())
        .expect("the sale");
    let none = ready(crate::payments::restore_reversal(
        &svc.db,
        paid,
        crate::payments::Dated::Worker(azlin_proto::units::UnixSecs::new(T0 + 150)),
        None,
    ));
    assert_eq!(none.ok(), Some(crate::payments::Restored::Nothing));
}

/// MONEY2-9 (the old code: neither event was subscribed or mapped): a refund the provider says
/// failed (`refund.updated` came to `failed`) and a dispute the merchant won (`charge.dispute.closed`,
/// `won`) undo the reversals they were booked under - the checkout is approved again, the books hold
/// the correction - each once; a dispute that was LOST, a refund that succeeded and a failure of a
/// refund this server never booked change nothing.
#[test]
fn x_delta_money2_9_a_failed_refund_and_a_won_dispute_restore_the_checkout() {
    // a refund that failed
    let (svc, db) = approved_card();
    ready(svc.handle(stripe_event("evt_re", "refund.created", refund()), T0 + 30));
    assert_eq!(status_of(&db).as_deref(), Some("reversed"), "setup");
    let r = ready(svc.handle(
        stripe_event("evt_re_ok", "refund.updated", refund_as("succeeded")),
        T0 + 45,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("reversed"),
        "a refund that succeeded stands"
    );
    let r = ready(svc.handle(
        stripe_event("evt_re_failed", "refund.updated", refund_as("failed")),
        T0 + 60,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("approved"),
        "a refund that failed left the paid checkout reversed"
    );
    assert_eq!(
        db.count("from payment_events where kind = 'paid'"),
        2,
        "the correction"
    );
    // the same event again, and the direct refund.failed of the same refund: nothing more
    let again = ready(svc.handle(
        stripe_event("evt_re_failed", "refund.updated", refund_as("failed")),
        T0 + 90,
    ));
    assert_eq!(body_of(&again)["duplicates"], 1, "{}", body_of(&again));
    let direct = ready(svc.handle(
        stripe_event("evt_re_failed_2", "refund.failed", refund_as("failed")),
        T0 + 120,
    ));
    assert_eq!(direct.status, 200, "{}", body_of(&direct));
    assert_eq!(
        db.count("from payment_events where kind = 'paid'"),
        2,
        "once per reversal"
    );
    ready(crate::tax::post(&svc.db, &Trust::Anything, T0 + 150)).expect("posted");
    assert_eq!(
        db.column("select sum(gross_cents) from tax_journal")[0].as_deref(),
        Some("5999")
    );
    // a dispute the merchant won; a lost one stands
    let (svc, db) = approved_card();
    ready(svc.handle(
        stripe_event("evt_du", "charge.dispute.created", dispute()),
        T0 + 30,
    ));
    assert_eq!(status_of(&db).as_deref(), Some("reversed"), "setup");
    ready(svc.handle(
        stripe_event("evt_du_lost", "charge.dispute.closed", dispute_as("lost")),
        T0 + 60,
    ));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("reversed"),
        "a lost dispute stands"
    );
    ready(svc.handle(
        stripe_event("evt_du_won", "charge.dispute.closed", dispute_as("won")),
        T0 + 90,
    ));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("approved"),
        "a dispute the merchant won left the paid checkout reversed"
    );
    // a refund that failed but was never booked here: nothing to undo
    let (svc, db) = approved_card();
    let r = ready(svc.handle(
        stripe_event("evt_re_never", "refund.failed", refund_as("failed")),
        T0 + 30,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(status_of(&db).as_deref(), Some("approved"));
    assert_eq!(
        db.count("from payment_events where kind = 'paid'"),
        1,
        "no correction"
    );
}

// ---- MONEY2-5: money states that raised no page, and the reconcile that expired before it read ------

/// A signed Stripe event `id` of `kind` about `object`, created at `created` (its own time, which
/// the replay window judges; the signature's time stays [`T0`]).
fn stripe_event_created(id: &str, kind: &str, object: Value, created: i64) -> Request {
    let body = serde_json::to_vec(&json!({"id": id, "object": "event", "created": created,
                                          "type": kind, "data": {"object": object}}))
    .unwrap();
    Request {
        headers: vec![(
            "Stripe-Signature".into(),
            stripe::sign("whsec_routes", T0, &body),
        )],
        body,
        ..post("/v1/webhook/stripe", "")
    }
}

/// MONEY2-5 (the old code: the reconcile EXPIRED every pending checkout older than eight days before
/// it read a single session): the webhook endpoint failed for eight days, a payment made on day one
/// never arrived as an event, and the checkout was expired unread - money taken, nothing booked,
/// nobody told. The reconcile reads the sessions of the checkouts it is about to expire first: a
/// paid one is approved (the drive handed out, the sale booked), an unpaid one expires after its
/// read; a read that fails leaves the checkout pending (the provider may hold a payment for it) and
/// says so, and one unreadable for twice its days is expired, said once.
#[test]
fn x_delta_money2_5_the_reconcile_reads_a_session_before_it_expires_its_checkout() {
    let session = |status: &str, paid: &str| {
        json!({"id": "cs_a", "object": "checkout.session", "status": status,
               "payment_status": paid, "client_reference_id": REF, "amount_total": 5999,
               "currency": "eur", "payment_intent": "pi_w1"})
    };
    let world = |age_days: i64| {
        let (_, db) = sqlite_server();
        let secret = checkout_at(&db, "stripe", "card", "pending", false);
        db.exec(&format!(
            "update checkouts set provider_session = 'cs_a', created_at = {} where id = 'ck_routes'",
            T0 - age_days * 86_400
        ));
        pool_slot(&db);
        (db, secret)
    };
    // paid on day one, read on day nine: approved, not expired
    let (db, secret) = world(9);
    let svc = sqlite_server_on(
        &db,
        vec![("checkout/sessions/cs_a", 200, session("complete", "paid"))],
    );
    let problems = ready(crate::providers::routes::reconcile(&svc, T0));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(
        status_of(&db).as_deref(),
        Some("approved"),
        "a paid checkout older than eight days was expired unread"
    );
    assert_eq!(
        handed_out(&db, &secret)["drive"]["id"],
        "d_x",
        "the drive is handed out"
    );
    assert_eq!(
        db.count("from payment_events where kind = 'paid'"),
        1,
        "one sale"
    );
    // unpaid: expired after its read
    let (db, _) = world(9);
    let svc = sqlite_server_on(
        &db,
        vec![("checkout/sessions/cs_a", 200, session("open", "unpaid"))],
    );
    let problems = ready(crate::providers::routes::reconcile(&svc, T0));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(
        status_of(&db).as_deref(),
        Some("expired"),
        "the unpaid one ends after its read"
    );
    // not old enough: read, still pending
    let (db, _) = world(2);
    let svc = sqlite_server_on(
        &db,
        vec![("checkout/sessions/cs_a", 200, session("open", "unpaid"))],
    );
    ready(crate::providers::routes::reconcile(&svc, T0));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("pending"),
        "within its days"
    );
    // the provider does not answer: unread, not expired - and said
    let (db, _) = world(9);
    let svc = sqlite_server_on(&db, vec![("checkout/sessions/cs_a", 503, json!({}))]);
    let problems = ready(crate::providers::routes::reconcile(&svc, T0));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("pending"),
        "unread: the provider may hold a payment"
    );
    assert!(
        problems.iter().any(|p| p.contains("reconcile: stripe")),
        "{problems:?}"
    );
    // unreadable for twice its days: over, said once
    let (db, _) = world(17);
    let svc = sqlite_server_on(&db, vec![("checkout/sessions/cs_a", 503, json!({}))]);
    let problems = ready(crate::providers::routes::reconcile(&svc, T0));
    assert_eq!(status_of(&db).as_deref(), Some("expired"));
    assert!(
        problems.iter().any(|p| p.contains("expired unread")),
        "{problems:?}"
    );
}

/// MONEY2-5, the pages: a stale event (older than the replay window: the provider never retries
/// it and nothing recorded it), a short payment (the payer was charged less than asked and the
/// checkout stays pending) and a paid drive nobody claimed reach the tick's events - once each,
/// the first two when they happened, the third at the day's look. Entered through the webhook route
/// and the tick.
#[test]
fn x_delta_money2_5_a_stale_event_a_short_payment_and_an_unclaimed_drive_reach_the_tick_s_events() {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "pending", false);
    // an event the replay window refuses: counted, answered 200, and said at once
    let old = stripe_event_created(
        "evt_old",
        "checkout.session.completed",
        completed(),
        T0 - 8 * 86_400,
    );
    let r = ready(svc.handle(old, T0));
    assert_eq!(body_of(&r)["stale"], 1, "{}", body_of(&r));
    let said = |needle: &str| {
        db.count(&format!(
            "from node_events where node_id = 0 and level = 'error' and kind = 'token_tick' and message like '%{needle}%'"
        ))
    };
    assert_eq!(
        said("older than the replay window"),
        1,
        "a refused stale event was never said"
    );
    // a session paid with a tenth of the price: the shortfall is on record, nothing approved
    let mut short = completed();
    short["amount_total"] = json!(599);
    let r = ready(svc.handle(
        stripe_event("evt_short", "checkout.session.completed", short),
        T0,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("pending"),
        "setup: nothing approved"
    );
    // a paid drive handed out 40 days ago that nobody claimed: still `pool`, out of its slot
    crate::sqlite_db::seed_drive(&db, "pool", T0 + 30 * 86_400, T0 - 40 * 86_400);
    // the tick at the first minutes of a UTC day: the daily look runs
    let midnight = (T0.div_euclid(86_400) + 1) * 86_400 + 60;
    ready(svc.tick(midnight, &crate::SchedulerToken::scheduler()));
    assert_eq!(
        said("older than the replay window"),
        1,
        "the stale event was never said"
    );
    assert_eq!(
        said("arrived for less than a checkout asks"),
        1,
        "the short payment was never said"
    );
    assert_eq!(
        said("nobody claimed them"),
        1,
        "the unclaimed drive was never said"
    );
    // once: the next tick (outside the daily look) says none of them again
    ready(svc.tick(midnight + 600, &crate::SchedulerToken::scheduler()));
    assert_eq!(said("older than the replay window"), 1);
    assert_eq!(said("arrived for less than a checkout asks"), 1);
    assert_eq!(said("nobody claimed them"), 1);
}

/// MONEY2-3, the follow-up of the approval posting its own sale: the tick and an approval may post
/// at the same moment, and the loser meets the row the other booked (UNIQUE: the `seq`, the event).
/// That is not a stopped journal - the sale is booked, once - so it is no problem for the watcher; a
/// posting that fails for another reason still is one. Before, every failed posting of the tick
/// said "the tax journal could not post", so each such race was a false page.
#[test]
fn x_delta_money2_3_a_tick_that_meets_the_sale_another_run_booked_is_no_stopped_journal() {
    let run = |other_run_first: bool| {
        let (svc, db) = sqlite_server();
        checkout_row(&db, "approved", false);
        db.exec(&format!(
            "insert into payment_events(id, at, checkout_id, kind, amount_cents, vat_country) values(1, {}, 'ck_routes', 'paid', 5999, 'DE')",
            azlin_proto::time::day_start(T0)
        ));
        if other_run_first {
            // the approval's posting commits between the tick's read and its insert
            db.interleave(
                "insert into tax_journal(",
                "insert into tax_journal(seq, day, kind, checkout_id, event_id, country, scheme, rate_permille, gross_cents, net_cents, vat_cents, month, quarter, evidence, rule, conflict, service, prev_hash, hash, booked_day) values(1, 20000, 'sale', 'ck_routes', 1, 'DE', 'domestic', 190, 5999, 5041, 958, '2026-10', '2026-Q4', 'DE,-,-', 'declared_only', 0, 'x', 'genesis', 'other-run', 20000)",
            );
        } else {
            db.fail_once("insert into tax_journal");
        }
        let problems = ready(crate::tax::tick(&svc.db, &Trust::Anything, T0 + 300));
        db.assert_spent();
        problems
    };
    let met = run(true);
    assert!(
        !met.iter().any(|p| p.contains("could not post")),
        "a race with the approval's posting paged: {met:?}"
    );
    let failed = run(false);
    assert!(
        failed.iter().any(|p| p.contains("could not post")),
        "a posting that failed for another reason must still page: {failed:?}"
    );
}

// ---- MONEY2-12: a cash buyer's refund is bookable --------------------------------------------------

/// The operator's signed `refund` event for the cash checkout `ck_routes`, in the shape
/// `azctl payments cash refund` posts (`cash::refund_event`: its `event_id` and `provider_ref` new
/// for every run), through `/v1/webhook/provider`.
fn cash_refund_event(cents: i64, nonce: &str, created_at: i64) -> Request {
    let body = json!({"event": "refund", "event_id": format!("cash-refund-ck_routes-{nonce}"),
                      "created_at": created_at, "checkout_id": "ck_routes",
                      "amount_cents": cents, "provider_ref": format!("cash-refund-{nonce}"),
                      "method": "cash"})
    .to_string();
    let sig = crate::payments::webhook_signature("whsec_cash", body.as_bytes());
    Request {
        headers: vec![(crate::payments::SIGNATURE_HEADER.into(), sig)],
        ..post("/v1/webhook/provider", &body)
    }
}

/// MONEY2-12 (the old code: no azctl command booked a cash refund, so the sale stayed in the sales
/// journal and the VAT return and the checkout stayed approved): the event the new command posts is
/// taken by the token server's provider webhook for a cash checkout. A part leaves the checkout paid
/// (a goodwill refund), the refunds that reach what was paid reverse it (it issues no more months),
/// each is a `refund` payment event and a reversal in the journal, a repeat of one event id books
/// nothing, and the total cannot pass what was paid.
#[test]
fn x_delta_money2_12_a_cash_refund_event_books_the_refund_and_the_reversal() {
    let (svc, db) = approved_at_t0("cash");
    let refunds = "from payment_events where checkout_id = 'ck_routes' and kind = 'refund'";
    let r = ready(svc.handle(cash_refund_event(599, "n1", T0 + 60), T0 + 60));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(db.count(refunds), 1, "the part is booked");
    assert_eq!(
        status_of(&db).as_deref(),
        Some("approved"),
        "a part leaves it paid"
    );
    // the same event again: nothing more
    let again = ready(svc.handle(cash_refund_event(599, "n1", T0 + 60), T0 + 90));
    assert_eq!(body_of(&again)["duplicate"], true, "{}", body_of(&again));
    assert_eq!(db.count(refunds), 1);
    // the rest: the refunds reach what was paid, the checkout is reversed
    let r = ready(svc.handle(cash_refund_event(5999 - 599, "n2", T0 + 120), T0 + 120));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(db.count(refunds), 2);
    assert_eq!(
        status_of(&db).as_deref(),
        Some("reversed"),
        "the refunds reach what was paid"
    );
    // the books: the sale and its two reversals take the money back
    ready(crate::tax::post(&svc.db, &Trust::Anything, T0 + 180)).expect("posted");
    assert_eq!(
        db.column("select kind from tax_journal order by seq"),
        [
            Some("sale".to_string()),
            Some("reversal".to_string()),
            Some("reversal".to_string())
        ]
    );
    assert_eq!(
        db.column("select sum(gross_cents) from tax_journal")[0].as_deref(),
        Some("0"),
        "the sale is back out of the sales journal"
    );
}

// ---- MONEY3-2: the cap and the threshold of a cash refund are the server's -------------------------

/// The operator's signed event of `kind` (`refund`, `chargeback`) for the cash checkout `ck_routes`
/// with the event id `id`, through `/v1/webhook/provider`.
fn cash_event(kind: &str, id: &str, cents: i64, created_at: i64) -> Request {
    let body = json!({"event": kind, "event_id": id, "created_at": created_at,
                      "checkout_id": "ck_routes", "amount_cents": cents, "provider_ref": id,
                      "method": "cash"})
    .to_string();
    let sig = crate::payments::webhook_signature("whsec_cash", body.as_bytes());
    Request {
        headers: vec![(crate::payments::SIGNATURE_HEADER.into(), sig)],
        ..post("/v1/webhook/provider", &body)
    }
}

/// MONEY3-2 (the old code: the cap of "no more than was paid" was a read in azctl, so two runs that
/// both read "5999 left" were both booked, 8000 refunded of 5999 paid): another run's refund of 4000
/// commits between this run's read and its transaction (`interleave`), and this run's refund of 4000
/// is refused by the server's own check, in the transaction that would book it - 409
/// `refund_over_paid`, nothing written, not even the event's note, so its retry is judged again.
/// The control: without the other run the same event is booked.
#[test]
fn x_delta_money3_2_two_cash_refunds_that_together_pass_what_was_paid_book_only_the_first() {
    let refunds = "from payment_events where checkout_id = 'ck_routes' and kind = 'refund'";
    let (svc, db) = approved_at_t0("cash");
    db.interleave(
        "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref, action)",
        &format!(
            "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref) values({}, 'ck_routes', 'refund', 4000, 'cash-refund-ck_routes-0-4000')",
            azlin_proto::time::day_start(T0)
        ),
    );
    let this = cash_event("refund", "cash-refund-ck_routes-0-4000-b", 4000, T0 + 60);
    let r = ready(svc.handle(this, T0 + 60));
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "refund_over_paid", "{}", body_of(&r));
    assert_eq!(
        db.count(refunds),
        1,
        "only the run that was first is booked"
    );
    assert_eq!(
        db.count("from webhook_events where event_id = 'cash-refund-ck_routes-0-4000-b'"),
        0,
        "the refused run noted nothing: its retry is judged again"
    );
    assert_eq!(status_of(&db).as_deref(), Some("approved"));
    // the control: nobody else booked, the same event is booked
    let (svc, db) = approved_at_t0("cash");
    let this = cash_event("refund", "cash-refund-ck_routes-0-4000-b", 4000, T0 + 60);
    let r = ready(svc.handle(this, T0 + 60));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(db.count(refunds), 1);
}

/// MONEY3-2 (c), K24 (the old code: the plan compared the refunds with the cash booked and the
/// server with the price, so an `activate --accept-short` checkout fully refunded stayed approved and
/// kept issuing months): a checkout activated for 2000 of its 5999 is reversed when the refunds reach
/// the 2000 that were paid - the customer got all the cash back - and not before; no more than the
/// 2000 is booked.
#[test]
fn x_delta_money3_2_a_full_refund_of_an_accepted_short_cash_booking_reverses_the_checkout() {
    let refunds = "from payment_events where checkout_id = 'ck_routes' and kind = 'refund'";
    let (svc, db) = approved_cash_paying(2000);
    let r = ready(svc.handle(cash_event("refund", "r-1", 1000, T0 + 30), T0 + 30));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("approved"),
        "a part of the cash leaves it paid"
    );
    // more than is left of what was paid: refused, though the price is 5999
    let over = ready(svc.handle(cash_event("refund", "r-over", 1001, T0 + 45), T0 + 45));
    assert_eq!(over.status, 409, "{}", body_of(&over));
    assert_eq!(db.count(refunds), 1);
    // the rest of the cash: the refunds reach what was paid
    let r = ready(svc.handle(cash_event("refund", "r-2", 1000, T0 + 60), T0 + 60));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("reversed"),
        "all the cash went back and the checkout still issues months"
    );
    let poll = ready(svc.handle(get("/v1/checkout/ck_routes", ""), T0 + 90));
    assert_eq!(body_of(&poll)["status"], "reversed", "{}", body_of(&poll));
    // the plan's number is the same rule: nothing is left to refund
    let books = ready(crate::payments::refund_books(&svc.db, "ck_routes"))
        .expect("read")
        .expect("the checkout");
    assert_eq!(
        (books.paid, books.refunded, books.booked),
        (2000, 2000, 2000)
    );
    assert_eq!(books.left(), 0);
}

/// MONEY3-2: the books' `paid` is what the money was paid once: the correction of a chargeback
/// that did not stand is a `paid` event too (the journal is append-only) but no cash that can go
/// back, so a refund of more than the cash that came stays refused after such a restore. The
/// threshold of a card checkout is still its price.
#[test]
fn x_delta_money3_2_the_correction_of_a_restored_chargeback_is_not_cash_that_can_go_back() {
    let (svc, db) = approved_at_t0("cash");
    let r = ready(svc.handle(cash_event("chargeback", "cb-1", 5999, T0 + 30), T0 + 30));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(status_of(&db).as_deref(), Some("reversed"), "setup");
    let event = reversal_id(&db, "chargeback");
    ready(crate::payments::restore_reversal(
        &svc.db,
        event,
        crate::payments::Dated::Worker(azlin_proto::units::UnixSecs::new(T0 + 60)),
        None,
    ))
    .expect("restored");
    assert_eq!(status_of(&db).as_deref(), Some("approved"), "setup");
    let books = ready(crate::payments::refund_books(&svc.db, "ck_routes"))
        .expect("read")
        .expect("the checkout");
    assert_eq!(
        books,
        crate::payments::RefundBooks {
            paid: 5999,
            refunded: 0,
            booked: 0
        },
        "the correction of the chargeback was counted as cash paid again"
    );
    let r = ready(svc.handle(cash_event("refund", "r-6000", 6000, T0 + 90), T0 + 90));
    assert_eq!(r.status, 409, "{}", body_of(&r));
    // a card checkout: its price, as before
    let (svc, _db) = approved_card();
    let books = ready(crate::payments::refund_books(&svc.db, "ck_routes"))
        .expect("read")
        .expect("the checkout");
    assert_eq!((books.paid, books.refunded), (5999, 0));
}

// ---- MONEY3-4 / MONEY3-5: a restored reversal is no standing one; a never-approved checkout stays reversed ----

/// Restores reversal `event` on the Worker's clock at `at`.
fn restore_at(
    svc: &Service<crate::sqlite_db::Sqlite>,
    event: i64,
    at: i64,
) -> crate::payments::Restored {
    ready(crate::payments::restore_reversal(
        &svc.db,
        event,
        crate::payments::Dated::Worker(azlin_proto::units::UnixSecs::new(at)),
        None,
    ))
    .expect("restored")
}

/// A Stripe refund `id` of `cents` of `ck_routes`'s payment.
fn refund_of(id: &str, cents: i64) -> Value {
    json!({"id": id, "object": "refund", "amount": cents, "payment_intent": "pi_w1",
           "metadata": {"provider_ref": REF}, "status": "succeeded"})
}

/// MONEY3-4 (a): the old restore approved a checkout again only when EVERY reversal row of it had a
/// correction, so a goodwill refund of 5.00 that was never meant to reverse anything kept a wrongly
/// booked chargeback's checkout reversed, and the plan's only way out was to "restore" the goodwill
/// refund too (booking a sale of 5.00 that really went back). The restore applies the rule
/// `record_reversal` applies the other way: nothing that STANDS reverses the checkout - no chargeback
/// or return without a correction, the refunds without one below what was paid - and the plan
/// (`restore_approval`, the same expressions) says the same before it is written. A refund that
/// still reaches what was paid keeps it reversed, and restoring that one approves it.
#[test]
fn x_delta_money3_4_a_refund_that_stands_below_what_was_paid_does_not_keep_a_restored_chargeback_reversed(
) {
    use crate::payments::Approval;
    // a goodwill refund of 599 of 5999, then a wrong chargeback
    let (svc, db) = approved_card();
    ready(svc.handle(
        stripe_event("evt_good", "refund.created", refund_of("re_good", 599)),
        T0 + 30,
    ));
    assert_eq!(status_of(&db).as_deref(), Some("approved"), "setup: a part");
    ready(svc.handle(
        stripe_event("evt_du", "charge.dispute.created", dispute()),
        T0 + 60,
    ));
    assert_eq!(status_of(&db).as_deref(), Some("reversed"), "setup");
    let chargeback = reversal_id(&db, "chargeback");
    assert_eq!(
        ready(crate::payments::restore_approval(&svc.db, chargeback)).expect("plan"),
        Some(Approval::Yes),
        "the plan judges what the statement will"
    );
    assert_eq!(
        restore_at(&svc, chargeback, T0 + 90),
        crate::payments::Restored::Booked { approved: true }
    );
    assert_eq!(
        status_of(&db).as_deref(),
        Some("approved"),
        "a refund below what was paid kept the checkout reversed"
    );
    // a refund that still reaches what was paid, and a chargeback: restoring the chargeback is not enough
    let (svc, db) = approved_card();
    ready(svc.handle(
        stripe_event("evt_full", "refund.created", refund_of("re_full", 5999)),
        T0 + 30,
    ));
    ready(svc.handle(
        stripe_event("evt_du", "charge.dispute.created", dispute()),
        T0 + 60,
    ));
    let (refund, chargeback) = (reversal_id(&db, "refund"), reversal_id(&db, "chargeback"));
    assert_eq!(
        ready(crate::payments::restore_approval(&svc.db, chargeback)).expect("plan"),
        Some(Approval::Stands {
            returns: vec![],
            refunds: vec![refund]
        })
    );
    assert_eq!(
        restore_at(&svc, chargeback, T0 + 90),
        crate::payments::Restored::Booked { approved: false }
    );
    assert_eq!(status_of(&db).as_deref(), Some("reversed"));
    assert_eq!(
        ready(crate::payments::restore_approval(&svc.db, refund)).expect("plan"),
        Some(Approval::Yes)
    );
    assert_eq!(
        restore_at(&svc, refund, T0 + 120),
        crate::payments::Restored::Booked { approved: true }
    );
    assert_eq!(status_of(&db).as_deref(), Some("approved"));
}

/// MONEY3-4 (c): a debit's first failure was a return that did not stand and the operator restored it;
/// the debit fails again, under a NEW event id and the same PaymentIntent. The old key dedupe found
/// the restored row under the key and booked nothing, so the payer whose bank returned the debit for
/// real kept the drive and the months. Now the restored one is no repeat: the second failure is a
/// reversal of its own, booked under a reference of its own (the books hold one per checkout, kind
/// and reference); a third delivery of that failure under yet another id is a repeat of the one that
/// stands.
#[test]
fn x_delta_money3_4_a_debit_whose_first_failure_was_restored_and_fails_again_is_booked() {
    let db = crate::sqlite_db::Sqlite::new();
    checkout_at(&db, "stripe", "sepa_debit", "approved", false);
    let svc = sqlite_server_on(&db, pi_state("requires_payment_method"));
    let failed = |id: &str, at: i64| {
        let r = ready(svc.handle(
            stripe_event(id, "payment_intent.payment_failed", pi_failed()),
            at,
        ));
        assert_eq!(r.status, 200, "{}", body_of(&r));
    };
    failed("evt_f1", T0);
    assert_eq!(status_of(&db).as_deref(), Some("reversed"), "setup");
    let first = reversal_id(&db, "sepa_return");
    assert_eq!(
        restore_at(&svc, first, T0 + 30),
        crate::payments::Restored::Booked { approved: true }
    );
    assert_eq!(status_of(&db).as_deref(), Some("approved"), "setup");
    // the debit fails again: a new event, the same payment
    failed("evt_f2", T0 + 60);
    assert_eq!(
        status_of(&db).as_deref(),
        Some("reversed"),
        "the second failure of a debit whose first was restored was dropped as a repeat"
    );
    assert_eq!(
        db.column("select provider_ref from payment_events where kind = 'sepa_return' order by id"),
        [Some("pi_w1".to_string()), Some("pi_w1~2".to_string())]
    );
    // the same failure again, under a third event id: the reversal that stands counts once
    failed("evt_f3", T0 + 90);
    assert_eq!(
        db.count("from payment_events where kind = 'sepa_return'"),
        2
    );
}

/// MONEY3-4 (d): after the restore of a partial refund the receipt of `GET /v1/checkout/{id}` is
/// the sale, not the correction (which the tick books as a sale of the refund's amount, dated the day
/// of the restore): the old `last_sale` took the newest entry that is no reversal.
#[test]
fn x_delta_money3_4_the_receipt_after_a_partial_refund_restore_is_the_sale() {
    let (svc, db) = approved_card();
    ready(svc.handle(
        stripe_event("evt_good", "refund.created", refund_of("re_good", 599)),
        T0 + 30,
    ));
    let refund = reversal_id(&db, "refund");
    restore_at(&svc, refund, T0 + 60);
    ready(crate::tax::post(&svc.db, &Trust::Anything, T0 + 90)).expect("posted");
    assert_eq!(
        db.column("select kind from tax_journal order by seq"),
        [
            Some("sale".to_string()),
            Some("reversal".to_string()),
            Some("sale".to_string())
        ],
        "setup: the correction is a sale entry"
    );
    let r = ready(svc.handle(get("/v1/checkout/ck_routes", ""), T0 + 120));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        body_of(&r)["receipt"]["gross_cents"],
        5999,
        "the receipt is the 5.99 correction's: {}",
        body_of(&r)
    );
}

/// MONEY3-5 (the old code: restore approved whatever was `reversed`): a refund's webhook is delivered
/// before the payment's (the order `late_sale` exists for), the payment books a sale and hands nothing
/// out, and the refund then fails - `refund.failed`, or `payments restore`. The old restore approved the
/// checkout: the poll answered `approved` with no sealed signup, `issue` refused its key, and the payer
/// had paid for nothing while the operator saw "approved again". Now the correction is booked (the
/// money did not go back), the checkout stays reversed, and the plan says it was never approved.
#[test]
fn x_delta_money3_5_a_restore_of_a_checkout_that_was_never_approved_leaves_it_reversed() {
    use crate::payments::Approval;
    let (svc, db) = sqlite_server();
    checkout_row(&db, "pending", false);
    pool_slot(&db);
    let r = ready(svc.handle(stripe_event("evt_re", "refund.created", refund()), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let r = ready(svc.handle(
        stripe_event("evt_paid", "checkout.session.completed", completed()),
        T0 + 30,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(status_of(&db).as_deref(), Some("reversed"), "setup");
    assert_eq!(
        db.count("from signup_handoff"),
        0,
        "setup: nothing was handed out"
    );
    let refund = reversal_id(&db, "refund");
    assert_eq!(
        ready(crate::payments::restore_approval(&svc.db, refund)).expect("plan"),
        Some(Approval::NeverApproved)
    );
    // the refund failed at the provider
    let r = ready(svc.handle(
        stripe_event("evt_failed", "refund.failed", refund_as("failed")),
        T0 + 60,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        db.count("from payment_events where kind = 'paid' and provider_ref like 'restore:%'"),
        1,
        "the correction is booked: the money did not go back"
    );
    assert_eq!(
        status_of(&db).as_deref(),
        Some("reversed"),
        "a checkout nothing was handed out for was approved"
    );
    assert_eq!(db.count("from signup_handoff"), 0);
}

// ---- MONEY3-8: a page is noted only once it is written -----------------------------------------------

/// MONEY3-8 (the old code: `short_payments` marked the rows it counted as paged at the START of the
/// tick and the events were written at its END, so a Turso 503 or a cut invocation between them lost the
/// page while its marks stayed - a payer charged less than asked, a checkout that waits for ever, never
/// paged again): the tick's write of its events fails once; the short payment is NOT noted, and the next
/// tick pages it - once, the one after that says nothing more. Entered through the webhook route and
/// the tick.
#[test]
fn x_delta_money3_8_a_short_payment_whose_page_was_not_written_is_paged_by_the_next_tick() {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "pending", false);
    let mut short = completed();
    short["amount_total"] = json!(599);
    let r = ready(svc.handle(
        stripe_event("evt_short", "checkout.session.completed", short),
        T0,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let paged = || {
        db.count("from node_events where node_id = 0 and level = 'error' and kind = 'token_tick' and message like '%arrived for less than a checkout asks%'")
    };
    let unnoted = || {
        db.count("from payment_events where kind = 'declined' and (action is null or action = '')")
    };
    assert_eq!(unnoted(), 1, "setup: a short payment waits for its page");
    // the write of the tick's events fails once
    db.fail_once("insert into node_events");
    ready(svc.tick(T0 + 600, &crate::SchedulerToken::scheduler()));
    db.assert_spent();
    assert_eq!(paged(), 0, "the page was written though its write failed");
    assert_eq!(
        unnoted(),
        1,
        "the short payment was noted as paged though no page was written"
    );
    // the next tick pages it, once
    ready(svc.tick(T0 + 1200, &crate::SchedulerToken::scheduler()));
    assert_eq!(paged(), 1, "the short payment was never paged");
    assert_eq!(unnoted(), 0, "noted once it was paged");
    ready(svc.tick(T0 + 1800, &crate::SchedulerToken::scheduler()));
    assert_eq!(paged(), 1, "paged again");
}

// ---- MONEY3-9: a failed debit nobody could read back is said ----------------------------------------------

/// MONEY3-9 (the old code: a failure of an approved SEPA checkout whose PaymentIntent the provider's read
/// could not answer for good - the restricted key lost the read, or the provider answered 403/404 -
/// took the keep arm: a `declined` row and a log line nobody keeps, no page, no return, the payer whose
/// bank returned the debit kept the drive and the months): the keep stays - the books never carry a
/// return nobody saw - but each such failure is a tick event naming how many there are, and its
/// `declined` row names it for `azctl payments list --kind declined`. The control: a read that answers
/// "succeeded" is an earlier attempt's repeat, kept without a word. Entered through the webhook route.
#[test]
fn x_delta_money3_9_a_failed_debit_that_cannot_be_read_back_is_kept_and_said() {
    let said = |db: &crate::sqlite_db::Sqlite| {
        db.count("from node_events where node_id = 0 and level = 'error' and kind = 'token_tick' and message like '%could not be read back%'")
    };
    let db = crate::sqlite_db::Sqlite::new();
    checkout_at(&db, "stripe", "sepa_debit", "approved", false);
    let svc = sqlite_server_on(&db, vec![("payment_intents/pi_w1", 403, json!({}))]);
    let r = ready(svc.handle(
        stripe_event("evt_f1", "payment_intent.payment_failed", pi_failed()),
        T0,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("approved"),
        "unchanged: fail closed"
    );
    assert_eq!(reversals_of(&db), Vec::<Option<String>>::new());
    assert_eq!(
        said(&db),
        1,
        "a failed debit nobody could read was only logged"
    );
    assert_eq!(
        db.column("select message from node_events where node_id = 0 and kind = 'token_tick'")[0]
            .as_deref()
            .map(|m| m.contains("1 failed debit(s)")),
        Some(true),
        "the count is named"
    );
    assert_eq!(
        db.count(&format!(
            "from payment_events where kind = 'declined' and reason like '{}%'",
            crate::providers::routes::UNREAD_DEBIT_FAILURE
        )),
        1,
        "the row that names it"
    );
    // a second failure of the same payment under another event: counted, said again with the count
    let r = ready(svc.handle(
        stripe_event("evt_f2", "payment_intent.payment_failed", pi_failed()),
        T0 + 60,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(said(&db), 2);
    assert_eq!(
        db.column("select message from node_events where node_id = 0 and kind = 'token_tick' order by id desc limit 1")
            [0]
        .as_deref()
        .map(|m| m.contains("2 failed debit(s)")),
        Some(true)
    );
    // the control: the read answers "succeeded", the failure is an earlier attempt's: kept, not said
    let db = crate::sqlite_db::Sqlite::new();
    checkout_at(&db, "stripe", "sepa_debit", "approved", false);
    let svc = sqlite_server_on(&db, pi_state("succeeded"));
    ready(svc.handle(
        stripe_event("evt_f1", "payment_intent.payment_failed", pi_failed()),
        T0,
    ));
    assert_eq!(status_of(&db).as_deref(), Some("approved"));
    assert_eq!(
        said(&db),
        0,
        "a failure the provider says did not happen is no page"
    );
    // a card's failure after the approval is no debit's: kept, not said either
    let (svc, db) = approved_card();
    ready(svc.handle(
        stripe_event("evt_cf", "payment_intent.payment_failed", pi_failed()),
        T0 + 60,
    ));
    assert_eq!(said(&db), 0);
}

// ---- MONEY3-7: the reconcile's batch is not held by checkouts it cannot read --------------------------

/// A pending checkout `id` of `provider` with the session `session`, made `age_days` days before
/// [`T0`] (the minimum a reconcile reads).
fn pending_of(
    db: &crate::sqlite_db::Sqlite,
    id: &str,
    provider: &str,
    session: &str,
    reference: &str,
    age_days: i64,
) {
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency, provider, provider_ref, provider_method, recurring, provider_session) values('{id}', '1TB', 'card', 12, 5999, 'DE', 190, 'pending', {}, 'EUR', '{provider}', '{reference}', 'card', 0, '{session}')",
        T0 - age_days * 86_400
    ));
}

/// The Stripe session of `ck_routes` as a read of it answers, paid.
fn paid_session() -> Value {
    json!({"id": "cs_a", "object": "checkout.session", "status": "complete",
           "payment_status": "paid", "client_reference_id": REF, "amount_total": 5999,
           "currency": "eur", "payment_intent": "pi_w1"})
}

/// `ck_routes` pending on its session `cs_a`, made a day before [`T0`], with a pool drive.
fn waiting_paid_checkout(db: &crate::sqlite_db::Sqlite) {
    checkout_at(db, "stripe", "card", "pending", false);
    db.exec(&format!(
        "update checkouts set provider_session = 'cs_a', created_at = {} where id = 'ck_routes'",
        T0 - 86_400
    ));
    pool_slot(db);
}

/// MONEY3-7 (the old code: the hourly batch was the 20 OLDEST pending checkouts with a session, and a
/// provider this server holds no settings for (removed, never configured here, a key missing) left
/// 20 of them for up to 90 days - the retention - that sorted first and were skipped unread each
/// hour, so the paid checkout of a provider that is configured, the lost webhook the reconcile is
/// for, was never reached): 20 old pending checkouts of an unknown provider and one paid checkout of a
/// known one - the next run approves the paid one. The unknown provider's rows take no place in the
/// batch, and end at their days, said once with how many.
#[test]
fn x_delta_money3_7_checkouts_of_a_provider_nobody_reads_do_not_hold_back_a_paid_one() {
    let (_, db) = sqlite_server();
    waiting_paid_checkout(&db);
    for n in 0..20 {
        pending_of(
            &db,
            &format!("ck_gone_{n}"),
            "gonepay",
            &format!("cs_g{n}"),
            &format!("pr_gone{n}"),
            3,
        );
    }
    let svc = sqlite_server_on(&db, vec![("checkout/sessions/cs_a", 200, paid_session())]);
    let problems = ready(crate::providers::routes::reconcile(&svc, T0));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(
        status_of(&db).as_deref(),
        Some("approved"),
        "the paid checkout waited behind 20 checkouts of a provider nobody reads"
    );
    assert_eq!(
        db.count("from checkouts where provider = 'gonepay' and status = 'pending'"),
        20,
        "within their days they are left as they are"
    );
    // past their days they end, said once with how many
    let later = sqlite_server_on(&db, vec![]);
    let problems = ready(crate::providers::routes::reconcile(&later, T0 + 6 * 86_400));
    assert!(
        problems
            .iter()
            .any(|p| p
                .contains("20 pending checkout(s) of a provider this server has no settings for")),
        "{problems:?}"
    );
    assert_eq!(
        db.count("from checkouts where provider = 'gonepay' and status = 'expired'"),
        20
    );
}

/// MONEY3-7, the batch of a provider that IS configured: 25 older pending checkouts whose sessions
/// cannot be read (the provider answers 503 for them) fill the window of the 20 oldest, and the
/// paid checkout behind them was never read. The cursor, kept in the control database (MONEY5-3), walks
/// the list: the first run reads the first 20 and reaches no further, the next hour reads on from there
/// and approves it.
#[test]
fn x_delta_money3_7_the_batch_walks_past_checkouts_it_cannot_read() {
    let (_, db) = sqlite_server();
    waiting_paid_checkout(&db);
    for n in 0..25 {
        pending_of(
            &db,
            &format!("ck_u_{n:02}"),
            "stripe",
            &format!("cs_u{n}"),
            &format!("pr_u{n}"),
            3,
        );
    }
    let svc = sqlite_server_on(
        &db,
        vec![
            ("checkout/sessions/cs_u", 503, json!({})),
            ("checkout/sessions/cs_a", 200, paid_session()),
        ],
    );
    let first = ready(crate::providers::routes::reconcile(&svc, T0));
    assert_eq!(
        first
            .iter()
            .filter(|p| p.starts_with("reconcile: stripe"))
            .count(),
        20,
        "{first:?}"
    );
    assert_eq!(
        status_of(&db).as_deref(),
        Some("pending"),
        "not reached yet"
    );
    let second = ready(crate::providers::routes::reconcile(&svc, T0 + 3600));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("approved"),
        "the same 20 oldest were read again and the paid checkout never: {second:?}"
    );
    // the list is at its end: the next run starts at the oldest again
    let third = ready(crate::providers::routes::reconcile(&svc, T0 + 7200));
    assert_eq!(
        third
            .iter()
            .filter(|p| p.starts_with("reconcile: stripe"))
            .count(),
        20,
        "{third:?}"
    );
}

// ---- MONEY3-3: the sale is posted with the approval only when its country can no longer move -------------

/// MONEY3-3 (the old code: `post_booked` ran right after every approval, so a card payment approved by
/// `checkout.session.completed` was posted before `charge.succeeded` - which alone carries the card's
/// country - and the append-only journal kept `evidence = declared,ip,-` for good): a buyer who declared
/// Germany, browses from France and pays with a French card is booked in France, with France's rate
/// and receipt, not on the fallback country of the two items that disagree. The approving event comes
/// first, the app's first poll finds no receipt yet (the app waits for it), the card's event follows,
/// and the tick posts the entry from all the evidence. Entered through the webhook route, the poll and
/// the tick.
#[test]
fn x_delta_money3_3_a_card_approved_before_its_instrument_event_is_booked_in_the_instruments_country(
) {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "pending", false);
    pool_slot(&db);
    let day = T0.div_euclid(86_400);
    db.exec(&format!(
        "insert into tax_evidence(checkout_id, item, country, day) values('ck_routes', 'declared', 'DE', {day}), ('ck_routes', 'ip', 'FR', {day})"
    ));
    let r = ready(svc.handle(
        stripe_event("evt_paid", "checkout.session.completed", completed()),
        T0,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let first = body_of(&ready(
        svc.handle(get("/v1/checkout/ck_routes", ""), T0 + 3),
    ));
    assert_eq!(first["status"], "approved", "{first}");
    assert!(
        first["receipt"].is_null(),
        "the sale was posted before the card's own event could say its country: {first}"
    );
    assert_eq!(db.count("from tax_journal"), 0, "nothing posted yet");
    // the card's own event: its country is France
    let charge = json!({"id": "ch_1", "object": "charge", "amount": 5999, "currency": "eur",
                        "payment_intent": "pi_w1",
                        "payment_method_details": {"type": "card",
                            "card": {"brand": "visa", "country": "FR", "last4": "4242"}}});
    let r = ready(svc.handle(
        stripe_event("evt_charge", "charge.succeeded", charge),
        T0 + 2,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    // the tick posts the sale from all the evidence
    let problems = ready(crate::tax::tick(&svc.db, &Trust::Anything, T0 + 300));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(
        db.column("select country from tax_journal order by seq"),
        [Some("FR".to_string())],
        "the sale was booked on the evidence of the approving event alone"
    );
    let after = body_of(&ready(
        svc.handle(get("/v1/checkout/ck_routes", ""), T0 + 301),
    ));
    assert_eq!(after["receipt"]["country"], "FR", "{after}");
}

/// MONEY3-3, the other end: where no instrument can come - cash by post - the approval still posts
/// its sale at once (the first poll names it, as MONEY2-3 has it).
#[test]
fn x_delta_money3_3_a_cash_approval_still_posts_its_sale_at_once() {
    let (svc, db) = approved_at_t0("cash");
    assert_eq!(db.count("from tax_journal"), 1, "posted by the approval");
    let first = body_of(&ready(
        svc.handle(get("/v1/checkout/ck_routes", ""), T0 + 3),
    ));
    assert!(first["receipt"].is_object(), "{first}");
}

/// MONEY5-2 (the old code: `post_booked` was `post`, which books EVERY unbooked event, so the guard of
/// MONEY3-3 held for the approval's own sale only): a buyer who declared Germany, browses from France and
/// pays with a French card is approved by `checkout.session.completed`, and the card's own event,
/// `charge.succeeded`, is still on its way, so the approval posts nothing. In that moment another payment is
/// approved - here the operator's cash activation of months for a drive the payer has - and ITS posting
/// booked the card sale too, on the fallback country of the two items that disagree, for good. The posting
/// an approval makes now stops before a sale that still waits for its card, whoever's approval it is: the
/// cash sale waits behind it (the journal is in event order and the next run starts after the highest
/// event booked, so an event posted past a sale left behind would never be booked), and when the card's
/// event has come the tick books both - the card sale in France. A card whose country never comes is
/// booked by the tick all the same, as before (the two-day backstop pages what no tick can book). The
/// control: a voucher, which has no instrument, is posted at its approval at once.
#[test]
fn x_delta_money5_2_another_approval_does_not_post_a_card_sale_that_still_waits_for_its_instrument()
{
    // a card sale `ck_routes` approved by the event that does not carry the card's country
    let card_waiting = || {
        let (svc, db) = sqlite_server();
        checkout_row(&db, "pending", false);
        pool_slot(&db);
        let day = T0.div_euclid(86_400);
        db.exec(&format!(
            "insert into tax_evidence(checkout_id, item, country, day) values('ck_routes', 'declared', 'DE', {day}), ('ck_routes', 'ip', 'FR', {day})"
        ));
        let r = ready(svc.handle(
            stripe_event("evt_paid", "checkout.session.completed", completed()),
            T0,
        ));
        assert_eq!(r.status, 200, "{}", body_of(&r));
        assert_eq!(status_of(&db).as_deref(), Some("approved"), "setup");
        assert_eq!(
            db.count("from tax_journal"),
            0,
            "setup: waits for its country"
        );
        (svc, db)
    };
    // another payment, approved meanwhile: the operator's signed `paid` event for a cash checkout of
    // months for a drive its payer has (no pool drive), as `azctl payments cash activate` posts it
    let cash_activated = |svc: &Service<crate::sqlite_db::Sqlite>,
                          db: &crate::sqlite_db::Sqlite| {
        let (_, public) = azlin_proto::claim::generate();
        let day = T0.div_euclid(86_400);
        db.exec(&format!(
            "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency, claim_key, tokens_only) values('ck_cash', '1TB', 'cash', 1, 599, 'DE', 190, 'awaiting_cash', {}, 'EUR', '{}', 1)",
            T0 - 10 * 86_400,
            crate::claim_key_tests::row("ck_cash", &public)
        ));
        db.exec(&format!(
            "insert into tax_evidence(checkout_id, item, country, day) values('ck_cash', 'declared', 'DE', {day})"
        ));
        svc.cfg.lock().unwrap().webhook_secret = Some("whsec_cash".into());
        let body = json!({"event": "paid", "event_id": "cash-ck_cash", "created_at": T0 + 30,
                          "checkout_id": "ck_cash", "amount_cents": 599, "provider_ref": "cash"})
        .to_string();
        let sig = crate::payments::webhook_signature("whsec_cash", body.as_bytes());
        let event = Request {
            headers: vec![(crate::payments::SIGNATURE_HEADER.into(), sig)],
            ..post("/v1/webhook/provider", &body)
        };
        let r = ready(svc.handle(event, T0 + 30));
        assert_eq!(r.status, 200, "{}", body_of(&r));
        assert_eq!(
            db.column("select status from checkouts where id = 'ck_cash'")[0].as_deref(),
            Some("approved"),
            "setup: the cash checkout is approved"
        );
    };
    let booked = |db: &crate::sqlite_db::Sqlite, column: &str| {
        db.column(&format!("select {column} from tax_journal order by seq"))
    };
    let charge = json!({"id": "ch_1", "object": "charge", "amount": 5999, "currency": "eur",
                        "payment_intent": "pi_w1",
                        "payment_method_details": {"type": "card",
                            "card": {"brand": "visa", "country": "FR", "last4": "4242"}}});

    // the card's country comes after the cash approval: the tick books both, the card sale in France
    let (svc, db) = card_waiting();
    cash_activated(&svc, &db);
    assert_eq!(
        db.count("from tax_journal"),
        0,
        "the cash approval posted the card sale, whose country had not come: {:?}",
        booked(&db, "checkout_id")
    );
    let r = ready(svc.handle(
        stripe_event("evt_charge", "charge.succeeded", charge),
        T0 + 40,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let problems = ready(crate::tax::tick(&svc.db, &Trust::Anything, T0 + 300));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(
        booked(&db, "checkout_id"),
        [Some("ck_routes".to_string()), Some("ck_cash".to_string())],
        "the journal is in event order"
    );
    assert_eq!(
        booked(&db, "country"),
        [Some("FR".to_string()), Some("DE".to_string())],
        "the card sale was booked on the evidence of the approving event alone"
    );

    // the card's country never comes: the tick books the sale on what there is, as before
    let (svc, db) = card_waiting();
    cash_activated(&svc, &db);
    assert_eq!(db.count("from tax_journal"), 0, "still held");
    let problems = ready(crate::tax::tick(&svc.db, &Trust::Anything, T0 + 300));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(db.count("from tax_journal"), 2, "the tick books both");
    assert_eq!(
        db.column("select evidence from tax_journal where checkout_id = 'ck_routes'")[0].as_deref(),
        Some("DE,FR,-")
    );

    // the control: a voucher has no instrument - posted at its approval, nothing to wait for
    let (svc, db) = sqlite_server();
    checkout_at(&db, "stripe", "multibanco", "pending", false);
    pool_slot(&db);
    let r = ready(svc.handle(
        stripe_event("evt_paid", "checkout.session.completed", completed()),
        T0,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(status_of(&db).as_deref(), Some("approved"), "setup");
    assert_eq!(
        db.count("from tax_journal"),
        1,
        "a voucher posts at its approval"
    );
}

// ---- MONEY5-3: the reconcile's cursor is in the database, not in one isolate's memory -------------------

/// MONEY5-3 (the old code: the cursor of the reconcile's walk was `State::reconcile_after`, the memory of
/// one Worker isolate, and an isolate recycled between two ticks - a cron-run Worker is - read the same
/// oldest 20 again and again): 25 older pending checkouts of a configured provider whose sessions cannot
/// be read fill the window of the 20 oldest, and the paid checkout behind them is reached only by a run
/// that knows where the last one stopped. Every run here is ANOTHER server over the one database, as
/// another isolate is, with none of the earlier one's memory: the first reads the first 20 and reaches no
/// further; the second reads on from the cursor the first left in the control database and approves the
/// paid one; the third finds the list at its end and starts at the oldest again.
#[test]
fn x_delta_money5_3_a_recycled_isolate_walks_on_from_the_cursor_the_last_run_left_in_the_database()
{
    let (_, db) = sqlite_server();
    waiting_paid_checkout(&db);
    for n in 0..25 {
        pending_of(
            &db,
            &format!("ck_u_{n:02}"),
            "stripe",
            &format!("cs_u{n}"),
            &format!("pr_u{n}"),
            3,
        );
    }
    let api = || {
        vec![
            ("checkout/sessions/cs_u", 503, json!({})),
            ("checkout/sessions/cs_a", 200, paid_session()),
        ]
    };
    let unread = |problems: &[String]| {
        problems
            .iter()
            .filter(|p| p.starts_with("reconcile: stripe"))
            .count()
    };
    // the first isolate: the 20 oldest, none of them readable
    let first = ready(crate::providers::routes::reconcile(
        &sqlite_server_on(&db, api()),
        T0,
    ));
    assert_eq!(unread(&first), 20, "{first:?}");
    assert_eq!(
        status_of(&db).as_deref(),
        Some("pending"),
        "not reached yet"
    );
    // it is recycled: the next run is a server that was never told where the last one stopped
    let second = ready(crate::providers::routes::reconcile(
        &sqlite_server_on(&db, api()),
        T0 + 3600,
    ));
    assert_eq!(
        status_of(&db).as_deref(),
        Some("approved"),
        "the same 20 oldest were read again and the paid checkout never: {second:?}"
    );
    assert_eq!(unread(&second), 5, "the five between were read: {second:?}");
    // the list was at its end: the next isolate starts at the oldest again
    let third = ready(crate::providers::routes::reconcile(
        &sqlite_server_on(&db, api()),
        T0 + 7200,
    ));
    assert_eq!(unread(&third), 20, "{third:?}");
}

// ---- MONEY3-6: a correction is dated by a server clock, never by the operator's computer -----------------

/// The control database's day now (its clock: `strftime('%s','now')` is what `DB_NOW_SQL` reads).
fn database_day(db: &crate::sqlite_db::Sqlite) -> i64 {
    db.column("select cast(strftime('%s','now') as integer) - cast(strftime('%s','now') as integer) % 86400")[0]
        .as_deref()
        .and_then(|d| d.parse().ok())
        .expect("the database's day")
}

/// MONEY3-6 (the old code: `restore_reversal` took its caller's clock, and `azctl payments restore`
/// gave it the operator's computer's: a laptop a day behind or ahead restored a reversal on the last
/// day of a VAT quarter and the correction's `at` - the day the journal books the sale on - was the
/// other quarter's, though `payment_events.at` is the Worker's stamp): the operator's path
/// (`Dated::Database`) dates the correction by the control database's clock, read in the transaction;
/// a webhook (`Dated::Worker`) still dates it by the Worker's own second.
#[test]
fn x_delta_money3_6_a_restore_dates_its_correction_by_the_database_or_the_worker_never_the_operator(
) {
    let at_of = |db: &crate::sqlite_db::Sqlite, event: i64| -> i64 {
        db.column(&format!(
            "select at from payment_events where kind = 'paid' and provider_ref = 'restore:{event}'"
        ))[0]
            .as_deref()
            .and_then(|d| d.parse().ok())
            .expect("the correction's day")
    };
    // the operator's path: the database's day, whatever the caller's clock says (T0 is weeks old)
    let (svc, db) = approved_card();
    ready(svc.handle(
        stripe_event("evt_du", "charge.dispute.created", dispute()),
        T0 + 30,
    ));
    let event = reversal_id(&db, "chargeback");
    let before = database_day(&db);
    let done = ready(crate::payments::restore_reversal(
        &svc.db,
        event,
        crate::payments::Dated::Database,
        None,
    ))
    .expect("restored");
    let after = database_day(&db);
    assert_eq!(done, crate::payments::Restored::Booked { approved: true });
    let at = at_of(&db, event);
    assert!(
        at == before || at == after,
        "the correction carries day {at}, the database's is {before}"
    );
    assert_ne!(
        at,
        azlin_proto::time::day_start(T0 + 30),
        "dated by the caller's second"
    );
    // a webhook's path: the Worker's own second
    let (svc, db) = approved_card();
    ready(svc.handle(stripe_event("evt_re", "refund.created", refund()), T0 + 30));
    let event = reversal_id(&db, "refund");
    let worker = T0 + 2 * 86_400 + 5;
    ready(crate::payments::restore_reversal(
        &svc.db,
        event,
        crate::payments::Dated::Worker(azlin_proto::units::UnixSecs::new(worker)),
        None,
    ))
    .expect("restored");
    assert_eq!(at_of(&db, event), azlin_proto::time::day_start(worker));
}

// ---- INTEGRITY3-7: the two-day backstop pages a journal that fails every tick on a unique key ----------------

/// INTEGRITY3-7: since `13ef8d9d2` a tick that meets the row or the `seq` another run booked (UNIQUE) is
/// no stopped journal and raises no page of its own - right for the approval's own race - and no test
/// pinned that the other net still holds when the UNIQUE failure never goes away: a gap or a
/// duplicate in the journal's `seq` or hash chain makes EVERY tick's insert fail the same way, the
/// event is never booked, and the only thing that says so is the two-day backstop (`unbooked_old`). A
/// payment three days old that no tick can book, three ticks each met by a row at the `seq` it takes
/// (another writer's, committed just before the insert): none says "could not post", every one says
/// the event is older than two days and not in the journal, and the event is still unbooked.
#[test]
fn x_delta_integrity3_7_a_journal_that_fails_every_tick_on_a_unique_key_is_paged_by_the_backstop() {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "approved", false);
    db.exec(&format!(
        "insert into payment_events(id, at, checkout_id, kind, amount_cents, vat_country) values(1, {}, 'ck_routes', 'paid', 5999, 'DE')",
        azlin_proto::time::day_start(T0 - 3 * 86_400)
    ));
    // another writer's row at the `seq` the tick takes: a UNIQUE failure of its insert, every tick
    let blocker = |seq: i64| {
        format!(
            "insert into tax_journal(seq, day, kind, checkout_id, event_id, country, scheme, rate_permille, gross_cents, net_cents, vat_cents, month, quarter, evidence, rule, conflict, service, prev_hash, hash, booked_day) values({seq}, 20000, 'sale', 'ck_other', null, 'DE', 'domestic', 190, 100, 84, 16, '2026-10', '2026-Q4', 'DE,-,-', 'declared_only', 0, 'x', 'genesis', 'blocker-{seq}', 20000)"
        )
    };
    for round in 0..3 {
        db.interleave("insert into tax_journal(", &blocker(round + 1));
        let problems = ready(crate::tax::tick(
            &svc.db,
            &Trust::Anything,
            T0 + 300 * (round + 1),
        ));
        db.assert_spent();
        assert!(
            !problems.iter().any(|p| p.contains("could not post")),
            "round {round}: a UNIQUE failure is no stopped journal: {problems:?}"
        );
        assert!(
            problems
                .iter()
                .any(|p| p.contains("older than two days and not in the tax journal")),
            "round {round}: the backstop did not page the event no tick can book: {problems:?}"
        );
    }
    assert_eq!(
        db.count("from tax_journal where event_id = 1"),
        0,
        "the event stayed unbooked"
    );
}

// ---- X-AR3-M1: money that arrived after its checkout closed pages until a refund answers it ------

/// One run of the watcher, as the Worker runs it, over the token server's database.
fn watcher_run(svc: &Service<crate::sqlite_db::Sqlite>, at: i64) -> azlin_proto::watcher::Outcome {
    ready(azlin_proto::watcher::run_once(&svc.db, at, None)).expect("a watcher run")
}

/// The keys of the pages a run opened.
fn opened(out: &azlin_proto::watcher::Outcome) -> Vec<String> {
    out.opened.iter().map(|a| a.key()).collect()
}

/// X-AR3-M1: a customer pays after the checkout expired. The token server books it with an action
/// that tells the operator to refund it - and raised no page: `payment-reversal` counts only SEPA
/// returns and chargebacks with no decision, the log line is a console line. The REAL webhook books
/// the payment and the REAL watcher run over the same database opens `late-payment`, keeps it open
/// while the refund is not booked, and resolves it once the provider's webhook has booked the refund:
/// the refund is the condition, never a clock (the first run is two weeks after the payment).
#[test]
fn x_ar3_m1_a_payment_after_its_checkout_closed_pages_until_its_refund_is_booked() {
    let (svc, db) = sqlite_server();
    checkout_row(&db, "expired", false);
    intent_paid(&svc, "evt_pi_1", "pi_1", T0);
    assert_eq!(
        paid_rows(&db),
        [(
            Some(REF.to_string()),
            Some(Late::Payment.as_str().to_string())
        )],
        "the webhook booked the money for a refund"
    );
    let out = watcher_run(&svc, T0 + 14 * 86_400);
    assert_eq!(
        opened(&out),
        vec!["late-payment".to_string()],
        "{:?}",
        out.problems
    );
    assert!(out.problems.is_empty(), "{:?}", out.problems);
    // the next run: still unrefunded, one page, nothing resolved
    let again = watcher_run(&svc, T0 + 14 * 86_400 + 300);
    assert!(
        again.opened.is_empty() && again.resolved.is_empty(),
        "{again:?}"
    );
    assert_eq!(
        again.open.iter().map(|a| a.key()).collect::<Vec<_>>(),
        vec!["late-payment".to_string()]
    );
    // the operator refunds it at the provider; its webhook books the refund
    let r = ready(svc.handle(
        stripe_event("evt_ref", "refund.created", refund_of("re_1", 5999)),
        T0 + 60,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        db.count("from payment_events where kind = 'refund'"),
        1,
        "setup"
    );
    let done = watcher_run(&svc, T0 + 15 * 86_400 + 300);
    assert_eq!(done.resolved, vec!["late-payment".to_string()]);
    assert!(done.open.is_empty(), "{:?}", done.open);
}

/// X-AR3-M1: what answers a late payment is a reversal that STANDS and reaches the money, booked after
/// it. A refund of a part does not; a refund booked BEFORE the late money is the sale the customer
/// took back, not this money; a refund the operator restored (it failed at the provider) never went
/// back. Each leaves the page open, and an unreadable amount is never a refund.
#[test]
fn x_ar3_m1_a_part_a_refund_from_before_and_a_restored_refund_answer_nothing() {
    let late_open = |svc: &Service<crate::sqlite_db::Sqlite>| -> i64 {
        let stmt = azlin_proto::payment_events::unhandled_late_stmt();
        let n = ready(svc.db.query(&stmt.sql, stmt.args)).expect("the count reads");
        n.first()
            .map(|r| r.i64("n"))
            .expect("a count answers a row")
    };
    // a refund of a part
    let (svc, db) = sqlite_server();
    checkout_row(&db, "expired", false);
    intent_paid(&svc, "evt_pi_1", "pi_1", T0);
    ready(svc.handle(
        stripe_event("evt_part", "refund.created", refund_of("re_part", 599)),
        T0 + 60,
    ));
    assert_eq!(late_open(&svc), 1, "599 of 5999 answers nothing");
    // the rest of it
    ready(svc.handle(
        stripe_event("evt_rest", "refund.created", refund_of("re_rest", 5400)),
        T0 + 120,
    ));
    assert_eq!(late_open(&svc), 0, "599 and 5400 reach the 5999 together");
    // a refund booked before the late money
    let (svc, db) = sqlite_server();
    checkout_row(&db, "expired", false);
    db.exec(&format!(
        "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref, action) values({}, 'ck_routes', 'refund', 5999, 're_old', null)",
        azlin_proto::time::day_start(T0 - 86_400)
    ));
    intent_paid(&svc, "evt_pi_1", "pi_1", T0);
    assert_eq!(
        late_open(&svc),
        1,
        "a refund from before is another money's"
    );
    // a refund the operator restored
    let (svc, db) = sqlite_server();
    checkout_row(&db, "expired", false);
    intent_paid(&svc, "evt_pi_1", "pi_1", T0);
    ready(svc.handle(
        stripe_event("evt_ref", "refund.created", refund_of("re_1", 5999)),
        T0 + 60,
    ));
    assert_eq!(late_open(&svc), 0, "setup: the refund answers it");
    let refund = reversal_id(&db, "refund");
    restore_at(&svc, refund, T0 + 120);
    assert_eq!(
        late_open(&svc),
        1,
        "a refund that did not stand answers nothing"
    );
}

/// X-AR3-M1: two months of a reversed plan paid after its reversal are two late events; one refund of a
/// month answers one of them, whichever the operator meant, and the page stays until the second.
#[test]
fn x_ar3_m1_two_late_months_need_two_refunds() {
    let (svc, db) = sqlite_server();
    plan_with_stopped_mandate(&db, "reversed");
    let invoice_of = |id: &str| {
        let mut v = invoice();
        v["id"] = json!(id);
        v
    };
    for (event, id, at) in [("evt_a", "in_1", T0), ("evt_b", "in_2", T0 + 60)] {
        let r = ready(svc.handle(stripe_event(event, "invoice.paid", invoice_of(id)), at));
        assert_eq!(r.status, 200, "{event}: {}", body_of(&r));
    }
    assert_eq!(
        db.count(&format!(
            "from payment_events where kind = 'paid' and action = '{}'",
            Late::Period.as_str().replace('\'', "''")
        )),
        2,
        "two months booked as late money"
    );
    let out = watcher_run(&svc, T0 + 300);
    assert_eq!(
        opened(&out),
        vec!["late-payment".to_string()],
        "{:?}",
        out.problems
    );
    let r = ready(svc.handle(
        stripe_event("evt_r1", "refund.created", refund_of("re_m1", 599)),
        T0 + 60,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let one = watcher_run(&svc, T0 + 700);
    assert!(
        one.resolved.is_empty(),
        "one refund answers one month: {one:?}"
    );
    let r = ready(svc.handle(
        stripe_event("evt_r2", "refund.created", refund_of("re_m2", 599)),
        T0 + 120,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let two = watcher_run(&svc, T0 + 1100);
    assert_eq!(two.resolved, vec!["late-payment".to_string()]);
}

/// X-DELTA-NODE6-9: the first unanswered late payment hid every later one (the notice had no number, a delivered open
/// page never notified again, and a decision that clears one by hand did not exist). The REAL webhook books a late
/// month, the REAL watcher over the same SQLite opens `late-payment` with the count in its notice; a second late month
/// the next day tells the page again (it was delivered): "2 late payments, the oldest 1 day"; the operator's decision on
/// the first (`keep_stmt`, what `azctl payments keep` runs) leaves the page open for the second, and a refund booked for
/// the second closes it as before.
#[test]
fn x_delta_node6_9_two_late_payments_on_two_days_are_told_with_their_count_a_decision_clears_one_and_a_refund_the_other(
) {
    let (svc, db) = sqlite_server();
    plan_with_stopped_mandate(&db, "reversed");
    let mut first_month = invoice();
    first_month["id"] = json!("in_1");
    let r = ready(svc.handle(stripe_event("evt_a", "invoice.paid", first_month), T0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let deliver = |out: &azlin_proto::watcher::Outcome, at: i64| {
        ready(azlin_proto::watcher::mark_sent(&svc.db, &out.notices, at)).expect("marked sent");
    };
    let late_ids = || -> Vec<i64> {
        ready(svc.db.query(
            "select id from payment_events where kind = 'paid' and action = ? order by id",
            azlin_proto::args![Late::Period.as_str()],
        ))
        .expect("the late events read")
        .iter()
        .map(|r| r.i64("id"))
        .collect()
    };
    // day 0: the page opens and its notice says how many wait
    let day0 = watcher_run(&svc, T0 + 300);
    assert_eq!(
        opened(&day0),
        vec!["late-payment".to_string()],
        "{:?}",
        day0.problems
    );
    let said: Vec<&str> = day0.notices.iter().map(|n| n.text.as_str()).collect();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with("Azlin warning: 1 late payment, the oldest ")
            && said[0].ends_with(": refund or serve it. Open AzCtl."),
        "{said:?}"
    );
    deliver(&day0, T0 + 301);
    // nothing new: the delivered page is not told again
    let quiet = watcher_run(&svc, T0 + 600);
    assert!(quiet.notices.is_empty(), "{:?}", quiet.notices);
    // day 1: a second late month (the same checkout, booked the next day: the books stamp a day)
    db.exec(&format!(
        "insert into payment_events(at, checkout_id, kind, amount_cents, action) values({}, 'ck_routes', 'paid', 599, '{}')",
        azlin_proto::time::day_start(T0) + 86_400,
        Late::Period.as_str().replace('\'', "''")
    ));
    let ids = late_ids();
    assert_eq!(ids.len(), 2, "{ids:?}");
    let day1 = watcher_run(&svc, T0 + 86_400 + 300);
    assert!(
        day1.opened.is_empty() && day1.resolved.is_empty(),
        "{day1:?}"
    );
    assert_eq!(day1.notices.len(), 1, "told again: {:?}", day1.notices);
    assert!(
        day1.notices[0]
            .text
            .starts_with("Azlin warning: 2 late payments, the oldest 1 day")
            && day1.notices[0]
                .text
                .ends_with(": refund or serve them. Open AzCtl."),
        "{:?}",
        day1.notices
    );
    deliver(&day1, T0 + 86_400 + 301);
    // the operator served the first customer by hand: `keep` clears that one event, not the page
    let kept = azlin_proto::payment_events::keep_stmt(ids[0], Some("served by hand"));
    let changed = ready(svc.db.execute(&kept.sql, kept.args.clone())).expect("the decision");
    assert_eq!(changed, 1, "only a late event takes the decision");
    assert_eq!(
        ready(svc.db.execute(&kept.sql, kept.args)).expect("again"),
        0,
        "a decision made already changes nothing"
    );
    let after = watcher_run(&svc, T0 + 86_400 + 600);
    assert!(
        after.resolved.is_empty(),
        "the second is still late: {after:?}"
    );
    assert_eq!(
        after.open.iter().map(|a| a.key()).collect::<Vec<_>>(),
        vec!["late-payment".to_string()]
    );
    assert!(
        after.notices.is_empty(),
        "a decision tells nothing: {:?}",
        after.notices
    );
    assert_eq!(
        late_ids(),
        vec![ids[1]],
        "the kept event is no late payment"
    );
    // a refund of the second month closes the page, as a reversal always did
    let r = ready(svc.handle(
        stripe_event("evt_r2", "refund.created", refund_of("re_m2", 599)),
        T0 + 120,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let done = watcher_run(&svc, T0 + 86_400 + 900);
    assert_eq!(done.resolved, vec!["late-payment".to_string()], "{done:?}");
}

/// How many rows `keep_stmt` changes for event `id` run as `azctl payments keep` runs it.
fn keep_rows(svc: &Service<crate::sqlite_db::Sqlite>, id: i64, note: Option<&str>) -> u64 {
    let kept = azlin_proto::payment_events::keep_stmt(id, note);
    ready(svc.db.execute(&kept.sql, kept.args)).expect("the decision runs")
}

/// The ids of the `paid` events of `ck_routes` booked as late money of `kind`, oldest first.
fn late_ids_of(svc: &Service<crate::sqlite_db::Sqlite>, kind: Late) -> Vec<i64> {
    ready(svc.db.query(
        "select id from payment_events where checkout_id = 'ck_routes' and kind = 'paid' and action = ? order by id",
        azlin_proto::args![kind.as_str()],
    ))
    .expect("the late events read")
    .iter()
    .map(|r| r.i64("id"))
    .collect()
}

/// What the watcher's `late-payment` count says: how many late payments still wait.
fn late_waiting(svc: &Service<crate::sqlite_db::Sqlite>) -> i64 {
    let stmt = azlin_proto::payment_events::unhandled_late_stmt();
    ready(svc.db.query(&stmt.sql, stmt.args))
        .expect("the count reads")
        .first()
        .map(|r| r.i64("n"))
        .expect("a count answers a row")
}

/// The ids `waiting_late_stmt` says wait on `ck_routes`, which `azctl payments keep` names.
fn late_waiting_ids(svc: &Service<crate::sqlite_db::Sqlite>) -> Vec<i64> {
    let stmt = azlin_proto::payment_events::waiting_late_stmt("ck_routes");
    ready(svc.db.query(&stmt.sql, stmt.args))
        .expect("the list reads")
        .iter()
        .map(|r| r.i64("id"))
        .collect()
}

/// X-DELTA-NODE9-1, through the real webhook and the real count: `keep` said a refund-answered late payment "changes
/// nothing" and had no such guard. Two late months of a reversed plan are booked and the operator refunds ONE payment's
/// worth at the provider: it answers the FIRST month (a refund answers one payment's worth, in the order the payments
/// were booked) and the page counts the second. Keeping the refunded first month was accepted - and with it gone from
/// the late events the same refund, booked after the second month, covered the second month: the page closed over a
/// month that was neither refunded nor kept. The statement takes only a payment the page counts now: the answered month
/// changes 0 rows and the page still counts the second, `waiting_late_stmt` names it, and keeping IT closes the page. On
/// the old code the first assertion after the refund fails: the statement changed one row and the page counted 0.
#[test]
fn x_delta_node9_1_keeping_a_refunded_late_month_changes_nothing_and_the_page_stays_for_the_month_that_waits(
) {
    let (svc, db) = sqlite_server();
    plan_with_stopped_mandate(&db, "reversed");
    for (event, id, at) in [("evt_a", "in_1", T0), ("evt_b", "in_2", T0 + 60)] {
        let mut month = invoice();
        month["id"] = json!(id);
        let r = ready(svc.handle(stripe_event(event, "invoice.paid", month), at));
        assert_eq!(r.status, 200, "{event}: {}", body_of(&r));
    }
    let ids = late_ids_of(&svc, Late::Period);
    assert_eq!(ids.len(), 2, "two months booked as late money: {ids:?}");
    assert_eq!(late_waiting(&svc), 2, "setup: both wait");
    // the operator refunds one month at the provider: it answers the first
    let r = ready(svc.handle(
        stripe_event("evt_r1", "refund.created", refund_of("re_m1", 599)),
        T0 + 120,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(late_waiting(&svc), 1, "one refund answers one month");
    assert_eq!(late_waiting_ids(&svc), vec![ids[1]], "the second waits");
    // keeping the refunded month changes nothing, and the page still counts the month that waits
    assert_eq!(
        keep_rows(&svc, ids[0], Some("served by hand")),
        0,
        "a month a refund answers takes no decision"
    );
    assert_eq!(late_waiting(&svc), 1, "the page still counts the second");
    assert_eq!(late_waiting_ids(&svc), vec![ids[1]]);
    let open = watcher_run(&svc, T0 + 300);
    assert_eq!(opened(&open), vec!["late-payment".to_string()]);
    // keeping the month that waits closes it
    assert_eq!(keep_rows(&svc, ids[1], Some("served by hand")), 1);
    assert_eq!(late_waiting(&svc), 0);
    assert!(late_waiting_ids(&svc).is_empty());
    let done = watcher_run(&svc, T0 + 900);
    assert_eq!(done.resolved, vec!["late-payment".to_string()], "{done:?}");
}

/// X-DELTA-NODE9-2, through the real webhook and the real watcher: a second payment whose refund FAILS at the provider
/// had no decision that closes its page (`keep` refused a second payment since X-DELTA-NODE8-1, `alerts resolve` refuses
/// a known class, `--retry` is for the day of the ask). The refund of the extra payment is booked and the page resolves;
/// the refund fails (`refund.updated`, `failed`): its correction is booked, the refund no longer stands and the page opens
/// again; the operator pays the customer by hand and keeps the payment - one row changes, the decision is in its `reason`,
/// its word stays (the books read it) and the page resolves. A refund the operator asks later still leaves the sale: the
/// checkout was paid twice and the word says so. On the old code the keep changes 0 rows: the first assertion after the
/// failed refund's page fails.
#[test]
fn x_delta_node9_2_a_second_payment_whose_refund_failed_is_kept_beside_its_word_and_a_later_refund_leaves_the_sale(
) {
    let (svc, db, _) = paid_once("succeeded");
    intent_paid(&svc, "evt_pi_2", "pi_2", T0);
    let second_id = late_ids_of(&svc, Late::SecondPayment)
        .first()
        .copied()
        .expect("the second payment is booked");
    let open = watcher_run(&svc, T0 + 300);
    assert_eq!(opened(&open), vec!["late-payment".to_string()]);
    // the operator refunds it; the provider's refund is booked: the page resolves
    let refund = refund_of_payment("re_2", "pi_2");
    let r = ready(svc.handle(
        stripe_event("evt_re_2", "refund.created", refund.clone()),
        T0 + 60,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(late_waiting(&svc), 0, "the refund answers the payment");
    assert_eq!(
        watcher_run(&svc, T0 + 400).resolved,
        vec!["late-payment".to_string()]
    );
    // the refund fails at the provider: its correction is booked and the payment waits again
    let mut failed = refund;
    failed["status"] = json!("failed");
    let r = ready(svc.handle(
        stripe_event("evt_re_2_failed", "refund.updated", failed),
        T0 + 120,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(late_waiting(&svc), 1, "the refund did not stand");
    assert_eq!(
        opened(&watcher_run(&svc, T0 + 500)),
        vec!["late-payment".to_string()]
    );
    // the operator paid the customer by hand: the decision is taken, beside the word
    assert_eq!(
        keep_rows(&svc, second_id, Some("paid back by bank transfer")),
        1,
        "a second payment whose refund failed takes the decision"
    );
    assert_eq!(
        paid_rows(&db)[1].1.as_deref(),
        Some(crate::payments::LATE_SECOND_PAYMENT),
        "its word stays: the books read it"
    );
    let reason = db.column(&format!(
        "select reason from payment_events where id = {second_id}"
    ));
    assert!(
        azlin_proto::payment_events::kept_in(reason[0].as_deref()),
        "the decision is in its reason: {reason:?}"
    );
    assert_eq!(late_waiting(&svc), 0);
    assert_eq!(
        watcher_run(&svc, T0 + 600).resolved,
        vec!["late-payment".to_string()]
    );
    // a refund the operator asks later still leaves the sale: the word the books read is untouched
    let r = ready(svc.handle(
        stripe_event(
            "evt_re_2b",
            "refund.created",
            refund_of_payment("re_2b", "pi_2"),
        ),
        T0 + 180,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(refund_rows(&db), 2, "both refunds are on record");
    assert_eq!(
        status_of(&db).as_deref(),
        Some("approved"),
        "5999 of the 11998 paid stands refunded: the sale stands"
    );
    assert_eq!(
        late_waiting(&svc),
        0,
        "a decided payment is not counted again"
    );
    assert_eq!(
        keep_rows(&svc, second_id, None),
        0,
        "the decision is taken once"
    );
}

/// X-DELTA-MONEY6-7, the server's half: the life of a sealed signup is the CONTRACT's item the client's erase of its
/// secret reads (`azlin_contract::HANDOVER_KEPT_DAYS` and `CASH_HANDOVER_FACTOR`), not a number written here: a card
/// payer's is purged after that many days from the approval's day, a cash buyer's after that times the factor. The
/// server's own 30 and 4 copied the numbers across two repos; a server that kept a hand-over longer than the client
/// keeps its secret leaves a paid drive nobody can open. The days of this test come from the contract's items, so a
/// server whose life differs from them fails it.
#[test]
fn x_delta_money6_7_the_server_keeps_a_hand_over_exactly_as_long_as_the_contract_says() {
    let card = i64::from(azlin_contract::HANDOVER_KEPT_DAYS);
    let cash = card * i64::from(azlin_contract::CASH_HANDOVER_FACTOR);
    let (svc, _) = approved_at_t0("cash");
    assert_eq!(
        poll_after(&svc, cash),
        ("approved".to_string(), true),
        "the last day of a cash buyer's hand-over"
    );
    assert_eq!(
        poll_after(&svc, cash + 1),
        ("approved".to_string(), false),
        "the day after it"
    );
    let (svc, _) = approved_at_t0("card");
    assert_eq!(
        poll_after(&svc, card),
        ("approved".to_string(), true),
        "the last day of a card payer's hand-over"
    );
    assert_eq!(
        poll_after(&svc, card + 1),
        ("approved".to_string(), false),
        "the day after it"
    );
}

/// An approving webhook for the pending prepaid checkout `ck_routes` of `provider`: Stripe's
/// `checkout.session.completed`, or GoCardless's `payments.confirmed`.
fn approve_by_webhook(svc: &Service<crate::sqlite_db::Sqlite>, provider: &str) {
    let r = if provider == "gocardless" {
        let created = azlin_proto::time::rfc3339(T0 - 5);
        let body = serde_json::to_vec(&json!({"events": [{
            "id": "EV_PM1", "created_at": created, "resource_type": "payments", "action": "confirmed",
            "links": {"payment": "PM1"}, "resource_metadata": {"provider_ref": REF}}]}))
        .unwrap();
        let hook = Request {
            headers: vec![(
                "Webhook-Signature".into(),
                gocardless::sign("gc-routes", &body),
            )],
            body,
            ..post("/v1/webhook/gocardless", "")
        };
        ready(svc.handle(hook, T0))
    } else {
        ready(svc.handle(
            stripe_event("evt_paid", "checkout.session.completed", completed()),
            T0,
        ))
    };
    assert_eq!(r.status, 200, "{provider}: {}", body_of(&r));
}

/// X-DELTA-MONEY6-8, through the webhook route and the approval's own posting: the posting an approval makes
/// stops before a sale that still waits for the country of its payment instrument - and since 3ee6b77f3 it did so for
/// every method that is not cash, a voucher or a bank transfer, so a Stripe iDEAL or Klarna sale (Stripe sends a country
/// for `card` and `sepa_debit` only) and every GoCardless, KOMOJU, EBANX and dLocal sale was held for a country that
/// could never come, and delayed every OTHER approval's posting, and the client's receipt, by a tick. The hold asks the
/// ADAPTER whether the method's events can carry the country: a sale whose adapter cannot send the evidence posts at its
/// approval; a Stripe card and a Stripe SEPA debit still wait for `charge.succeeded`. On the old code the first
/// assertion fails: the iDEAL sale is not in the journal.
#[test]
fn x_delta_money6_8_a_sale_whose_adapter_cannot_send_a_country_posts_at_its_approval_and_a_card_still_waits(
) {
    let posted = |provider: &str, method: &str| -> i64 {
        let (svc, db) = sqlite_server();
        checkout_at(&db, provider, method, "pending", false);
        pool_slot(&db);
        approve_by_webhook(&svc, provider);
        assert_eq!(
            status_of(&db).as_deref(),
            Some("approved"),
            "{provider} {method}: setup"
        );
        db.count("from tax_journal")
    };
    for (provider, method) in [
        ("stripe", "ideal"),
        ("stripe", "klarna"),
        ("stripe", "multibanco"),
        ("gocardless", "sepa_debit"),
    ] {
        assert_eq!(
            posted(provider, method),
            1,
            "{provider} {method}: its adapter sends no country, so the sale posts at its approval"
        );
    }
    for (provider, method) in [("stripe", "card"), ("stripe", "sepa_debit")] {
        assert_eq!(
            posted(provider, method),
            0,
            "{provider} {method}: the country can still come with charge.succeeded"
        );
    }
}

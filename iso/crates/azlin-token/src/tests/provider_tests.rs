//! The payment provider adapters: each provider's webhook scheme, its documented event bodies
//! mapped to what the payment side records, the requests each adapter sends (idempotency keys,
//! API versions, no checkout id), and the keys a server refuses to start with.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;

use azlin_proto::acme::{AcmeHttp, BoxFut, HttpRequest, Reply};
use serde_json::{json, Value};

use crate::providers::gocardless::{self, GoCardless};
use crate::providers::stripe::{self, Stripe};
use crate::providers::{
    check_keys, fake, form_decode, form_encode, keys_from_env, keys_of, Checkout, Mode,
    OutcomeKind, Part, ProviderAdapter, Providers, Reversal, Secrets, SessionRequest, Surface,
    SurfaceKind, WebhookError,
};
use crate::tests::ready;
use crate::Request;

/// 2026-10-05 12:00 UTC.
const T: i64 = 1_791_255_600;
const REF: &str = "pr_abcdefghijklmnopqrstuvwxyz";

/// A transport that notes every request and answers from a queue (an empty queue: 500).
#[derive(Default)]
struct Recorder {
    answers: Mutex<VecDeque<(u16, Value)>>,
    seen: Mutex<Vec<Sent>>,
}

#[derive(Debug, Clone)]
struct Sent {
    method: String,
    url: String,
    body: String,
    content_type: Option<String>,
    bearer: Option<String>,
    headers: Vec<(String, String)>,
}

impl Sent {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
    fn form(&self) -> BTreeMap<String, String> {
        form_decode(&self.body).into_iter().collect()
    }
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

impl Recorder {
    fn answering(answers: Vec<(u16, Value)>) -> Recorder {
        Recorder {
            answers: Mutex::new(answers.into()),
            seen: Mutex::new(Vec::new()),
        }
    }
    fn seen(&self) -> Vec<Sent> {
        self.seen.lock().unwrap().clone()
    }
}

impl AcmeHttp for Recorder {
    fn send<'a>(&'a self, req: HttpRequest<'a>) -> BoxFut<'a, Result<Reply, String>> {
        self.seen.lock().unwrap().push(Sent {
            method: req.method.to_string(),
            url: req.url.to_string(),
            body: String::from_utf8_lossy(req.body.as_deref().unwrap_or_default()).into_owned(),
            content_type: req.content_type.map(String::from),
            bearer: req.bearer.map(String::from),
            headers: req
                .headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        });
        let (status, body) = self
            .answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or((500, json!({"error": "no answer scripted"})));
        Box::pin(async move {
            Ok(Reply {
                status,
                headers: vec![],
                body: serde_json::to_vec(&body).unwrap(),
            })
        })
    }
}

fn stripe_keys() -> Secrets {
    Secrets {
        id: "stripe".into(),
        mode: Mode::Test,
        secret_key: "sk_test_secret".into(),
        webhook_secrets: vec!["whsec_test_one".into()],
        public: Some("pk_test_public".into()),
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
    }
}

fn gocardless_keys() -> Secrets {
    Secrets {
        id: "gocardless".into(),
        mode: Mode::Test,
        secret_key: "sandbox_token".into(),
        webhook_secrets: vec!["gc-webhook-secret".into()],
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
    }
}

fn stripe() -> Stripe {
    Stripe::new(
        "stripe",
        stripe::API,
        Some("https://pay.azlin.io/fields/stripe/v1"),
    )
}

fn gc() -> GoCardless {
    GoCardless::new("gocardless", gocardless::SANDBOX_API)
}

fn webhook(path: &str, header: (&str, String), body: &[u8]) -> Request {
    Request {
        method: "POST".into(),
        path: path.into(),
        query: None,
        headers: vec![(header.0.into(), header.1)],
        body: body.to_vec(),
        client_ip: None,
    }
}

fn session_request(
    method: &'static str,
    surface: SurfaceKind,
    recurring: bool,
) -> SessionRequest<'static> {
    SessionRequest {
        provider_ref: REF,
        key: None,
        method,
        provider_type: method,
        convert: false,
        surface,
        amount_cents: 4990,
        currency: "EUR",
        description: "Azlin Storage 1TB, 12 months",
        recurring,
        free_days: if recurring { 30 } else { 0 },
        success_url: "https://pay.azlin.io/return/ok",
        cancel_url: "https://pay.azlin.io/return/cancel",
        expires_at: T + 3600,
        locale: None,
        country: "DE",
        payer: None,
        now: T,
    }
}

// ---- keys (§3.12) ----

#[test]
fn form_encoding_round_trips_brackets_spaces_and_unicode() {
    let pairs = [
        (
            "line_items[0][price_data][product_data][name]",
            "Azlin Storage 1TB, 12 Monate",
        ),
        ("metadata[provider_ref]", REF),
        ("a+b", "x&y=z ä"),
    ];
    let text = form_encode(&pairs);
    assert!(!text.contains(' ') && !text.contains('['), "{text}");
    let back = form_decode(&text);
    let want: Vec<(String, String)> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    assert_eq!(back, want);
}

#[test]
fn the_providers_come_from_the_environment_with_their_mode_and_secrets() {
    let env: BTreeMap<&str, &str> = BTreeMap::from([
        ("PROVIDERS", "stripe:test, fake-gocardless:test"),
        ("PROVIDER_STRIPE_SECRET_KEY", "rk_test_restricted"),
        ("PROVIDER_STRIPE_WEBHOOK_SECRET", "whsec_new, whsec_old"),
        ("PROVIDER_STRIPE_PUBLIC", "pk_test_x"),
        ("PROVIDER_FAKE_GOCARDLESS_SECRET_KEY", "sandbox_local"),
        ("PROVIDER_FAKE_GOCARDLESS_WEBHOOK_SECRET", "local-secret"),
        (
            "PROVIDER_FAKE_GOCARDLESS_API",
            "http://127.0.0.1:8784/gocardless",
        ),
    ]);
    let get = |k: &str| env.get(k).map(|v| v.to_string());
    let keys = keys_from_env(&get).expect("parsed");
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0].id, "stripe");
    assert_eq!(keys[0].mode, Mode::Test);
    assert_eq!(
        keys[0]
            .webhook_secrets
            .iter()
            .map(|s| s.expose().as_str())
            .collect::<Vec<_>>(),
        vec!["whsec_new", "whsec_old"],
        "two during a roll"
    );
    assert_eq!(
        keys[1].api_base.as_deref(),
        Some("http://127.0.0.1:8784/gocardless")
    );
    // a configuration's Debug names no secret
    let shown = format!("{keys:?}");
    assert!(
        !shown.contains("rk_test_restricted") && !shown.contains("whsec_new"),
        "{shown}"
    );
    assert!(
        !shown.contains("sandbox_local") && !shown.contains("local-secret"),
        "{shown}"
    );
    let none = |_: &str| -> Option<String> { None };
    assert!(keys_from_env(&none).expect("no providers").is_empty());
    let missing = BTreeMap::from([("PROVIDERS", "stripe:test")]);
    let get = |k: &str| missing.get(k).map(|v| v.to_string());
    let err = keys_from_env(&get).expect_err("no secret key");
    assert!(err.contains("PROVIDER_STRIPE_SECRET_KEY"), "{err}");
    let bad_mode = BTreeMap::from([("PROVIDERS", "stripe")]);
    let get = |k: &str| bad_mode.get(k).map(|v| v.to_string());
    assert!(keys_from_env(&get).is_err(), "no mode named");
}

#[test]
fn a_server_refuses_live_keys_in_dev_test_keys_in_live_and_fakes_outside_the_local_stack() {
    let ok = stripe_keys();
    assert!(
        check_keys(std::slice::from_ref(&ok), false).is_ok(),
        "trial: test keys, DEV off"
    );
    assert!(
        check_keys(std::slice::from_ref(&ok), true).is_ok(),
        "local tests against test mode"
    );
    let live_in_dev = Secrets {
        mode: Mode::Live,
        secret_key: "sk_live_x".into(),
        public: Some("pk_live_x".into()),
        ..stripe_keys()
    };
    assert!(
        check_keys(std::slice::from_ref(&live_in_dev), true).is_err(),
        "a live key in DEV"
    );
    assert!(check_keys(&[live_in_dev], false).is_ok(), "live");
    let test_key_live = Secrets {
        mode: Mode::Live,
        ..stripe_keys()
    };
    assert!(
        check_keys(&[test_key_live], false).is_err(),
        "a test key declared live"
    );
    let live_key_test = Secrets {
        secret_key: "sk_live_x".into(),
        ..stripe_keys()
    };
    assert!(
        check_keys(&[live_key_test], false).is_err(),
        "a live key declared test"
    );
    let gc_live = Secrets {
        mode: Mode::Live,
        ..gocardless_keys()
    };
    assert!(
        check_keys(&[gc_live], false).is_err(),
        "a sandbox token declared live"
    );
    let fake = Secrets {
        id: "fake-stripe".into(),
        api_base: Some("http://127.0.0.1:8784/stripe".into()),
        ..stripe_keys()
    };
    assert!(check_keys(std::slice::from_ref(&fake), true).is_ok());
    assert!(
        check_keys(&[fake], false).is_err(),
        "a fake on a public server"
    );
    let moved = Secrets {
        api_base: Some("https://api.evil.example".into()),
        ..stripe_keys()
    };
    assert!(
        check_keys(&[moved], false).is_err(),
        "a real provider's API moved"
    );
    let no_hook = Secrets {
        webhook_secrets: vec![],
        ..stripe_keys()
    };
    assert!(check_keys(&[no_hook], false).is_err(), "no webhook secret");
    let unknown = Secrets {
        id: "adyen".into(),
        ..stripe_keys()
    };
    assert!(check_keys(&[unknown], false).is_err(), "no adapter for it");
}

// ---- Stripe webhooks ----

fn stripe_event(kind: &str, object: Value) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "id": "evt_1Abc",
        "object": "event",
        "api_version": stripe::VERSION,
        "created": T - 5,
        "livemode": false,
        "type": kind,
        "data": {"object": object},
        "pending_webhooks": 1,
        "request": {"id": null, "idempotency_key": null}
    }))
    .unwrap()
}

/// A completed Checkout Session as Stripe sends it, with the payer's details we never read.
fn completed_session() -> Value {
    json!({
        "id": "cs_test_a1",
        "object": "checkout.session",
        "amount_total": 4990,
        "currency": "eur",
        "client_reference_id": REF,
        "customer_details": {"email": "payer@example.com", "name": "Erika Mustermann",
                             "address": {"country": "DE", "line1": "Musterweg 1"}},
        "metadata": {"provider_ref": REF},
        "mode": "payment",
        "payment_intent": "pi_3Q1",
        "payment_status": "paid",
        "status": "complete",
        "subscription": null
    })
}

#[test]
fn a_stripe_webhook_counts_only_with_its_signature_inside_the_tolerance() {
    let a = stripe();
    let keys = stripe_keys();
    let body = stripe_event("checkout.session.completed", completed_session());
    let good = stripe::sign("whsec_test_one", T, &body);
    assert!(good.starts_with(&format!("t={T},v1=")), "{good}");
    let req = |h: String| webhook("/v1/webhook/stripe", ("Stripe-Signature", h), &body);
    let v = a
        .verify_webhook(&req(good.clone()), &keys, T)
        .expect("verifies");
    assert_eq!(v.events.len(), 1);
    assert_eq!(v.events[0].id, "evt_1Abc");
    let other = stripe::sign("whsec_other", T, &body);
    assert_eq!(
        a.verify_webhook(&req(other), &keys, T).err(),
        Some(WebhookError::BadSignature)
    );
    let late = a.verify_webhook(
        &req(good.clone()),
        &keys,
        T + stripe::TOLERANCE_SECS.to_i64() + 1,
    );
    assert_eq!(late.err(), Some(WebhookError::Stale));
    let early = a.verify_webhook(
        &req(good.clone()),
        &keys,
        T - stripe::TOLERANCE_SECS.to_i64() - 1,
    );
    assert_eq!(early.err(), Some(WebhookError::Stale));
    // a rolled secret: Stripe signs with both until the old one ends; either configured one counts
    let rolled = format!(
        "{},v1={}",
        stripe::sign("whsec_new", T, &body),
        "00".repeat(32)
    );
    let both = Secrets {
        webhook_secrets: vec!["whsec_new".into(), "whsec_test_one".into()],
        ..stripe_keys()
    };
    assert!(a.verify_webhook(&req(rolled), &both, T).is_ok());
    let mut tampered = body.clone();
    tampered.push(b' ');
    let bad = webhook("/v1/webhook/stripe", ("Stripe-Signature", good), &tampered);
    assert_eq!(
        a.verify_webhook(&bad, &keys, T).err(),
        Some(WebhookError::BadSignature)
    );
    let unsigned = Request {
        headers: vec![],
        ..req(String::new())
    };
    assert_eq!(
        a.verify_webhook(&unsigned, &keys, T).err(),
        Some(WebhookError::BadSignature)
    );
    let unset = Secrets {
        webhook_secrets: vec![],
        ..stripe_keys()
    };
    let r = a.verify_webhook(&req(stripe::sign("", T, &body)), &unset, T);
    assert_eq!(r.err(), Some(WebhookError::NotConfigured));
}

/// The one outcome of a signed Stripe event with `object`.
fn stripe_outcome(kind: &str, object: Value) -> Option<crate::providers::Outcome> {
    let a = stripe();
    let body = stripe_event(kind, object);
    let req = webhook(
        "/v1/webhook/stripe",
        ("Stripe-Signature", stripe::sign("whsec_test_one", T, &body)),
        &body,
    );
    let v = a.verify_webhook(&req, &stripe_keys(), T).expect("verifies");
    let ev = v.events.first().expect("one event");
    // nothing of the payer is kept in the parsed event
    let shown = format!("{ev:?}");
    assert!(
        !shown.contains("payer@example.com") && !shown.contains("Mustermann"),
        "{shown}"
    );
    assert!(
        !shown.contains("Musterweg") && !shown.contains("4242"),
        "{shown}"
    );
    a.map(ev)
}

#[test]
fn a_completed_stripe_checkout_authorizes_its_provider_reference_and_keeps_no_payer_data() {
    let o = stripe_outcome("checkout.session.completed", completed_session()).expect("an outcome");
    assert_eq!(o.kind, OutcomeKind::Authorized);
    assert_eq!(o.provider_ref.as_deref(), Some(REF));
    assert_eq!(o.event_id, "evt_1Abc");
    assert_eq!(o.created_at, T - 5);
    assert_eq!(o.amount_cents, Some(4990));
    assert!(
        o.objects.contains(&"cs_test_a1".to_string()) && o.objects.contains(&"pi_3Q1".to_string())
    );
    // a session that completes unpaid waits for the money (a SEPA debit submitted, a voucher
    // issued, a BLIK code not yet approved): the token server decides by the method
    let mut sepa = completed_session();
    sepa["payment_status"] = json!("unpaid");
    let o = stripe_outcome("checkout.session.completed", sepa).expect("an outcome");
    assert_eq!(o.kind, OutcomeKind::Pending);
    // a subscription's session names its subscription as the mandate
    let mut sub = completed_session();
    sub["mode"] = json!("subscription");
    sub["payment_intent"] = json!(null);
    sub["subscription"] = json!("sub_1");
    sub["payment_status"] = json!("no_payment_required");
    let o = stripe_outcome("checkout.session.completed", sub).expect("an outcome");
    assert_eq!(o.kind, OutcomeKind::Authorized);
    assert_eq!(o.mandate_ref.as_deref(), Some("sub_1"));
}

#[test]
fn stripe_payment_intents_authorize_settle_and_fail_by_their_metadata() {
    let pi = |status: &str| {
        json!({"id": "pi_3Q1", "object": "payment_intent", "amount": 4990, "currency": "eur",
               "metadata": {"provider_ref": REF}, "status": status,
               "payment_method_types": ["sepa_debit"],
               "last_payment_error": {"code": "payment_method_provider_decline",
                                      "decline_code": "insufficient_funds",
                                      "payment_method": {"billing_details": {"email": "payer@example.com"}}}})
    };
    let o = stripe_outcome("payment_intent.processing", pi("processing")).expect("processing");
    assert_eq!(o.kind, OutcomeKind::Pending, "processing is not paid yet");
    assert_eq!(o.provider_ref.as_deref(), Some(REF));
    let o = stripe_outcome("payment_intent.succeeded", pi("succeeded")).expect("succeeded");
    assert_eq!(o.kind, OutcomeKind::Paid { period: None });
    assert_eq!(o.session, None, "a PaymentIntent names no session");
    let o = stripe_outcome(
        "payment_intent.payment_failed",
        pi("requires_payment_method"),
    )
    .expect("failed");
    assert_eq!(
        o.kind,
        OutcomeKind::Failed {
            reason: "insufficient_funds".into()
        }
    );
    assert_eq!(o.key.as_deref(), Some("pi_3Q1"));
    let o = stripe_outcome(
        "checkout.session.expired",
        json!({"id": "cs_test_a1", "object": "checkout.session", "client_reference_id": REF, "status": "expired"}),
    );
    let o = o.expect("expired");
    assert_eq!(o.kind, OutcomeKind::Expired);
    // REVIEW28 T1-1: it names the session that ran out, so the route closes the checkout only on
    // the session it is on
    assert_eq!(o.session.as_deref(), Some("cs_test_a1"));
}

#[test]
fn stripe_disputes_and_refunds_are_reversals_named_by_their_payment_intent() {
    let dispute = json!({"id": "du_1", "object": "dispute", "amount": 4990, "currency": "eur",
                         "charge": "ch_1", "payment_intent": "pi_3Q1", "reason": "fraudulent",
                         "status": "needs_response", "evidence": {"customer_email_address": "payer@example.com"}});
    let o = stripe_outcome("charge.dispute.created", dispute).expect("dispute");
    assert_eq!(o.kind, OutcomeKind::Reversal(Reversal::Chargeback));
    assert_eq!(o.key.as_deref(), Some("du_1"));
    assert_eq!(o.amount_cents, Some(4990));
    assert!(o.objects.contains(&"pi_3Q1".to_string()), "{:?}", o.objects);
    assert_eq!(
        o.provider_ref, None,
        "a dispute carries no metadata of ours"
    );
    let refund = json!({"id": "re_1", "object": "refund", "amount": 1000, "currency": "eur",
                        "payment_intent": "pi_3Q1", "status": "succeeded"});
    let o = stripe_outcome("refund.created", refund).expect("refund");
    assert_eq!(o.kind, OutcomeKind::Reversal(Reversal::Refund));
    assert_eq!(o.amount_cents, Some(1000));
    assert_eq!(o.key.as_deref(), Some("re_1"));
    // the charge's own event is cumulative; the refund's event is the one that counts
    let charge = json!({"id": "ch_1", "object": "charge", "amount": 4990, "amount_refunded": 1000,
                        "payment_intent": "pi_3Q1", "refunded": false});
    assert_eq!(stripe_outcome("charge.refunded", charge), None);
}

#[test]
fn a_stripe_charge_gives_the_instrument_s_country_and_nothing_else_of_the_card() {
    let charge = json!({"id": "ch_1", "object": "charge", "amount": 4990, "currency": "eur",
                        "payment_intent": "pi_3Q1",
                        "billing_details": {"email": "payer@example.com", "name": "Erika Mustermann"},
                        "payment_method_details": {"type": "card",
                            "card": {"brand": "visa", "country": "AT", "last4": "4242", "exp_month": 12}}});
    let o = stripe_outcome("charge.succeeded", charge).expect("linked");
    assert_eq!(o.kind, OutcomeKind::Linked);
    assert_eq!(o.country, Some(*b"AT"));
}

#[test]
fn stripe_subscription_invoices_pay_periods_and_a_deleted_subscription_ends_the_recurring() {
    let invoice = |amount: i64, reason: &str| {
        json!({"id": "in_2", "object": "invoice", "amount_paid": amount, "currency": "eur",
               "billing_reason": reason, "customer_email": "payer@example.com",
               "customer_name": "Erika Mustermann", "period_start": T - 86_400,
               "parent": {"type": "subscription_details",
                          "subscription_details": {"subscription": "sub_1",
                                                   "metadata": {"provider_ref": REF}}},
               "payments": {"object": "list", "data": [
                   {"payment": {"type": "payment_intent", "payment_intent": "pi_9"}}]}})
    };
    let o = stripe_outcome("invoice.paid", invoice(499, "subscription_cycle")).expect("paid");
    assert_eq!(
        o.kind,
        OutcomeKind::Paid {
            period: Some("in_2".into())
        }
    );
    assert_eq!(o.provider_ref.as_deref(), Some(REF));
    assert_eq!(o.mandate_ref.as_deref(), Some("sub_1"));
    assert!(o.objects.contains(&"pi_9".to_string()), "{:?}", o.objects);
    // the free month's invoice pays nothing
    let free = stripe_outcome("invoice.paid", invoice(0, "subscription_create")).expect("linked");
    assert_eq!(free.kind, OutcomeKind::Linked);
    // Stripe retries a failed renewal itself; the month is simply not paid yet
    let failed = stripe_outcome("invoice.payment_failed", invoice(0, "subscription_cycle"));
    assert_eq!(failed.expect("linked").kind, OutcomeKind::Linked);
    let sub = json!({"id": "sub_1", "object": "subscription", "status": "canceled",
                     "metadata": {"provider_ref": REF}});
    let o = stripe_outcome("customer.subscription.deleted", sub).expect("ended");
    assert_eq!(o.kind, OutcomeKind::RecurringCancelled);
    assert_eq!(
        stripe_outcome(
            "customer.created",
            json!({"id": "cus_1", "email": "payer@example.com"})
        ),
        None
    );
}

// ---- GoCardless webhooks ----

fn gc_batch(events: Vec<Value>) -> Vec<u8> {
    serde_json::to_vec(&json!({ "events": events })).unwrap()
}

fn gc_event(id: &str, resource: &str, action: &str, links: Value) -> Value {
    json!({
        "id": id,
        "created_at": azlin_proto::time::rfc3339(T - 5),
        "resource_type": resource,
        "action": action,
        "links": links,
        "details": {"origin": "bank", "cause": "insufficient_funds", "scheme": "sepa_core",
                    "reason_code": "AM04", "description": "The payer's bank says: Erika Mustermann"},
        "metadata": {},
        "resource_metadata": {"provider_ref": REF}
    })
}

fn gc_outcomes(events: Vec<Value>) -> Vec<Option<crate::providers::Outcome>> {
    let a = gc();
    let body = gc_batch(events);
    let req = webhook(
        "/v1/webhook/gocardless",
        (
            "Webhook-Signature",
            gocardless::sign("gc-webhook-secret", &body),
        ),
        &body,
    );
    let v = a
        .verify_webhook(&req, &gocardless_keys(), T)
        .expect("verifies");
    let shown = format!("{:?}", v.events);
    assert!(!shown.contains("Mustermann"), "{shown}");
    v.events.iter().map(|e| a.map(e)).collect()
}

#[test]
fn a_gocardless_webhook_counts_only_with_the_hmac_of_its_body_and_is_refused_with_498() {
    let a = gc();
    let keys = gocardless_keys();
    let body = gc_batch(vec![gc_event(
        "EV1",
        "payments",
        "confirmed",
        json!({"payment": "PM1"}),
    )]);
    let good = gocardless::sign("gc-webhook-secret", &body);
    assert_eq!(good.len(), 64, "a hex digest");
    let req = |h: String| webhook("/v1/webhook/gocardless", ("Webhook-Signature", h), &body);
    assert!(a.verify_webhook(&req(good), &keys, T).is_ok());
    let bad = gocardless::sign("another", &body);
    assert_eq!(
        a.verify_webhook(&req(bad), &keys, T).err(),
        Some(WebhookError::BadSignature)
    );
    assert_eq!(
        a.refusal_status(),
        498,
        "GoCardless's documented answer to a bad signature"
    );
    assert_eq!(stripe().refusal_status(), 401);
    let many: Vec<Value> = (0..=gocardless::MAX_EVENTS)
        .map(|i| {
            gc_event(
                &format!("EV{i}"),
                "payments",
                "created",
                json!({"payment": "PM1"}),
            )
        })
        .collect();
    let body = gc_batch(many);
    let req = webhook(
        "/v1/webhook/gocardless",
        (
            "Webhook-Signature",
            gocardless::sign("gc-webhook-secret", &body),
        ),
        &body,
    );
    assert!(matches!(
        a.verify_webhook(&req, &keys, T),
        Err(WebhookError::Malformed(_))
    ));
}

#[test]
fn a_fulfilled_billing_request_authorizes_and_names_its_mandate_and_subscription() {
    let links = json!({"billing_request": "BRQ1", "mandate_request_mandate": "MD1",
                       "subscription_request_subscription": "SB1", "customer": "CU1"});
    let out = gc_outcomes(vec![gc_event(
        "EV1",
        "billing_requests",
        "fulfilled",
        links,
    )]);
    let o = out[0].clone().expect("an outcome");
    assert_eq!(o.kind, OutcomeKind::Authorized);
    assert_eq!(o.provider_ref.as_deref(), Some(REF));
    assert_eq!(o.mandate_ref.as_deref(), Some("MD1"));
    for id in ["BRQ1", "MD1", "SB1"] {
        assert!(o.objects.contains(&id.to_string()), "{id}: {:?}", o.objects);
    }
    assert!(
        !o.objects.contains(&"CU1".to_string()),
        "the customer is the payer's: never kept"
    );
    let out = gc_outcomes(vec![gc_event(
        "EV2",
        "billing_requests",
        "cancelled",
        json!({"billing_request": "BRQ1"}),
    )]);
    assert!(matches!(
        out[0].clone().map(|o| o.kind),
        Some(OutcomeKind::Declined { .. })
    ));
}

#[test]
fn gocardless_payment_events_follow_the_sepa_timeline() {
    let pm = |action: &str| {
        gc_event(
            &format!("EV_{action}"),
            "payments",
            action,
            json!({"payment": "PM1"}),
        )
    };
    let out = gc_outcomes(vec![
        gc_event(
            "EV_created",
            "payments",
            "created",
            json!({"payment": "PM1", "subscription": "SB1"}),
        ),
        pm("submitted"),
        pm("confirmed"),
        pm("paid_out"),
        pm("failed"),
        pm("charged_back"),
    ]);
    let kinds: Vec<Option<OutcomeKind>> = out.iter().map(|o| o.clone().map(|o| o.kind)).collect();
    assert_eq!(
        kinds[0],
        Some(OutcomeKind::Linked),
        "created links PM1 to SB1"
    );
    assert!(out[0].clone().unwrap().objects.contains(&"SB1".to_string()));
    assert_eq!(kinds[1], None, "submitted changes nothing");
    assert_eq!(
        kinds[2],
        Some(OutcomeKind::Paid {
            period: Some("PM1".into())
        })
    );
    assert_eq!(
        kinds[3],
        Some(OutcomeKind::Settled),
        "paid out: the euros of a payment in another currency are known"
    );
    assert_eq!(
        kinds[4],
        Some(OutcomeKind::Failed {
            reason: "AM04".into()
        })
    );
    assert_eq!(kinds[5], Some(OutcomeKind::Reversal(Reversal::Chargeback)));
    let back = out[5].clone().unwrap();
    assert_eq!(back.key.as_deref(), Some("PM1"));
    assert_eq!(
        back.fetch.as_deref(),
        Some("PM1"),
        "the amount is the payment's: read it"
    );
    let out = gc_outcomes(vec![
        gc_event(
            "EV_sub",
            "subscriptions",
            "cancelled",
            json!({"subscription": "SB1"}),
        ),
        gc_event(
            "EV_ref",
            "refunds",
            "created",
            json!({"refund": "RF1", "payment": "PM1"}),
        ),
        gc_event(
            "EV_cust",
            "customers",
            "updated",
            json!({"customer": "CU1"}),
        ),
    ]);
    assert_eq!(
        out[0].clone().map(|o| o.kind),
        Some(OutcomeKind::RecurringCancelled)
    );
    let refund = out[1].clone().expect("refund");
    assert_eq!(refund.kind, OutcomeKind::Reversal(Reversal::Refund));
    assert_eq!(refund.fetch.as_deref(), Some("RF1"));
    assert_eq!(out[2], None);
}

// ---- the dev provider (AZLINSEC17) as an adapter ----

#[test]
fn the_dev_provider_is_an_adapter_with_its_own_signature_header() {
    let a = fake::Fake;
    assert_eq!(a.id(), "fake");
    let keys = Secrets {
        id: "fake".into(),
        webhook_secrets: vec!["whsec_dev".into()],
        ..stripe_keys()
    };
    let body = serde_json::to_vec(&json!({"event": "paid", "event_id": "e1", "created_at": T,
                                          "checkout_id": "ck_1", "amount_cents": 499,
                                          "provider_ref": "PM-1", "mandate_ref": "MD-1"}))
    .unwrap();
    let sig = crate::payments::webhook_signature("whsec_dev", &body);
    let req = webhook(
        "/v1/webhook/provider",
        (crate::payments::SIGNATURE_HEADER, sig),
        &body,
    );
    let v = a.verify_webhook(&req, &keys, T).expect("verifies");
    let o = a.map(&v.events[0]).expect("an outcome");
    assert_eq!(o.kind, OutcomeKind::Authorized);
    assert_eq!(o.mandate_ref.as_deref(), Some("MD-1"));
    assert!(fake::signature_ok(
        &keys.webhook_secrets,
        &body,
        Some(&crate::payments::webhook_signature("whsec_dev", &body))
    ));
    let wrong = webhook(
        "/v1/webhook/provider",
        (crate::payments::SIGNATURE_HEADER, "00".into()),
        &body,
    );
    assert_eq!(
        a.verify_webhook(&wrong, &keys, T).err(),
        Some(WebhookError::BadSignature)
    );
}

// ---- the requests the adapters send ----

#[test]
fn every_stripe_type_the_registry_names_is_a_type_the_adapter_sends() {
    // Stripe's types include digits (`p24`); a session for each route's own type
    let registry = azul_pay_methods::Registry::builtin().expect("the registry");
    let answer = json!({"id": "cs_test_a1", "object": "checkout.session", "url": "https://checkout.stripe.com/c/pay/cs_test_a1",
                        "status": "open", "expires_at": T + 3600, "ui_mode": "hosted_page"});
    for r in registry.routes.iter().filter(|r| r.provider == "stripe") {
        let http = Recorder::answering(vec![(200, answer.clone()), (200, answer.clone())]);
        let req = SessionRequest {
            method: &r.method,
            provider_type: &r.provider_type,
            ..session_request("card", SurfaceKind::Page, false)
        };
        ready(stripe().create_session(&http, &stripe_keys(), &req))
            .unwrap_or_else(|e| panic!("{}: {e}", r.provider_type));
        let sent = http.seen();
        let last = sent.last().expect("the session request");
        assert_eq!(last.form()["payment_method_types[0]"], r.provider_type);
    }
}

#[test]
fn a_stripe_session_is_created_once_per_provider_reference_and_never_names_the_checkout() {
    let http = Recorder::answering(vec![(
        200,
        json!({"id": "cs_test_a1", "object": "checkout.session", "client_secret": "cs_test_a1_secret_xyz",
               "url": null, "status": "open", "expires_at": T + 3600, "ui_mode": "elements"}),
    )]);
    let req = session_request("sepa_debit", SurfaceKind::Fields, false);
    let s = ready(stripe().create_session(&http, &stripe_keys(), &req)).expect("a session");
    assert_eq!(s.session_id, "cs_test_a1");
    match &s.surface {
        Surface::Fields {
            page,
            publishable_key,
            client_secret,
        } => {
            assert_eq!(page, "https://pay.azlin.io/fields/stripe/v1");
            assert_eq!(publishable_key, "pk_test_public");
            assert_eq!(client_secret.expose(), "cs_test_a1_secret_xyz");
        }
        other => panic!("{other:?}"),
    }
    let shown = format!("{s:?}");
    assert!(
        !shown.contains("secret_xyz"),
        "a client secret is never in Debug: {shown}"
    );
    let sent = http.seen();
    assert_eq!(sent.len(), 1);
    let call = &sent[0];
    assert_eq!(call.method, "POST");
    assert_eq!(call.url, "https://api.stripe.com/v1/checkout/sessions");
    assert_eq!(call.bearer.as_deref(), Some("sk_test_secret"));
    assert_eq!(
        call.content_type.as_deref(),
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(call.header("Idempotency-Key"), Some(REF));
    assert_eq!(call.header("Stripe-Version"), Some(stripe::VERSION));
    let f = call.form();
    assert_eq!(f["mode"], "payment");
    assert_eq!(f["ui_mode"], "elements");
    assert_eq!(f["client_reference_id"], REF);
    assert_eq!(f["metadata[provider_ref]"], REF);
    assert_eq!(f["payment_intent_data[metadata][provider_ref]"], REF);
    assert_eq!(f["payment_method_types[0]"], "sepa_debit");
    assert_eq!(f["line_items[0][price_data][currency]"], "eur");
    assert_eq!(f["line_items[0][price_data][unit_amount]"], "4990");
    assert_eq!(f["return_url"], "https://pay.azlin.io/return/ok");
    assert!(
        !f.contains_key("cancel_url"),
        "not allowed with ui_mode elements"
    );
    assert_eq!(f["expires_at"], (T + 3600).to_string());
    assert!(
        !call.body.contains("ck_"),
        "the provider never sees the checkout id: {}",
        call.body
    );
}

#[test]
fn a_recurring_stripe_session_is_a_subscription_with_the_free_month_as_its_trial() {
    let http = Recorder::answering(vec![(
        200,
        json!({"id": "cs_test_s1", "url": "https://checkout.stripe.com/c/pay/cs_test_s1", "status": "open"}),
    )]);
    let req = session_request("card", SurfaceKind::Page, true);
    let s = ready(stripe().create_session(&http, &stripe_keys(), &req)).expect("a session");
    assert_eq!(
        s.surface,
        Surface::Page {
            url: "https://checkout.stripe.com/c/pay/cs_test_s1".into()
        }
    );
    let f = http.seen()[0].form();
    assert_eq!(f["mode"], "subscription");
    assert_eq!(f["ui_mode"], "hosted_page");
    assert_eq!(f["line_items[0][price_data][recurring][interval]"], "month");
    assert_eq!(f["subscription_data[metadata][provider_ref]"], REF);
    assert_eq!(f["subscription_data[trial_period_days]"], "30");
    assert_eq!(f["success_url"], "https://pay.azlin.io/return/ok");
    assert_eq!(f["cancel_url"], "https://pay.azlin.io/return/cancel");
    assert!(!f.contains_key("payment_intent_data[metadata][provider_ref]"));
}

/// REVIEW28 T1-1: the adapter only makes the new session; it does not expire the old one. The
/// route does that once the checkout names the new session, so the old one's expiry event closes
/// nothing.
#[test]
fn a_stripe_surface_switch_makes_a_new_session_under_a_new_key_and_leaves_the_old_to_the_route() {
    let http = Recorder::answering(vec![(
        200,
        json!({"id": "cs_test_b2", "url": "https://checkout.stripe.com/c/pay/cs_test_b2"}),
    )]);
    let c = Checkout {
        provider_ref: REF.into(),
        currency: "EUR".into(),
        session_id: Some("cs_test_a1".into()),
        mandate_ref: None,
        objects: vec![],
        recurring: false,
    };
    let req = session_request("card", SurfaceKind::Page, false);
    let s = ready(stripe().switch_surface(&http, &stripe_keys(), &c, &req)).expect("switched");
    assert_eq!(s.session_id, "cs_test_b2");
    let sent = http.seen();
    assert_eq!(sent.len(), 1, "one request, no expiry: {sent:?}");
    assert_eq!(sent[0].url, "https://api.stripe.com/v1/checkout/sessions");
    assert_eq!(
        sent[0].header("Idempotency-Key"),
        Some(format!("{REF}/after/cs_test_a1/{}", req.expires_at).as_str())
    );
}

/// REVIEW28 T1-N1: a retried switch asks for a later `expires_at`; Stripe refuses a key reused
/// with other parameters, so the key carries the expiry: the retry gets its own key (and its own
/// session) instead of an `idempotency_error`. The same request twice keeps the same key. Before,
/// both keys were `{ref}/after/{old}`.
#[test]
fn t1_n1_a_retried_stripe_switch_with_a_later_expiry_uses_another_idempotency_key() {
    let c = Checkout {
        provider_ref: REF.into(),
        currency: "EUR".into(),
        session_id: Some("cs_test_a1".into()),
        mandate_ref: None,
        objects: vec![],
        recurring: false,
    };
    let key_for = |later: i64| {
        let http = Recorder::answering(vec![(
            200,
            json!({"id": "cs_test_b2", "url": "https://checkout.stripe.com/c/pay/cs_test_b2"}),
        )]);
        let mut req = session_request("card", SurfaceKind::Page, false);
        req.expires_at += later;
        ready(stripe().switch_surface(&http, &stripe_keys(), &c, &req)).expect("switched");
        http.seen()[0].header("Idempotency-Key").map(String::from)
    };
    assert_ne!(key_for(0), key_for(90), "another expiry is another request");
    assert_eq!(key_for(90), key_for(90), "the same request keeps its key");
}

/// Stripe's documented Checkout Session id (https://docs.stripe.com/api/checkout/sessions/object,
/// read 2026-11-07, `cs_test_` and 58 characters), as a live account's: 66 characters. The longest
/// id any other test of this crate uses is 21.
const SESSION_66: &str = "cs_live_a11YYufWQzNY63zpQ6QSNRQhkUpVph4WRmzW0zWJO2znZKdVujZ0N0S22u";
/// A second one, the session a switch replaced.
const SESSION_66_OLD: &str = "cs_live_b22ZZvgXRaOZ74aqR7RTSORiLvVqWi5XSnaX1aXKP3aoALeWvkA1O1T33v";

/// REVIEW28-delta MONEY-APPS-2, the `create` site: Stripe answers `POST /v1/checkout/sessions` with
/// an id of 66 characters and `clean_id` kept 64, so the adapter said "a session without an id" and
/// no Stripe checkout could start (the route expired the checkout and answered 502). The session
/// is made under its whole id, and the object linked to the checkout is that id.
#[test]
fn x_delta_money_apps_2_create_takes_a_66_character_stripe_session_id() {
    assert_eq!(SESSION_66.len(), 66, "the length Stripe documents");
    assert_eq!(SESSION_66_OLD.len(), 66);
    let http = Recorder::answering(vec![(
        200,
        json!({"id": SESSION_66, "object": "checkout.session",
               "url": format!("https://checkout.stripe.com/c/pay/{SESSION_66}"),
               "status": "open", "expires_at": T + 3600}),
    )]);
    let req = session_request("card", SurfaceKind::Page, false);
    let s = ready(stripe().create_session(&http, &stripe_keys(), &req))
        .expect("a 66-character session id is a session id");
    assert_eq!(s.session_id, SESSION_66);
    assert_eq!(s.objects, vec![SESSION_66.to_string()]);
}

/// MONEY-APPS-2, the `expire` site: `Stripe::expire` refused a 66-character id as "not a session
/// id", so an abandon, a surface switch and the T1-1 expiry of the replaced session all failed.
#[test]
fn x_delta_money_apps_2_expire_takes_a_66_character_stripe_session_id() {
    let http = Recorder::answering(vec![(
        200,
        json!({"id": SESSION_66, "object": "checkout.session", "status": "expired"}),
    )]);
    ready(stripe().expire_session(&http, &stripe_keys(), SESSION_66, T))
        .expect("a 66-character session id is a session id");
    let sent = http.seen();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(
        sent[0].url,
        format!("https://api.stripe.com/v1/checkout/sessions/{SESSION_66}/expire")
    );
}

/// MONEY-APPS-2, the `fetch` site: the hourly reconcile reads a pending checkout back by its
/// session id; `fetch` refused a 66-character one as "not an object id", so a lost webhook was
/// never found. The read goes to the session's own URL and the event names the session.
#[test]
fn x_delta_money_apps_2_fetch_reads_a_66_character_stripe_session_id() {
    let http = Recorder::answering(vec![(
        200,
        json!({"id": SESSION_66, "object": "checkout.session", "status": "expired",
               "client_reference_id": REF, "created": T - 60}),
    )]);
    let ev = ready(stripe().fetch(&http, &stripe_keys(), SESSION_66, T))
        .expect("a 66-character session id is an object id");
    assert_eq!(ev.object_id.as_deref(), Some(SESSION_66));
    let sent = http.seen();
    assert_eq!(
        sent[0].url,
        format!("https://api.stripe.com/v1/checkout/sessions/{SESSION_66}")
    );
}

/// MONEY-APPS-2, the `map` site (the one T1-1 stands on): an event about a session of 66
/// characters carried no `object_id`, so the outcome named no session and the route's expiry
/// closed the checkout whatever session it was on. A live and a test-mode id are named alike.
#[test]
fn x_delta_money_apps_2_a_session_event_with_a_66_character_id_names_its_session() {
    let test_mode = SESSION_66.replacen("cs_live_", "cs_test_", 1);
    for id in [SESSION_66, SESSION_66_OLD, test_mode.as_str()] {
        let expired = json!({"id": id, "object": "checkout.session",
                             "client_reference_id": REF, "status": "expired"});
        let o = stripe_outcome("checkout.session.expired", expired).expect("expired");
        assert_eq!(o.kind, OutcomeKind::Expired);
        assert_eq!(
            o.session.as_deref(),
            Some(id),
            "the outcome names the session that ran out, whatever its length"
        );
        let completed = json!({"id": id, "object": "checkout.session",
                               "client_reference_id": REF, "payment_status": "paid",
                               "status": "complete", "amount_total": 4990});
        let o = stripe_outcome("checkout.session.completed", completed).expect("completed");
        assert_eq!(o.session.as_deref(), Some(id));
        assert!(
            o.objects.contains(&id.to_string()),
            "linked: {:?}",
            o.objects
        );
    }
}

/// MONEY-APPS-6: the adapter says which of a checkout's linked objects are its sessions and which
/// are its payments, so the reconcile can end a replaced session and the Paid arm can tell a second
/// payment; an adapter that does not say says none and nothing is swept or flagged for it.
#[test]
fn x_delta_money_apps_6_stripe_tells_its_sessions_and_payments_among_a_checkout_s_objects() {
    let objects: Vec<String> = ["cs_a", "pi_1", "sub_1", "cs_b", "re_1", "pi_2"]
        .iter()
        .map(|o| o.to_string())
        .collect();
    let a = stripe();
    assert_eq!(a.sessions_among(&objects), [&objects[0], &objects[3]]);
    assert_eq!(a.payments_among(&objects), [&objects[1], &objects[5]]);
    assert!(gc().sessions_among(&objects).is_empty());
    assert!(gc().payments_among(&objects).is_empty());
}

/// MONEY-APPS-2, the cap itself: one cap of 255 for a provider's id, the most Stripe documents; a
/// character outside the alphabet still drops the id, and our own references (`pr_`, 29 characters
/// made here) stay at the 64 they always had.
#[test]
fn x_delta_money_apps_2_clean_id_keeps_an_id_up_to_255_characters_and_clean_ref_stays_short() {
    use crate::providers::{clean_id, clean_ref, MAX_ID_LEN, MAX_REF_LEN};
    assert_eq!((MAX_ID_LEN, MAX_REF_LEN), (255, 64));
    let id = |n: usize| "a".repeat(n);
    assert_eq!(clean_id(Some(&id(64))), Some(id(64)));
    assert_eq!(clean_id(Some(&id(66))), Some(id(66)), "Stripe's session id");
    assert_eq!(clean_id(Some(&id(255))), Some(id(255)));
    assert_eq!(clean_id(Some(&id(256))), None, "one more is dropped");
    assert_eq!(
        clean_id(Some(&format!("{}/", id(65)))),
        None,
        "the alphabet is unchanged"
    );
    assert_eq!(clean_id(Some("")), None);
    let reference = |n: usize| format!("pr_{}", "a".repeat(n - 3));
    assert_eq!(clean_ref(Some(&reference(29))), Some(reference(29)));
    assert_eq!(clean_ref(Some(&reference(64))), Some(reference(64)));
    assert_eq!(
        clean_ref(Some(&reference(65))),
        None,
        "a reference of ours is never longer than it was made"
    );
}

/// MONEY-APPS-2, what the cap lets into a request: a Stripe idempotency key is at most 255
/// characters, and the keys that name an object (a refund's PaymentIntent, a switch's replaced
/// session) could pass it with an id the cap admits. Over the limit the key is our reference and a
/// digest of the whole: still one key per request. Short ids keep the keys Stripe has seen.
#[test]
fn x_delta_money_apps_2_a_stripe_idempotency_key_never_passes_255_characters() {
    let long_pi = format!("pi_{}", "a".repeat(252));
    let long_cs = format!("cs_live_{}", "b".repeat(247));
    assert_eq!((long_pi.len(), long_cs.len()), (255, 255));
    let refund_key = |pi: &str, cents: i64| {
        let http = Recorder::answering(vec![(200, json!({"id": "re_1", "status": "succeeded"}))]);
        let c = Checkout {
            provider_ref: REF.into(),
            currency: "EUR".into(),
            session_id: Some(SESSION_66.into()),
            mandate_ref: None,
            objects: vec![],
            recurring: false,
        };
        ready(stripe().refund(&http, &stripe_keys(), &c, pi, cents, T)).expect("refunded");
        http.seen()[0]
            .header("Idempotency-Key")
            .map(String::from)
            .expect("a key")
    };
    let (a, b) = (refund_key(&long_pi, 1000), refund_key(&long_pi, 1001));
    assert!(
        a.len() <= 255 && b.len() <= 255,
        "{} and {}",
        a.len(),
        b.len()
    );
    assert_ne!(a, b, "another amount is another request");
    assert_eq!(
        a,
        refund_key(&long_pi, 1000),
        "the same request keeps its key"
    );
    assert!(a.starts_with(&format!("{REF}/")), "{a}");
    assert_eq!(
        refund_key("pi_3Q1", 1000),
        format!("{REF}/refund/pi_3Q1/1000"),
        "a short id keeps the key it always had"
    );
    let switch_key = |old: &str, later: i64| {
        let http = Recorder::answering(vec![(
            200,
            json!({"id": SESSION_66, "url": format!("https://checkout.stripe.com/c/pay/{SESSION_66}")}),
        )]);
        let c = Checkout {
            provider_ref: REF.into(),
            currency: "EUR".into(),
            session_id: Some(old.into()),
            mandate_ref: None,
            objects: vec![],
            recurring: false,
        };
        let mut req = session_request("card", SurfaceKind::Page, false);
        req.expires_at += later;
        ready(stripe().switch_surface(&http, &stripe_keys(), &c, &req)).expect("switched");
        http.seen()[0]
            .header("Idempotency-Key")
            .map(String::from)
            .expect("a key")
    };
    let (a, b) = (switch_key(&long_cs, 0), switch_key(&long_cs, 90));
    assert!(
        a.len() <= 255 && b.len() <= 255,
        "{} and {}",
        a.len(),
        b.len()
    );
    assert_ne!(a, b, "another expiry is another request");
    let other = format!("cs_live_{}", "c".repeat(247));
    assert_ne!(
        a,
        switch_key(&other, 0),
        "another replaced session is another request"
    );
    assert_eq!(a, switch_key(&long_cs, 0), "the same request keeps its key");
    assert_eq!(
        switch_key(SESSION_66_OLD, 0),
        format!("{REF}/after/{SESSION_66_OLD}/{}", T + 3600),
        "a real session id keeps the key T1-N1 made"
    );
}

#[test]
fn stripe_refunds_name_the_payment_intent_and_cancelling_deletes_the_subscription() {
    let http = Recorder::answering(vec![
        (
            200,
            json!({"id": "re_1", "status": "succeeded", "amount": 1000}),
        ),
        (200, json!({"id": "sub_1", "status": "canceled"})),
    ]);
    let c = Checkout {
        provider_ref: REF.into(),
        currency: "EUR".into(),
        session_id: Some("cs_test_a1".into()),
        mandate_ref: Some("sub_1".into()),
        objects: vec!["pi_3Q1".into(), "sub_1".into()],
        recurring: true,
    };
    ready(stripe().refund(&http, &stripe_keys(), &c, "pi_3Q1", 1000, T)).expect("refunded");
    ready(stripe().cancel_recurring(&http, &stripe_keys(), &c, T)).expect("cancelled");
    let sent = http.seen();
    assert_eq!(sent[0].url, "https://api.stripe.com/v1/refunds");
    let f = sent[0].form();
    assert_eq!(f["payment_intent"], "pi_3Q1");
    assert_eq!(f["amount"], "1000");
    // TESTREVIEW27 (provider_tests.rs:986): the key names the payment and the amount, so two
    // refunds of one payment are two, and none collides with the session's key
    assert_eq!(
        sent[0].header("Idempotency-Key"),
        Some(format!("{REF}/refund/pi_3Q1/1000").as_str())
    );
    assert_eq!(sent[1].method, "DELETE");
    assert_eq!(sent[1].url, "https://api.stripe.com/v1/subscriptions/sub_1");
}

#[test]
fn a_gocardless_session_is_a_billing_request_with_its_flow() {
    let http = Recorder::answering(vec![
        (
            201,
            json!({"billing_requests": {"id": "BRQ1", "status": "pending"}}),
        ),
        (
            201,
            json!({"billing_request_flows": {"id": "BRF1",
            "authorisation_url": "https://pay-sandbox.gocardless.com/billing/static/flow?id=BRF1",
            "expires_at": azlin_proto::time::rfc3339(T + 7 * 86_400)}}),
        ),
    ]);
    let req = gc_request(SurfaceKind::Page, false);
    let s = ready(gc().create_session(&http, &gocardless_keys(), &req)).expect("a session");
    assert_eq!(s.session_id, "BRQ1");
    assert_eq!(
        s.surface,
        Surface::Page {
            url: "https://pay-sandbox.gocardless.com/billing/static/flow?id=BRF1".into()
        }
    );
    assert_eq!(s.expires_at, T + 7 * 86_400);
    let sent = http.seen();
    assert_eq!(
        sent[0].url,
        "https://api-sandbox.gocardless.com/billing_requests"
    );
    assert_eq!(
        sent[0].header("GoCardless-Version"),
        Some(gocardless::VERSION)
    );
    assert_eq!(sent[0].header("Idempotency-Key"), Some(REF));
    assert_eq!(sent[0].bearer.as_deref(), Some("sandbox_token"));
    let br = &sent[0].json()["billing_requests"];
    assert_eq!(br["mandate_request"]["scheme"], "sepa_core");
    assert_eq!(br["mandate_request"]["currency"], "EUR");
    assert_eq!(br["metadata"]["provider_ref"], REF);
    // a prepaid checkout is one charge: a subscription that ends after its first payment
    assert_eq!(br["subscription_request"]["amount"], 4990);
    assert_eq!(br["subscription_request"]["count"], 1);
    assert!(!sent[0].body.contains("ck_"), "{}", sent[0].body);
    assert_eq!(
        sent[1].url,
        "https://api-sandbox.gocardless.com/billing_request_flows"
    );
    let flow = &sent[1].json()["billing_request_flows"];
    assert_eq!(flow["links"]["billing_request"], "BRQ1");
    assert_eq!(flow["redirect_uri"], "https://pay.azlin.io/return/ok");
    assert_eq!(flow["exit_uri"], "https://pay.azlin.io/return/cancel");
}

#[test]
fn a_recurring_gocardless_subscription_starts_after_the_free_month() {
    let http = Recorder::answering(vec![
        (201, json!({"billing_requests": {"id": "BRQ2"}})),
        (
            201,
            json!({"billing_request_flows": {"id": "BRF2", "authorisation_url": "https://pay-sandbox.gocardless.com/f"}}),
        ),
    ]);
    let req = gc_request(SurfaceKind::Browser, true);
    ready(gc().create_session(&http, &gocardless_keys(), &req)).expect("a session");
    let br = &http.seen()[0].json()["billing_requests"];
    assert_eq!(br["subscription_request"]["interval_unit"], "monthly");
    assert!(br["subscription_request"].get("count").is_none(), "{br}");
    let start = azlin_proto::time::ymd(T + 30 * 86_400);
    assert_eq!(br["subscription_request"]["start_date"], start.as_str());
}

#[test]
fn a_repeated_gocardless_create_reads_the_billing_request_the_first_one_made() {
    let http = Recorder::answering(vec![
        (
            409,
            json!({"error": {"code": 409, "type": "invalid_state",
            "errors": [{"reason": "idempotent_creation_conflict",
                        "links": {"conflicting_resource_id": "BRQ1"}}]}}),
        ),
        (
            200,
            json!({"billing_requests": {"id": "BRQ1", "status": "pending"}}),
        ),
        (
            201,
            json!({"billing_request_flows": {"id": "BRF1", "authorisation_url": "https://pay-sandbox.gocardless.com/f"}}),
        ),
    ]);
    let req = gc_request(SurfaceKind::Page, false);
    let s = ready(gc().create_session(&http, &gocardless_keys(), &req)).expect("a session");
    assert_eq!(s.session_id, "BRQ1");
    let sent = http.seen();
    assert_eq!(sent[1].method, "GET");
    assert_eq!(
        sent[1].url,
        "https://api-sandbox.gocardless.com/billing_requests/BRQ1"
    );
}

#[test]
fn gocardless_refunds_confirm_their_total_and_cancelling_ends_the_subscription() {
    let http = Recorder::answering(vec![
        (201, json!({"refunds": {"id": "RF1", "amount": 4990}})),
        (
            200,
            json!({"subscriptions": {"id": "SB1", "status": "cancelled"}}),
        ),
    ]);
    let c = Checkout {
        provider_ref: REF.into(),
        currency: "EUR".into(),
        session_id: Some("BRQ1".into()),
        mandate_ref: Some("MD1".into()),
        objects: vec!["BRQ1".into(), "MD1".into(), "SB1".into(), "PM1".into()],
        recurring: true,
    };
    ready(gc().refund(&http, &gocardless_keys(), &c, "PM1", 4990, T)).expect("refunded");
    ready(gc().cancel_recurring(&http, &gocardless_keys(), &c, T)).expect("cancelled");
    let sent = http.seen();
    assert_eq!(sent[0].url, "https://api-sandbox.gocardless.com/refunds");
    let r = &sent[0].json()["refunds"];
    assert_eq!(r["amount"], 4990);
    assert_eq!(r["total_amount_confirmation"], 4990);
    assert_eq!(r["links"]["payment"], "PM1");
    assert_eq!(
        sent[1].url,
        "https://api-sandbox.gocardless.com/subscriptions/SB1/actions/cancel"
    );
}

#[test]
fn a_provider_error_is_a_code_never_the_provider_s_text() {
    let http = Recorder::answering(vec![(
        402,
        json!({"error": {"type": "card_error", "code": "card_declined",
                         "message": "Your card was declined for payer@example.com"}}),
    )]);
    let req = session_request("card", SurfaceKind::Page, false);
    let err = ready(stripe().create_session(&http, &stripe_keys(), &req)).expect_err("refused");
    let shown = err.to_string();
    assert!(shown.contains("card_declined"), "{shown}");
    assert!(!shown.contains("payer@example.com"), "{shown}");
    let down = Recorder::answering(vec![(503, json!({}))]);
    let err = ready(stripe().create_session(&down, &stripe_keys(), &req)).expect_err("down");
    assert!(err.retryable(), "{err}");
}

#[test]
fn stripe_makes_no_fields_session_without_a_fields_page() {
    let without = Stripe::new("stripe", stripe::API, None);
    assert!(!without.can_show(SurfaceKind::Fields));
    assert!(without.can_show(SurfaceKind::Page) && without.can_show(SurfaceKind::Browser));
    let http = Recorder::answering(vec![(
        200,
        json!({"id": "cs_test_x", "client_secret": "cs_test_x_secret_y"}),
    )]);
    let req = session_request("card", SurfaceKind::Fields, false);
    let err = ready(without.create_session(&http, &stripe_keys(), &req))
        .expect_err("no page to show the fields on");
    assert!(
        matches!(err, crate::providers::AdapterError::Unsupported(_)),
        "{err}"
    );
    assert!(
        http.seen().is_empty(),
        "no session made for a surface that cannot be shown"
    );
    assert!(stripe().can_show(SurfaceKind::Fields));
}

// ---- Stripe's local methods ----

fn local_request(
    method: &'static str,
    provider_type: &'static str,
    convert: bool,
) -> SessionRequest<'static> {
    SessionRequest {
        provider_type,
        convert,
        ..session_request(method, SurfaceKind::Page, false)
    }
}

fn session_answer() -> (u16, Value) {
    (
        200,
        json!({"id": "cs_test_local", "url": "https://checkout.stripe.com/c/pay/cs_test_local"}),
    )
}

#[test]
fn a_stripe_session_names_the_route_s_own_method_type() {
    let http = Recorder::answering(vec![session_answer()]);
    ready(stripe().create_session(&http, &stripe_keys(), &local_request("blik", "blik", false)))
        .expect("a session");
    let form = http.seen()[0].form();
    assert_eq!(form["payment_method_types[0]"], "blik");
    assert_eq!(form["ui_mode"], "hosted_page");
    assert!(
        !form.contains_key("adaptive_pricing[enabled]"),
        "a euro method is charged as it is"
    );
    let http = Recorder::answering(vec![session_answer()]);
    ready(stripe().create_session(
        &http,
        &stripe_keys(),
        &local_request("apple_pay", "card", false),
    ))
    .expect("a session");
    assert_eq!(
        http.seen()[0].form()["payment_method_types[0]"],
        "card",
        "Apple Pay is a card at Stripe"
    );
}

#[test]
fn a_payment_the_provider_converts_asks_for_adaptive_pricing() {
    let http = Recorder::answering(vec![session_answer()]);
    ready(stripe().create_session(
        &http,
        &stripe_keys(),
        &local_request("twint", "twint", true),
    ))
    .expect("a session");
    let form = http.seen()[0].form();
    assert_eq!(form["adaptive_pricing[enabled]"], "true");
    assert_eq!(
        form["line_items[0][price_data][currency]"], "eur",
        "the price stays the ladder's"
    );
}

#[test]
fn wechat_pay_is_asked_for_its_web_client() {
    let http = Recorder::answering(vec![session_answer()]);
    ready(stripe().create_session(
        &http,
        &stripe_keys(),
        &local_request("wechat_pay", "wechat_pay", false),
    ))
    .expect("a session");
    assert_eq!(
        http.seen()[0].form()["payment_method_options[wechat_pay][client]"],
        "web"
    );
}

#[test]
fn a_bank_transfer_gets_a_customer_without_payer_data_and_a_euro_account() {
    let http = Recorder::answering(vec![(200, json!({"id": "cus_bt"})), session_answer()]);
    ready(stripe().create_session(
        &http,
        &stripe_keys(),
        &local_request("bank_transfer", "customer_balance", false),
    ))
    .expect("a session");
    let seen = http.seen();
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(seen[0].url.ends_with("/v1/customers"));
    let customer = seen[0].form();
    assert_eq!(customer["metadata[provider_ref]"], REF);
    assert!(
        customer
            .keys()
            .all(|k| !k.starts_with("email") && !k.starts_with("name")),
        "{customer:?}"
    );
    assert_eq!(
        seen[0].header("Idempotency-Key"),
        Some(format!("{REF}/customer").as_str())
    );
    let form = seen[1].form();
    assert_eq!(form["customer"], "cus_bt");
    assert_eq!(form["payment_method_types[0]"], "customer_balance");
    assert_eq!(
        form["payment_method_options[customer_balance][funding_type]"],
        "bank_transfer"
    );
    assert_eq!(
        form["payment_method_options[customer_balance][bank_transfer][type]"],
        "eu_bank_transfer"
    );
    assert_eq!(
        form["payment_method_options[customer_balance][bank_transfer][eu_bank_transfer][country]"],
        "DE"
    );
}

#[test]
fn a_method_type_that_is_no_stripe_id_is_refused_before_a_request() {
    let http = Recorder::answering(vec![session_answer()]);
    let err = ready(stripe().create_session(
        &http,
        &stripe_keys(),
        &local_request("card", "card&mode=setup", false),
    ))
    .expect_err("refused");
    assert!(
        matches!(err, crate::providers::AdapterError::Unsupported(_)),
        "{err}"
    );
    assert!(http.seen().is_empty());
}

/// A GoCardless session request: SEPA Direct Debit is the `sepa_core` scheme at GoCardless.
fn gc_request(surface: SurfaceKind, recurring: bool) -> SessionRequest<'static> {
    SessionRequest {
        provider_type: "sepa_core",
        ..session_request("sepa_debit", surface, recurring)
    }
}

#[test]
fn a_gocardless_billing_request_names_the_route_s_scheme_and_currency() {
    let http = Recorder::answering(vec![
        (
            201,
            json!({"billing_requests": {"id": "BRQ1", "status": "pending"}}),
        ),
        (
            201,
            json!({"billing_request_flows": {"id": "BRF1", "authorisation_url": "https://pay-sandbox.gocardless.com/billing/static/flow?id=BRF1"}}),
        ),
    ]);
    let req = SessionRequest {
        method: "bacs_debit",
        provider_type: "bacs",
        currency: "GBP",
        ..session_request("bacs_debit", SurfaceKind::Page, false)
    };
    ready(gc().create_session(&http, &gocardless_keys(), &req)).expect("a session");
    let body = http.seen()[0].json();
    assert_eq!(
        body["billing_requests"]["mandate_request"]["scheme"],
        "bacs"
    );
    assert_eq!(
        body["billing_requests"]["mandate_request"]["currency"],
        "GBP"
    );
    assert_eq!(
        body["billing_requests"]["subscription_request"]["currency"],
        "GBP"
    );
}

#[test]
fn stripe_gets_icelandic_kronur_in_its_hundredfold_unit_and_they_come_back_whole() {
    // Stripe keeps ISK (and UGX) in two decimals that are always 00; ISO 4217 has none
    let http = Recorder::answering(vec![session_answer()]);
    let req = SessionRequest {
        currency: "ISK",
        amount_cents: 7_990,
        ..local_request("card", "card", false)
    };
    ready(stripe().create_session(&http, &stripe_keys(), &req)).expect("a session");
    let form = http.seen()[0].form();
    assert_eq!(form["line_items[0][price_data][currency]"], "isk");
    assert_eq!(form["line_items[0][price_data][unit_amount]"], "799000");
    let mut s = completed_session();
    s["currency"] = json!("isk");
    s["amount_total"] = json!(799_000);
    let o = stripe_outcome("checkout.session.completed", s).expect("an outcome");
    assert_eq!(o.amount_cents, Some(7_990));
    assert_eq!(o.currency.as_deref(), Some("ISK"));
    // yen are whole yen at Stripe as in ISO 4217
    let http = Recorder::answering(vec![session_answer()]);
    let req = SessionRequest {
        currency: "JPY",
        amount_cents: 1_100,
        ..local_request("card", "card", false)
    };
    ready(stripe().create_session(&http, &stripe_keys(), &req)).expect("a session");
    assert_eq!(
        http.seen()[0].form()["line_items[0][price_data][unit_amount]"],
        "1100"
    );
}

#[test]
fn a_stripe_event_names_the_currency_of_its_amount() {
    let o = stripe_outcome("checkout.session.completed", completed_session()).expect("an outcome");
    assert_eq!(o.currency.as_deref(), Some("EUR"));
    let mut s = completed_session();
    s["currency"] = json!("pln");
    s["amount_total"] = json!(26_199);
    let o = stripe_outcome("checkout.session.completed", s).expect("an outcome");
    assert_eq!(
        (o.amount_cents, o.currency.as_deref()),
        (Some(26_199), Some("PLN"))
    );
}

// ---- which payment a refund names ----

#[test]
fn a_refund_names_the_period_s_own_payment_or_the_checkout_s_only_one() {
    let objects = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let none = Recorder::answering(vec![]);
    let target =
        |a: &dyn ProviderAdapter, keys: &Secrets, period: Option<&str>, objects: &[String]| {
            ready(a.refund_target(&none, keys, period, objects, T))
        };
    // Stripe: a prepaid checkout's PaymentIntent, a PaymentIntent named by the period
    assert_eq!(
        target(
            &stripe(),
            &stripe_keys(),
            None,
            &objects(&["cs_test_1", "pi_1", "ch_1"])
        ),
        Ok(Some("pi_1".into()))
    );
    assert_eq!(
        target(&stripe(), &stripe_keys(), Some("pi_9"), &objects(&["pi_1"])),
        Ok(Some("pi_9".into()))
    );
    assert!(
        target(&stripe(), &stripe_keys(), None, &objects(&["pi_1", "pi_2"])).is_err(),
        "two payments: the operator names one"
    );
    assert_eq!(
        target(&stripe(), &stripe_keys(), None, &objects(&["cs_test_1"])),
        Ok(None)
    );
    // GoCardless: a month's payment, else the prepaid one
    assert_eq!(
        target(
            &gc(),
            &gocardless_keys(),
            Some("PM7"),
            &objects(&["BRQ1", "PM1"])
        ),
        Ok(Some("PM7".into()))
    );
    assert_eq!(
        target(
            &gc(),
            &gocardless_keys(),
            None,
            &objects(&["BRQ1", "MD1", "PM1"])
        ),
        Ok(Some("PM1".into()))
    );
}

#[test]
fn a_renewal_s_invoice_is_read_for_its_payment_intent() {
    let http = Recorder::answering(vec![(
        200,
        json!({"id": "in_1", "object": "invoice", "amount_paid": 599, "currency": "eur", "status": "paid",
               "payments": {"data": [{"payment": {"type": "payment_intent", "payment_intent": "pi_renewal"}}]}}),
    )]);
    let found = ready(stripe().refund_target(&http, &stripe_keys(), Some("in_1"), &[], T));
    assert_eq!(found, Ok(Some("pi_renewal".into())));
    assert!(
        http.seen()[0].url.ends_with("/v1/invoices/in_1"),
        "{}",
        http.seen()[0].url
    );
}

/// TESTREVIEW27 (provider_tests.rs:375): the time is signed. A Stripe signature whose `t=` is
/// moved (to make an old delivery look fresh) while its `v1=` stays is refused, a missing or
/// empty header too.
#[test]
fn a_signature_with_its_time_moved_is_refused() {
    let a = stripe();
    let keys = stripe_keys();
    let body = stripe_event("checkout.session.completed", completed_session());
    let good = stripe::sign("whsec_test_one", T, &body);
    let v1 = good
        .split_once(",v1=")
        .map(|(_, s)| s.to_string())
        .expect("v1");
    let later = T + 3 * 3_600;
    let moved = format!("t={later},v1={v1}");
    let req = |h: String| webhook("/v1/webhook/stripe", ("Stripe-Signature", h), &body);
    assert_eq!(
        a.verify_webhook(&req(moved), &keys, later).err(),
        Some(WebhookError::BadSignature),
        "an old signature under a new time"
    );
    for header in [
        String::new(),
        "t=".into(),
        format!("t={T}"),
        format!("v1={v1}"),
    ] {
        assert!(
            a.verify_webhook(&req(header.clone()), &keys, T).is_err(),
            "{header:?}"
        );
    }
}

/// RF2 (K6): a provider call's failure is sorted by the one outcome type: a refusal or a rate
/// limit did nothing (a compensation may run), no answer or a 5xx may have created the payment or
/// the refund (nothing is undone).
#[test]
fn k6_a_provider_call_is_sorted_by_the_one_outcome_type() {
    use crate::providers::AdapterError;
    use azlin_proto::outcome::Outcome;
    let of = |e: AdapterError| Outcome::<(), AdapterError>::of(Err(e));
    assert!(of(AdapterError::Refused {
        status: 402,
        code: "card_declined".into()
    })
    .may_compensate());
    assert!(of(AdapterError::Unavailable { status: 429 }).may_compensate());
    assert!(of(AdapterError::Unsupported("no refunds")).may_compensate());
    for maybe in [
        AdapterError::Transport("timed out".into()),
        AdapterError::Unavailable { status: 502 },
        AdapterError::Answer("expected value".into()),
    ] {
        let o = of(maybe);
        assert!(matches!(o, Outcome::Unknown(_)), "K6: {o:?}");
    }
}

/// X-DELTA-MONEY6-8: the capability the tax posting asks and the producer it speaks for agree on every payment method
/// type Stripe has: an event of that type carries the instrument's country exactly when the adapter says it can. A
/// type the producer reads a country from and the capability does not name would book that sale on the fallback country
/// (the posting would not wait for it); a type the capability names and the producer never reads would hold the posting
/// for a country that never comes. The adapters that read no country say none.
#[test]
fn x_delta_money6_8_stripe_reports_a_country_exactly_for_the_types_whose_events_carry_one() {
    let a = stripe();
    for t in [
        "card",
        "sepa_debit",
        "ideal",
        "klarna",
        "bancontact",
        "link",
        "us_bank_account",
        "wechat_pay",
        "customer_balance",
        "multibanco",
        "p24",
        "paypal",
        "eps",
        "blik",
        "revolut_pay",
        "twint",
    ] {
        let charge = json!({"id": "ch_1", "object": "charge", "amount": 4990, "currency": "eur",
                            "payment_intent": "pi_3Q1",
                            "payment_method_details": {"type": t, t: {"country": "AT"}}});
        let sent = stripe_outcome("charge.succeeded", charge).is_some_and(|o| o.country.is_some());
        assert_eq!(a.reports_instrument_country(t), sent, "{t}");
    }
    for t in ["card", "sepa_debit", "ideal", "klarna"] {
        assert!(
            !gc().reports_instrument_country(t),
            "GoCardless sends no country: {t}"
        );
    }
}

/// Each program gets the keys that its part needs. One that gets more does not start, so a setting that was copied from
/// another program is found on the first day and not after a theft.
#[test]
fn a_program_that_does_a_part_of_the_payments_has_the_keys_of_that_part_only() {
    let start = |part: Part, secrets: &[(&str, &str)]| {
        let get = |name: &str| match name {
            "PROVIDERS" => Some("stripe:test".to_string()),
            "PROVIDER_STRIPE_PUBLIC" => Some("pk_test_x".to_string()),
            _ => secrets
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| (*v).to_string()),
        };
        let keys = keys_of(part, &get)?;
        Providers::build_part(part, keys, false, "https://pay.example").map(|p| p.list.len())
    };
    let key = ("PROVIDER_STRIPE_SECRET_KEY", "rk_test_x");
    let hook = ("PROVIDER_STRIPE_WEBHOOK_SECRET", "whsec_x");

    for (part, needs, more) in [
        (Part::Whole, vec![key, hook], vec![]),
        (Part::Orders, vec![key], vec![hook]),
        (Part::Offers, vec![], vec![key, hook]),
    ] {
        assert_eq!(start(part, &needs), Ok(1), "{part:?}");
        for i in 0..needs.len() {
            let mut less = needs.clone();
            let (name, _) = less.remove(i);
            let why = start(part, &less).expect_err(name);
            assert_eq!(why, format!("{name} is not set"), "{part:?}");
        }
        for one in more {
            let mut too_much = needs.clone();
            too_much.push(one);
            let why = start(part, &too_much).expect_err(one.0);
            assert!(why.contains(one.0), "{part:?}: {why}");
        }
    }
}

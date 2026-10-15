//! The local stand-ins for the payment providers, driven by the real adapters through the same
//! HTTP seam: Stripe's Checkout Sessions with cards (declines, 3-D Secure), SEPA debits on the
//! compressed timeline (returned, disputed), subscriptions renewed by advancing the clock,
//! refunds and cancellations; GoCardless's Billing Request Flow with its payment timeline and
//! idempotency conflicts. Every webhook they send verifies with the adapter's scheme, and the dev
//! switches drop, repeat and delay them.

use std::sync::{Arc, Mutex};

use azlin_proto::acme::{AcmeHttp, BoxFut, HttpRequest, Reply};
use serde_json::{json, Value};

use crate::providers::fakes::{Delivery, FakeKeys, Fakes, FakesConfig};
use crate::providers::gocardless::GoCardless;
use crate::providers::stripe::Stripe;
use crate::providers::{
    form_encode, Checkout, Mode, OutcomeKind, ProviderAdapter, Reversal, Secrets, SessionRequest,
    Surface, SurfaceKind,
};
use crate::tests::ready;
use crate::Request;

/// 2026-10-05 12:00 UTC.
const T: i64 = 1_791_255_600;
const BASE: &str = "http://127.0.0.1:8784";
const TOKEN: &str = "http://127.0.0.1:8081";
const REF: &str = "pr_fakesfakesfakesfakesfakesf";

fn config() -> FakesConfig {
    FakesConfig {
        base: BASE.into(),
        token_url: TOKEN.into(),
        stripe: FakeKeys {
            secret_key: "sk_test_local".into(),
            webhook_secret: "whsec_local".into(),
            public: "pk_test_local".into(),
        },
        gocardless: FakeKeys {
            secret_key: "sandbox_local".into(),
            webhook_secret: "gc-local".into(),
            public: String::new(),
        },
        step_secs: 2,
    }
}

/// The fakes as the adapters' transport, at the clock the test sets.
#[derive(Clone)]
struct Local {
    fakes: Arc<Mutex<Fakes>>,
    now: Arc<Mutex<i64>>,
}

impl Local {
    fn new() -> Local {
        Local {
            fakes: Arc::new(Mutex::new(Fakes::new(config()))),
            now: Arc::new(Mutex::new(T)),
        }
    }
    fn at(&self, t: i64) {
        *self.now.lock().unwrap() = t;
    }
    fn now(&self) -> i64 {
        *self.now.lock().unwrap()
    }
    /// A browser's or a script's request to the fakes: `(status, location or body)`.
    fn call(&self, method: &str, path: &str, content_type: &str, body: &[u8]) -> (u16, String) {
        self.call_as(method, path, content_type, None, body)
    }
    /// [`Local::call`] with an API key, as the provider's own tools send it.
    fn call_as(&self, method: &str, path: &str, content_type: &str, bearer: Option<&str>, body: &[u8]) -> (u16, String) {
        let mut headers = vec![("content-type".to_string(), content_type.to_string())];
        if let Some(b) = bearer {
            headers.push(("authorization".to_string(), format!("Bearer {b}")));
        }
        let (path, query) = match path.split_once('?') {
            Some((p, q)) => (p.to_string(), Some(q.to_string())),
            None => (path.to_string(), None),
        };
        let now = self.now();
        let r = self.fakes.lock().unwrap().handle(method, &path, query.as_deref(), &headers, body, now);
        let location = r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("location")).map(|(_, v)| v.clone());
        (r.status, location.unwrap_or_else(|| String::from_utf8_lossy(&r.body).into_owned()))
    }
    /// The webhooks due by now.
    fn due(&self) -> Vec<Delivery> {
        let now = self.now();
        self.fakes.lock().unwrap().tick(now)
    }
}

impl AcmeHttp for Local {
    fn send<'a>(&'a self, req: HttpRequest<'a>) -> BoxFut<'a, Result<Reply, String>> {
        let path = req.url.strip_prefix(BASE).unwrap_or(req.url).to_string();
        let (path, query) = match path.split_once('?') {
            Some((p, q)) => (p.to_string(), Some(q.to_string())),
            None => (path, None),
        };
        let mut headers: Vec<(String, String)> = req.headers.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
        if let Some(b) = req.bearer {
            headers.push(("authorization".into(), format!("Bearer {b}")));
        }
        if let Some(t) = req.content_type {
            headers.push(("content-type".into(), t.into()));
        }
        let now = self.now();
        let r = self.fakes.lock().unwrap().handle(req.method, &path, query.as_deref(), &headers, req.body.as_deref().unwrap_or_default(), now);
        Box::pin(async move {
            Ok(Reply {
                status: r.status,
                headers: r.headers,
                body: r.body,
            })
        })
    }
}

fn stripe_keys() -> Secrets {
    Secrets {
        id: "fake-stripe".into(),
        mode: Mode::Test,
        secret_key: "sk_test_local".into(),
        webhook_secrets: vec!["whsec_local".into()],
        public: Some("pk_test_local".into()),
        api_base: Some(format!("{BASE}/stripe")),
        fields_page: None,
        test_clocks: false,
    }
}

fn gc_keys() -> Secrets {
    Secrets {
        id: "fake-gocardless".into(),
        mode: Mode::Test,
        secret_key: "sandbox_local".into(),
        webhook_secrets: vec!["gc-local".into()],
        public: None,
        api_base: Some(format!("{BASE}/gocardless")),
        fields_page: None,
        test_clocks: false,
    }
}

fn stripe() -> Stripe {
    Stripe::new("fake-stripe", &format!("{BASE}/stripe"), &format!("{BASE}/fields/fake-stripe/v1"))
}

fn gc() -> GoCardless {
    GoCardless::new("fake-gocardless", &format!("{BASE}/gocardless"))
}

fn request(method: &'static str, surface: SurfaceKind, recurring: bool) -> SessionRequest<'static> {
    SessionRequest {
        provider_ref: REF,
        method,
        surface,
        amount_cents: 5999,
        currency: "EUR",
        description: "Azlin Storage 1TB, 12 months",
        recurring,
        free_days: if recurring { 30 } else { 0 },
        success_url: "http://127.0.0.1:8081/return/ok",
        cancel_url: "http://127.0.0.1:8081/return/cancel",
        expires_at: T + 3600,
        locale: None,
        now: T,
    }
}

/// Each delivery as the token server receives it, verified and mapped by `adapter`:
/// `(event kind, outcome kind)`.
fn received(adapter: &dyn ProviderAdapter, keys: &Secrets, deliveries: &[Delivery], now: i64) -> Vec<(String, Option<OutcomeKind>)> {
    let mut out = Vec::new();
    for d in deliveries {
        let path = d.url.strip_prefix(TOKEN).unwrap_or(&d.url).to_string();
        assert_eq!(path, format!("/v1/webhook/{}", keys.id), "{}", d.url);
        let req = Request {
            method: "POST".into(),
            path,
            query: None,
            headers: d.headers.clone(),
            body: d.body.clone(),
            client_ip: None,
        };
        let v = adapter.verify_webhook(&req, keys, now).expect("a fake's webhook verifies");
        for ev in v.events {
            out.push((ev.kind.clone(), adapter.map(&ev).map(|o| o.kind)));
        }
    }
    out
}

fn kinds(events: &[(String, Option<OutcomeKind>)]) -> Vec<&str> {
    events.iter().map(|(k, _)| k.as_str()).collect()
}

fn form(pairs: &[(&str, &str)]) -> Vec<u8> {
    form_encode(pairs).into_bytes()
}

#[test]
fn a_card_in_the_fake_stripe_fields_is_declined_then_paid_in_the_same_session() {
    let local = Local::new();
    let s = ready(stripe().create_session(&local, &stripe_keys(), &request("card", SurfaceKind::Fields, false))).expect("a session");
    let Surface::Fields { client_secret, page, publishable_key } = s.surface.clone() else {
        panic!("{:?}", s.surface);
    };
    assert_eq!(page, format!("{BASE}/fields/fake-stripe/v1"));
    assert_eq!(publishable_key, "pk_test_local");
    let (status, html) = local.call("GET", "/fields/fake-stripe/v1", "", b"");
    assert_eq!(status, 200);
    assert!(html.contains("/_bridge/") && html.contains("/stripe/confirm"), "the bridge and the confirm call");
    let confirm = |card: &str| {
        let body = json!({"client_secret": client_secret, "card_number": card}).to_string();
        let (status, answer) = local.call("POST", "/stripe/confirm", "application/json", body.as_bytes());
        assert_eq!(status, 200, "{answer}");
        serde_json::from_str::<Value>(&answer).unwrap()
    };
    let declined = confirm("4000 0000 0000 0002");
    assert_eq!((declined["result"].as_str(), declined["code"].as_str()), (Some("failed"), Some("card_declined")));
    let paid = confirm("4242 4242 4242 4242");
    assert_eq!(paid["result"], "succeeded", "{paid}");
    assert_eq!(paid["last4"], "4242");
    let events = received(&stripe(), &stripe_keys(), &local.due(), T);
    let k = kinds(&events);
    assert!(k.contains(&"payment_intent.payment_failed"), "{k:?}");
    assert!(k.contains(&"payment_intent.succeeded") && k.contains(&"checkout.session.completed"), "{k:?}");
    assert!(events.iter().any(|(_, o)| *o == Some(OutcomeKind::Authorized)));
    let (status, _) = local.call("POST", "/stripe/confirm", "application/json", json!({"client_secret": client_secret, "card_number": "4242424242424242"}).to_string().as_bytes());
    assert_eq!(status, 409, "a completed session takes no second payment");
}

#[test]
fn three_d_secure_asks_on_its_own_page_before_the_card_is_paid() {
    let local = Local::new();
    local.call("POST", "/_dev/switch", "application/json", br#"{"name": "three_ds_next"}"#);
    let s = ready(stripe().create_session(&local, &stripe_keys(), &request("card", SurfaceKind::Page, false))).expect("a session");
    let Surface::Page { url } = s.surface.clone() else { panic!("{:?}", s.surface) };
    let path = url.strip_prefix(BASE).expect("on the fake").to_string();
    let (status, page) = local.call("GET", &path, "", b"");
    assert_eq!(status, 200);
    assert!(page.contains("card_number"), "{page}");
    let (status, location) = local.call("POST", &path, "application/x-www-form-urlencoded", &form(&[("card_number", "4242424242424242")]));
    assert_eq!(status, 303, "{location}");
    assert!(location.contains("/stripe/3ds/"), "{location}");
    assert!(local.due().is_empty(), "nothing paid before the challenge");
    let challenge = location.strip_prefix(BASE).unwrap_or(&location).to_string();
    let (status, back) = local.call("POST", &challenge, "application/x-www-form-urlencoded", &form(&[("action", "complete")]));
    assert_eq!((status, back.as_str()), (303, "http://127.0.0.1:8081/return/ok"));
    let k = received(&stripe(), &stripe_keys(), &local.due(), T);
    assert!(kinds(&k).contains(&"checkout.session.completed"), "{k:?}");
}

#[test]
fn a_sepa_debit_settles_on_the_compressed_timeline_and_a_returned_one_fails() {
    let local = Local::new();
    let pay = |iban: &str| {
        let s = ready(stripe().create_session(&local, &stripe_keys(), &request("sepa_debit", SurfaceKind::Browser, false))).expect("a session");
        let Surface::Browser { url } = s.surface.clone() else { panic!("{:?}", s.surface) };
        let path = url.strip_prefix(BASE).unwrap().to_string();
        let (status, _) = local.call("POST", &path, "application/x-www-form-urlencoded", &form(&[("iban", iban)]));
        assert_eq!(status, 303);
    };
    pay("DE89 3704 0044 0532 0130 00");
    let first = received(&stripe(), &stripe_keys(), &local.due(), T);
    assert!(kinds(&first).contains(&"payment_intent.processing"), "{first:?}");
    assert!(first.iter().any(|(_, o)| *o == Some(OutcomeKind::Authorized)), "approved in good faith");
    assert!(!kinds(&first).contains(&"payment_intent.succeeded"), "not settled yet");
    local.at(T + 10);
    let later = received(&stripe(), &stripe_keys(), &local.due(), T + 10);
    assert!(kinds(&later).contains(&"payment_intent.succeeded"), "{later:?}");
    assert!(kinds(&later).contains(&"checkout.session.async_payment_succeeded"));
    // the bank returns the next debit
    local.at(T + 20);
    local.call("POST", "/_dev/switch", "application/json", br#"{"name": "return_next_debit"}"#);
    pay("DE89 3704 0044 0532 0130 00");
    local.at(T + 40);
    let returned = received(&stripe(), &stripe_keys(), &local.due(), T + 40);
    assert!(returned.iter().any(|(_, o)| matches!(o, Some(OutcomeKind::Failed { .. }))), "{returned:?}");
    // Stripe's disputed test IBAN: paid, then charged back
    local.at(T + 60);
    pay("DE35 3704 0044 0532 0130 02");
    local.at(T + 90);
    let disputed = received(&stripe(), &stripe_keys(), &local.due(), T + 90);
    assert!(disputed.iter().any(|(_, o)| *o == Some(OutcomeKind::Reversal(Reversal::Chargeback))), "{disputed:?}");
}

#[test]
fn a_fake_stripe_subscription_renews_when_its_time_advances_and_ends_when_cancelled() {
    let local = Local::new();
    let s = ready(stripe().create_session(&local, &stripe_keys(), &request("card", SurfaceKind::Page, true))).expect("a session");
    let Surface::Page { url } = s.surface.clone() else { panic!() };
    let path = url.strip_prefix(BASE).unwrap().to_string();
    local.call("POST", &path, "application/x-www-form-urlencoded", &form(&[("card_number", "4242424242424242")]));
    let start = received(&stripe(), &stripe_keys(), &local.due(), T);
    assert!(start.iter().any(|(_, o)| *o == Some(OutcomeKind::Authorized)), "{start:?}");
    assert!(!start.iter().any(|(_, o)| matches!(o, Some(OutcomeKind::Paid { period: Some(_) }))), "the free month pays nothing");
    let (status, _) = local.call("POST", "/_dev/advance", "application/json", br#"{"provider": "fake-stripe", "months": 2}"#);
    assert_eq!(status, 200);
    let renewed = received(&stripe(), &stripe_keys(), &local.due(), T);
    let periods = renewed.iter().filter(|(_, o)| matches!(o, Some(OutcomeKind::Paid { period: Some(_) }))).count();
    assert_eq!(periods, 2, "two months paid: {renewed:?}");
    let session: Value = {
        let (_, body) = local.call("GET", "/_dev/state", "", b"");
        serde_json::from_str(&body).unwrap()
    };
    let sub = session["stripe"]["subscriptions"][0]["id"].as_str().expect("a subscription").to_string();
    let c = Checkout {
        provider_ref: REF.into(),
        session_id: Some(s.session_id.clone()),
        mandate_ref: Some(sub),
        objects: vec![],
        recurring: true,
    };
    ready(stripe().cancel_recurring(&local, &stripe_keys(), &c)).expect("cancelled");
    let ended = received(&stripe(), &stripe_keys(), &local.due(), T);
    assert!(ended.iter().any(|(_, o)| *o == Some(OutcomeKind::RecurringCancelled)), "{ended:?}");
}

#[test]
fn a_fake_stripe_refund_is_a_refund_event_with_its_amount() {
    let local = Local::new();
    let s = ready(stripe().create_session(&local, &stripe_keys(), &request("card", SurfaceKind::Page, false))).expect("a session");
    let Surface::Page { url } = s.surface.clone() else { panic!() };
    local.call("POST", url.strip_prefix(BASE).unwrap(), "application/x-www-form-urlencoded", &form(&[("card_number", "4242424242424242")]));
    local.due();
    let pi = ready(stripe().fetch(&local, &stripe_keys(), &s.session_id)).expect("the session read back");
    let pi = pi.payment.expect("its PaymentIntent");
    let c = Checkout {
        provider_ref: REF.into(),
        ..Checkout::default()
    };
    ready(stripe().refund(&local, &stripe_keys(), &c, &pi, 1000)).expect("refunded");
    let r = received(&stripe(), &stripe_keys(), &local.due(), T);
    let refund = r.iter().find(|(k, _)| k == "refund.created").expect("refund.created");
    assert_eq!(refund.1, Some(OutcomeKind::Reversal(Reversal::Refund)));
    // the adapter's retry of the same refund is the same refund
    ready(stripe().refund(&local, &stripe_keys(), &c, &pi, 1000)).expect("the same refund");
    assert!(local.due().is_empty(), "no second refund");
}

#[test]
fn the_fake_stripe_wants_its_key_and_keeps_an_idempotency_key_to_its_parameters() {
    let local = Local::new();
    let wrong = Secrets {
        secret_key: "sk_test_other".into(),
        ..stripe_keys()
    };
    let err = ready(stripe().create_session(&local, &wrong, &request("card", SurfaceKind::Page, false))).expect_err("refused");
    assert!(err.to_string().contains("401"), "{err}");
    let a = ready(stripe().create_session(&local, &stripe_keys(), &request("card", SurfaceKind::Page, false))).expect("made");
    let b = ready(stripe().create_session(&local, &stripe_keys(), &request("card", SurfaceKind::Page, false))).expect("the same");
    assert_eq!(a.session_id, b.session_id, "a retried POST makes no second session");
    let other = SessionRequest {
        amount_cents: 1,
        ..request("card", SurfaceKind::Page, false)
    };
    let err = ready(stripe().create_session(&local, &stripe_keys(), &other)).expect_err("another body under one key");
    assert!(err.to_string().contains("idempotency"), "{err}");
}

#[test]
fn the_fake_gocardless_flow_mandates_and_debits_on_the_timeline() {
    let local = Local::new();
    let s = ready(gc().create_session(&local, &gc_keys(), &request("sepa_debit", SurfaceKind::Page, false))).expect("a session");
    assert!(s.session_id.starts_with("BRQ"), "{}", s.session_id);
    let Surface::Page { url } = s.surface.clone() else { panic!() };
    let path = url.strip_prefix(BASE).expect("on the fake").to_string();
    let (status, page) = local.call("GET", &path, "", b"");
    assert!(status == 200 && page.contains("iban"), "{page}");
    let (status, back) = local.call("POST", &path, "application/x-www-form-urlencoded", &form(&[("iban", "DE89370400440532013000")]));
    assert_eq!((status, back.as_str()), (303, "http://127.0.0.1:8081/return/ok"));
    let first = received(&gc(), &gc_keys(), &local.due(), T);
    assert!(first.iter().any(|(_, o)| *o == Some(OutcomeKind::Authorized)), "{first:?}");
    assert!(kinds(&first).contains(&"payments.created"), "{first:?}");
    local.at(T + 30);
    let later = received(&gc(), &gc_keys(), &local.due(), T + 30);
    assert!(later.iter().any(|(_, o)| matches!(o, Some(OutcomeKind::Paid { period: Some(_) }))), "{later:?}");
    assert!(kinds(&later).contains(&"payments.paid_out"), "{later:?}");
    // the sandbox's scenario simulator charges the payment back
    let state: Value = serde_json::from_str(&local.call("GET", "/_dev/state", "", b"").1).unwrap();
    let pm = state["gocardless"]["payments"][0]["id"].as_str().expect("a payment").to_string();
    let run = json!({"data": {"links": {"resource": pm}}}).to_string();
    let simulator = "/gocardless/scenario_simulators/payment_charged_back/actions/run";
    let (status, _) = local.call_as("POST", simulator, "application/json", Some("sandbox_local"), run.as_bytes());
    assert_eq!(status, 200);
    let back = received(&gc(), &gc_keys(), &local.due(), T + 30);
    assert!(back.iter().any(|(_, o)| *o == Some(OutcomeKind::Reversal(Reversal::Chargeback))), "{back:?}");
}

#[test]
fn a_repeated_gocardless_create_gets_the_conflict_and_the_adapter_reads_the_first() {
    let local = Local::new();
    let a = ready(gc().create_session(&local, &gc_keys(), &request("sepa_debit", SurfaceKind::Page, false))).expect("made");
    let b = ready(gc().create_session(&local, &gc_keys(), &request("sepa_debit", SurfaceKind::Browser, false))).expect("read back");
    assert_eq!(a.session_id, b.session_id);
}

#[test]
fn a_returned_gocardless_debit_fails_and_a_recurring_plan_debits_each_month() {
    let local = Local::new();
    local.call("POST", "/_dev/switch", "application/json", br#"{"name": "return_next_debit"}"#);
    let s = ready(gc().create_session(&local, &gc_keys(), &request("sepa_debit", SurfaceKind::Page, false))).expect("a session");
    let Surface::Page { url } = s.surface.clone() else { panic!() };
    local.call("POST", url.strip_prefix(BASE).unwrap(), "application/x-www-form-urlencoded", &form(&[("iban", "DE89370400440532013000")]));
    local.at(T + 30);
    let events = received(&gc(), &gc_keys(), &local.due(), T + 30);
    assert!(events.iter().any(|(_, o)| matches!(o, Some(OutcomeKind::Failed { .. }))), "{events:?}");
    // a monthly plan: no debit in the free month, one per month after it
    let r = SessionRequest {
        provider_ref: "pr_recurringrecurringrecurr",
        ..request("sepa_debit", SurfaceKind::Page, true)
    };
    let s = ready(gc().create_session(&local, &gc_keys(), &r)).expect("a session");
    let Surface::Page { url } = s.surface.clone() else { panic!() };
    local.call("POST", url.strip_prefix(BASE).unwrap(), "application/x-www-form-urlencoded", &form(&[("iban", "DE89370400440532013000")]));
    local.at(T + 60);
    let free = received(&gc(), &gc_keys(), &local.due(), T + 60);
    assert!(!kinds(&free).contains(&"payments.created"), "{free:?}");
    local.call("POST", "/_dev/advance", "application/json", br#"{"provider": "fake-gocardless", "months": 1}"#);
    local.at(T + 90);
    let month = received(&gc(), &gc_keys(), &local.due(), T + 90);
    assert!(month.iter().any(|(_, o)| matches!(o, Some(OutcomeKind::Paid { period: Some(_) }))), "{month:?}");
}

#[test]
fn the_dev_switches_drop_repeat_and_delay_webhooks() {
    let local = Local::new();
    let pay = || {
        let s = ready(stripe().create_session(&local, &stripe_keys(), &SessionRequest {
            provider_ref: "pr_switchesswitchesswitchess",
            ..request("card", SurfaceKind::Page, false)
        }));
        s.expect("a session")
    };
    local.call("POST", "/_dev/switch", "application/json", br#"{"name": "drop_next_webhook"}"#);
    let s = pay();
    let Surface::Page { url } = s.surface.clone() else { panic!() };
    local.call("POST", url.strip_prefix(BASE).unwrap(), "application/x-www-form-urlencoded", &form(&[("card_number", "4242424242424242")]));
    let delivered = local.due();
    let state: Value = serde_json::from_str(&local.call("GET", "/_dev/state", "", b"").1).unwrap();
    assert_eq!(state["webhooks"]["dropped"], 1, "{state}");
    let left = received(&stripe(), &stripe_keys(), &delivered, T);
    assert!(kinds(&left).contains(&"checkout.session.completed"), "only the first one is lost: {left:?}");
    local.call("POST", "/_dev/switch", "application/json", br#"{"name": "duplicate_next_webhook"}"#);
    local.call("POST", "/_dev/delay", "application/json", br#"{"secs": 30}"#);
    let s = ready(stripe().create_session(&local, &stripe_keys(), &SessionRequest {
        provider_ref: "pr_secondsecondsecondsecond",
        ..request("card", SurfaceKind::Page, false)
    }))
    .expect("a session");
    let Surface::Page { url } = s.surface.clone() else { panic!() };
    local.call("POST", url.strip_prefix(BASE).unwrap(), "application/x-www-form-urlencoded", &form(&[("card_number", "4242424242424242")]));
    assert!(local.due().is_empty(), "delayed");
    local.at(T + 31);
    let late = local.due();
    let ids: Vec<String> = late
        .iter()
        .filter_map(|d| serde_json::from_slice::<Value>(&d.body).ok())
        .filter_map(|v| v["id"].as_str().map(String::from))
        .collect();
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(ids.len(), unique.len() + 1, "one event sent twice: {ids:?}");
}

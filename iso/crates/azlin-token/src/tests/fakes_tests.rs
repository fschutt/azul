//! The adapters against the payment sandbox (`azul-pay-sandbox`, in process, through the same
//! HTTP seam the hosts implement): Stripe's Checkout Sessions with cards (declines, 3-D Secure),
//! SEPA debits on the compressed timeline (returned, disputed), subscriptions renewed by
//! advancing the plans and ended when cancelled, refunds and the API key and idempotency checks;
//! GoCardless's Billing Request Flow with its debit timeline, the scenario simulator's
//! chargeback, the idempotency conflict, a returned debit and a monthly plan debited after its
//! free month. Every webhook the sandbox sends verifies with the adapter's scheme and maps to
//! what the payment side records.

use std::sync::{Arc, Mutex};

use azlin_proto::acme::{AcmeHttp, BoxFut, HttpRequest, Reply};
use azul_pay_sandbox::{Config, Core, Delivery, Request as SandboxRequest};
use serde_json::{json, Value};

use crate::providers::dlocal::DLocal;
use crate::providers::ebanx::Ebanx;
use crate::providers::gocardless::GoCardless;
use crate::providers::stripe::Stripe;
use crate::providers::{
    form_encode, Checkout, Mode, OutcomeKind, Payer, ProviderAdapter, Reversal, Secrets, Session,
    SessionRequest, Surface, SurfaceKind, WebhookError,
};
use crate::tests::ready;
use crate::Request;

/// 2026-10-05 12:00 UTC.
const T: i64 = 1_791_255_600;
const BASE: &str = "http://127.0.0.1:8784";
const TOKEN: &str = "http://127.0.0.1:8081";
const REF: &str = "pr_fakesfakesfakesfakesfakesf";

/// The sandbox as the adapters' transport, at the clock the test sets.
#[derive(Clone)]
struct Local {
    core: Arc<Mutex<Core>>,
    now: Arc<Mutex<i64>>,
}

impl Local {
    fn new() -> Local {
        let core = Core::new(&Config::default(), BASE).expect("the sandbox");
        Local {
            core: Arc::new(Mutex::new(core)),
            now: Arc::new(Mutex::new(T)),
        }
    }
    fn at(&self, t: i64) {
        *self.now.lock().unwrap() = t;
    }
    fn now(&self) -> i64 {
        *self.now.lock().unwrap()
    }
    fn handle(
        &self,
        method: &str,
        path_and_query: &str,
        mut headers: Vec<(String, String)>,
        body: &[u8],
    ) -> azul_pay_sandbox::Response {
        headers.push(("Host".into(), "127.0.0.1:8784".into()));
        let (path, query) = match path_and_query.split_once('?') {
            Some((p, q)) => (p.to_string(), Some(q.to_string())),
            None => (path_and_query.to_string(), None),
        };
        let now = self.now();
        let req = SandboxRequest {
            method,
            path: &path,
            query: query.as_deref(),
            headers: &headers,
            body,
        };
        self.core.lock().unwrap().handle(&req, now)
    }
    /// A browser's request: `(status, location or body)`.
    fn call(&self, method: &str, path: &str, content_type: &str, body: &[u8]) -> (u16, String) {
        let r = self.handle(
            method,
            path,
            vec![("Content-Type".into(), content_type.into())],
            body,
        );
        let text = r
            .header("location")
            .map(String::from)
            .unwrap_or_else(|| String::from_utf8_lossy(&r.body).into_owned());
        (r.status, text)
    }
    /// Posts a page's form.
    fn submit(&self, url: &str, fields: &[(&str, &str)]) -> (u16, String) {
        let path = url.strip_prefix(BASE).unwrap_or(url);
        self.call(
            "POST",
            path,
            "application/x-www-form-urlencoded",
            form_encode(fields).as_bytes(),
        )
    }
    /// A dev switch.
    fn switch(&self, name: &str) {
        let body = json!({ "name": name }).to_string();
        let (status, _) = self.call("POST", "/_dev/switch", "application/json", body.as_bytes());
        assert_eq!(status, 200, "{name}");
    }
    fn state(&self) -> Value {
        self.core.lock().unwrap().state()
    }
    /// The webhooks due by now.
    fn due(&self) -> Vec<Delivery> {
        let now = self.now();
        self.core.lock().unwrap().tick(now)
    }
}

impl AcmeHttp for Local {
    fn send<'a>(&'a self, req: HttpRequest<'a>) -> BoxFut<'a, Result<Reply, String>> {
        let path = req.url.strip_prefix(BASE).unwrap_or(req.url).to_string();
        let mut headers: Vec<(String, String)> = req
            .headers
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        if let Some(b) = req.bearer {
            headers.push(("Authorization".into(), format!("Bearer {b}")));
        }
        if let Some(t) = req.content_type {
            headers.push(("Content-Type".into(), t.into()));
        }
        let r = self.handle(
            req.method,
            &path,
            headers,
            req.body.as_deref().unwrap_or_default(),
        );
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
    let k = azul_pay_sandbox::Keys::stripe_default();
    Secrets {
        id: "fake-stripe".into(),
        mode: Mode::Test,
        secret_key: k.secret_key.into(),
        webhook_secrets: vec![k.webhook_secret.into()],
        public: Some(k.publishable_key),
        api_base: Some(format!("{BASE}/stripe")),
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

fn gc_keys() -> Secrets {
    let k = azul_pay_sandbox::Keys::gocardless_default();
    Secrets {
        id: "fake-gocardless".into(),
        mode: Mode::Test,
        secret_key: k.secret_key.into(),
        webhook_secrets: vec![k.webhook_secret.into()],
        public: None,
        api_base: Some(format!("{BASE}/gocardless")),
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
        "fake-stripe",
        &format!("{BASE}/stripe"),
        Some(&format!("{BASE}/fields/fake-stripe/v1")),
    )
}

fn gc() -> GoCardless {
    GoCardless::new("fake-gocardless", &format!("{BASE}/gocardless"))
}

fn request(method: &'static str, surface: SurfaceKind, recurring: bool) -> SessionRequest<'static> {
    SessionRequest {
        provider_ref: REF,
        key: None,
        method,
        provider_type: method,
        convert: false,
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
        country: "DE",
        payer: None,
        now: T,
    }
}

/// Each delivery as the token server receives it, verified and mapped by `adapter`:
/// `(event kind, outcome kind)`.
fn received(
    adapter: &dyn ProviderAdapter,
    keys: &Secrets,
    deliveries: &[Delivery],
    now: i64,
) -> Vec<(String, Option<OutcomeKind>)> {
    let mut out = Vec::new();
    for d in deliveries.iter().filter(|d| d.provider == keys.id) {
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
        let v = adapter
            .verify_webhook(&req, keys, now)
            .expect("a sandbox webhook verifies");
        for ev in v.events {
            out.push((ev.kind.clone(), adapter.map(&ev).map(|o| o.kind)));
        }
    }
    out
}

fn kinds(events: &[(String, Option<OutcomeKind>)]) -> Vec<&str> {
    events.iter().map(|(k, _)| k.as_str()).collect()
}

const CARD: [(&str, &str); 3] = [("exp", "12 / 34"), ("cvc", "123"), ("country", "DE")];

fn card(number: &str) -> Vec<(&str, &str)> {
    let mut f = vec![("card_number", number)];
    f.extend(CARD);
    f
}

fn hosted(s: &Session) -> String {
    match &s.surface {
        Surface::Page { url } | Surface::Browser { url } => url.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_card_in_the_sandbox_fields_is_declined_then_paid_in_the_same_session() {
    let local = Local::new();
    let s = ready(stripe().create_session(
        &local,
        &stripe_keys(),
        &request("card", SurfaceKind::Fields, false),
    ))
    .expect("a session");
    let Surface::Fields {
        client_secret,
        page,
        publishable_key,
    } = s.surface.clone()
    else {
        panic!("{:?}", s.surface);
    };
    assert_eq!(page, format!("{BASE}/fields/fake-stripe/v1"));
    assert_eq!(publishable_key, "pk_test_sandbox");
    let (status, html) = local.call("GET", "/fields/fake-stripe/v1", "", b"");
    assert_eq!(status, 200);
    assert!(
        html.contains("/_bridge/") && html.contains("/stripe/confirm"),
        "the bridge and the confirm call"
    );
    let confirm = |number: &str| {
        let body = json!({"client_secret": client_secret.expose(), "card_number": number, "exp": "1234", "cvc": "123"}).to_string();
        let (status, answer) = local.call(
            "POST",
            "/stripe/confirm",
            "application/json",
            body.as_bytes(),
        );
        assert_eq!(status, 200, "{answer}");
        serde_json::from_str::<Value>(&answer).unwrap()
    };
    let declined = confirm("4000 0000 0000 0002");
    assert_eq!(
        (declined["result"].as_str(), declined["code"].as_str()),
        (Some("failed"), Some("card_declined"))
    );
    let paid = confirm("4242 4242 4242 4242");
    assert_eq!(paid["result"], "succeeded", "{paid}");
    let events = received(&stripe(), &stripe_keys(), &local.due(), T);
    let k = kinds(&events);
    assert!(k.contains(&"payment_intent.payment_failed"), "{k:?}");
    assert!(
        k.contains(&"payment_intent.succeeded") && k.contains(&"checkout.session.completed"),
        "{k:?}"
    );
    assert!(events
        .iter()
        .any(|(_, o)| *o == Some(OutcomeKind::Authorized)));
}

#[test]
fn three_d_secure_asks_on_its_own_page_before_the_card_is_paid() {
    let local = Local::new();
    local.switch("three_ds_next");
    let s = ready(stripe().create_session(
        &local,
        &stripe_keys(),
        &request("card", SurfaceKind::Page, false),
    ))
    .expect("a session");
    let url = hosted(&s);
    let (status, page) = local.call(
        "GET",
        url.strip_prefix(BASE).expect("on the sandbox"),
        "",
        b"",
    );
    assert_eq!(status, 200);
    assert!(page.contains("card_number"), "{page}");
    let (status, location) = local.submit(&url, &card("4242424242424242"));
    assert_eq!(status, 303, "{location}");
    assert!(location.contains("/stripe/3ds/"), "{location}");
    assert!(local.due().is_empty(), "nothing paid before the challenge");
    let (status, back) = local.submit(&location, &[("action", "complete")]);
    assert_eq!(
        (status, back.as_str()),
        (303, "http://127.0.0.1:8081/return/ok")
    );
    let k = received(&stripe(), &stripe_keys(), &local.due(), T);
    assert!(kinds(&k).contains(&"checkout.session.completed"), "{k:?}");
}

#[test]
fn a_sepa_debit_settles_on_the_compressed_timeline_and_a_returned_one_fails() {
    let local = Local::new();
    let pay = |iban: &str, key: &'static str| {
        let r = SessionRequest {
            provider_ref: key,
            key: None,
            ..request("sepa_debit", SurfaceKind::Browser, false)
        };
        let s = ready(stripe().create_session(&local, &stripe_keys(), &r)).expect("a session");
        let (status, _) = local.submit(&hosted(&s), &[("iban", iban)]);
        assert_eq!(status, 303, "{iban}");
    };
    pay(
        "DE89 3704 0044 0532 0130 00",
        "pr_sepaonesepaonesepaonesepao",
    );
    let first = received(&stripe(), &stripe_keys(), &local.due(), T);
    assert!(
        kinds(&first).contains(&"payment_intent.processing"),
        "{first:?}"
    );
    // pending: the token server approves a submitted debit in good faith (its method is a debit)
    assert!(
        first.iter().any(|(_, o)| *o == Some(OutcomeKind::Pending)),
        "{first:?}"
    );
    assert!(
        !kinds(&first).contains(&"payment_intent.succeeded"),
        "not settled yet"
    );
    local.at(T + 10);
    let later = received(&stripe(), &stripe_keys(), &local.due(), T + 10);
    assert!(
        kinds(&later).contains(&"payment_intent.succeeded"),
        "{later:?}"
    );
    assert!(kinds(&later).contains(&"checkout.session.async_payment_succeeded"));
    local.at(T + 20);
    local.switch("return_next_debit");
    pay(
        "DE89 3704 0044 0532 0130 00",
        "pr_sepatwosepatwosepatwosepat",
    );
    local.at(T + 40);
    let returned = received(&stripe(), &stripe_keys(), &local.due(), T + 40);
    assert!(
        returned
            .iter()
            .any(|(_, o)| matches!(o, Some(OutcomeKind::Failed { .. }))),
        "{returned:?}"
    );
    local.at(T + 60);
    pay("AT59 1904 3002 3547 3203", "pr_sepathreesepathreesepathre");
    local.at(T + 90);
    let disputed = received(&stripe(), &stripe_keys(), &local.due(), T + 90);
    assert!(
        disputed
            .iter()
            .any(|(_, o)| *o == Some(OutcomeKind::Reversal(Reversal::Chargeback))),
        "{disputed:?}"
    );
}

#[test]
fn a_sandbox_subscription_renews_when_advanced_and_ends_when_cancelled() {
    let local = Local::new();
    let s = ready(stripe().create_session(
        &local,
        &stripe_keys(),
        &request("card", SurfaceKind::Page, true),
    ))
    .expect("a session");
    local.submit(&hosted(&s), &card("4242424242424242"));
    let start = received(&stripe(), &stripe_keys(), &local.due(), T);
    assert!(
        start
            .iter()
            .any(|(_, o)| *o == Some(OutcomeKind::Authorized)),
        "{start:?}"
    );
    assert!(
        !start
            .iter()
            .any(|(_, o)| matches!(o, Some(OutcomeKind::Paid { period: Some(_) }))),
        "the free month pays nothing"
    );
    let (status, _) = local.call(
        "POST",
        "/_dev/advance",
        "application/json",
        br#"{"provider": "fake-stripe", "months": 2}"#,
    );
    assert_eq!(status, 200);
    let renewed = received(&stripe(), &stripe_keys(), &local.due(), T);
    let periods = renewed
        .iter()
        .filter(|(_, o)| matches!(o, Some(OutcomeKind::Paid { period: Some(_) })))
        .count();
    assert_eq!(periods, 2, "two months paid: {renewed:?}");
    let sub = local.state()["stripe"]["subscriptions"][0]["id"]
        .as_str()
        .expect("a subscription")
        .to_string();
    let c = Checkout {
        provider_ref: REF.into(),
        currency: "EUR".into(),
        session_id: Some(s.session_id.clone()),
        mandate_ref: Some(sub),
        objects: vec![],
        recurring: true,
    };
    ready(stripe().cancel_recurring(&local, &stripe_keys(), &c, T)).expect("cancelled");
    let ended = received(&stripe(), &stripe_keys(), &local.due(), T);
    assert!(
        ended
            .iter()
            .any(|(_, o)| *o == Some(OutcomeKind::RecurringCancelled)),
        "{ended:?}"
    );
}

#[test]
fn a_sandbox_refund_is_a_refund_event_and_its_retry_refunds_nothing_more() {
    let local = Local::new();
    let s = ready(stripe().create_session(
        &local,
        &stripe_keys(),
        &request("card", SurfaceKind::Page, false),
    ))
    .expect("a session");
    local.submit(&hosted(&s), &card("4242424242424242"));
    local.due();
    let read = ready(stripe().fetch(&local, &stripe_keys(), &s.session_id, T))
        .expect("the session read back");
    let pi = read.payment.expect("its PaymentIntent");
    let c = Checkout {
        provider_ref: REF.into(),
        ..Checkout::default()
    };
    ready(stripe().refund(&local, &stripe_keys(), &c, &pi, 1000, T)).expect("refunded");
    let r = received(&stripe(), &stripe_keys(), &local.due(), T);
    let refund = r
        .iter()
        .find(|(k, _)| k == "refund.created")
        .expect("refund.created");
    assert_eq!(refund.1, Some(OutcomeKind::Reversal(Reversal::Refund)));
    ready(stripe().refund(&local, &stripe_keys(), &c, &pi, 1000, T)).expect("the same refund");
    assert!(local.due().is_empty(), "no second refund");
}

#[test]
fn the_sandbox_wants_its_key_and_keeps_an_idempotency_key_to_its_parameters() {
    let local = Local::new();
    let wrong = Secrets {
        secret_key: "sk_test_other".into(),
        ..stripe_keys()
    };
    let err =
        ready(stripe().create_session(&local, &wrong, &request("card", SurfaceKind::Page, false)))
            .expect_err("refused");
    assert!(err.to_string().contains("401"), "{err}");
    let a = ready(stripe().create_session(
        &local,
        &stripe_keys(),
        &request("card", SurfaceKind::Page, false),
    ))
    .expect("made");
    let b = ready(stripe().create_session(
        &local,
        &stripe_keys(),
        &request("card", SurfaceKind::Page, false),
    ))
    .expect("the same");
    assert_eq!(
        a.session_id, b.session_id,
        "a retried POST makes no second session"
    );
    let other = SessionRequest {
        amount_cents: 1,
        ..request("card", SurfaceKind::Page, false)
    };
    let err = ready(stripe().create_session(&local, &stripe_keys(), &other))
        .expect_err("another body under one key");
    assert!(err.to_string().contains("idempotency"), "{err}");
}

/// Goes through a GoCardless-shaped flow with `iban`: the details, the mandate, the bank.
fn through_flow(local: &Local, url: &str, iban: &str) {
    let (status, mandate) = local.submit(url, &[("holder", "Test Holder"), ("iban", iban)]);
    assert_eq!(status, 200, "{mandate}");
    assert!(mandate.contains("mandate"), "{mandate}");
    let (status, bank) = local.submit(&format!("{url}/mandate"), &[]);
    assert!(status == 200 && bank.contains("Confirm"), "{bank}");
    let (status, back) = local.submit(&format!("{url}/bank"), &[("decision", "confirm")]);
    assert_eq!(
        (status, back.as_str()),
        (303, "http://127.0.0.1:8081/return/ok")
    );
}

#[test]
fn the_sandbox_gocardless_flow_mandates_and_debits_on_the_timeline() {
    let local = Local::new();
    let s = ready(gc().create_session(&local, &gc_keys(), &gc_request(SurfaceKind::Page, false)))
        .expect("a session");
    assert!(s.session_id.starts_with("BRQ"), "{}", s.session_id);
    let url = hosted(&s);
    let (status, page) = local.call(
        "GET",
        url.strip_prefix(BASE).expect("on the sandbox"),
        "",
        b"",
    );
    assert!(status == 200 && page.contains("iban"), "{page}");
    through_flow(&local, &url, "DE89370400440532013000");
    let first = received(&gc(), &gc_keys(), &local.due(), T);
    assert!(
        first
            .iter()
            .any(|(_, o)| *o == Some(OutcomeKind::Authorized)),
        "{first:?}"
    );
    assert!(kinds(&first).contains(&"payments.created"), "{first:?}");
    local.at(T + 30);
    let later = received(&gc(), &gc_keys(), &local.due(), T + 30);
    assert!(
        later
            .iter()
            .any(|(_, o)| matches!(o, Some(OutcomeKind::Paid { period: Some(_) }))),
        "{later:?}"
    );
    assert!(kinds(&later).contains(&"payments.paid_out"), "{later:?}");
    // the sandbox's scenario simulator charges the payment back
    let pm = local.state()["gocardless"]["payments"][0]["id"]
        .as_str()
        .expect("a payment")
        .to_string();
    let run = json!({"data": {"links": {"resource": pm}}}).to_string();
    let headers = vec![
        (
            "Authorization".to_string(),
            format!("Bearer {}", gc_keys().secret_key.expose()),
        ),
        ("GoCardless-Version".to_string(), "2015-07-06".to_string()),
        ("Content-Type".to_string(), "application/json".to_string()),
    ];
    let r = local.handle(
        "POST",
        "/gocardless/scenario_simulators/payment_charged_back/actions/run",
        headers,
        run.as_bytes(),
    );
    assert_eq!(r.status, 200);
    let back = received(&gc(), &gc_keys(), &local.due(), T + 30);
    assert!(
        back.iter()
            .any(|(_, o)| *o == Some(OutcomeKind::Reversal(Reversal::Chargeback))),
        "{back:?}"
    );
}

#[test]
fn a_repeated_gocardless_create_gets_the_conflict_and_the_adapter_reads_the_first() {
    let local = Local::new();
    let a = ready(gc().create_session(&local, &gc_keys(), &gc_request(SurfaceKind::Page, false)))
        .expect("made");
    let b =
        ready(gc().create_session(&local, &gc_keys(), &gc_request(SurfaceKind::Browser, false)))
            .expect("read back");
    assert_eq!(a.session_id, b.session_id);
}

#[test]
fn a_returned_gocardless_debit_fails_and_a_recurring_plan_debits_each_month() {
    let local = Local::new();
    local.switch("return_next_debit");
    let s = ready(gc().create_session(&local, &gc_keys(), &gc_request(SurfaceKind::Page, false)))
        .expect("a session");
    through_flow(&local, &hosted(&s), "DE89370400440532013000");
    local.at(T + 30);
    let events = received(&gc(), &gc_keys(), &local.due(), T + 30);
    assert!(
        events
            .iter()
            .any(|(_, o)| matches!(o, Some(OutcomeKind::Failed { .. }))),
        "{events:?}"
    );
    let r = SessionRequest {
        provider_ref: "pr_recurringrecurringrecurr",
        key: None,
        ..gc_request(SurfaceKind::Page, true)
    };
    let s = ready(gc().create_session(&local, &gc_keys(), &r)).expect("a session");
    through_flow(&local, &hosted(&s), "DE89370400440532013000");
    local.at(T + 60);
    let free = received(&gc(), &gc_keys(), &local.due(), T + 60);
    assert!(!kinds(&free).contains(&"payments.created"), "{free:?}");
    local.call(
        "POST",
        "/_dev/advance",
        "application/json",
        br#"{"provider": "fake-gocardless", "months": 1}"#,
    );
    local.at(T + 90);
    let month = received(&gc(), &gc_keys(), &local.due(), T + 90);
    assert!(
        month
            .iter()
            .any(|(_, o)| matches!(o, Some(OutcomeKind::Paid { period: Some(_) }))),
        "{month:?}"
    );
}

#[test]
fn the_dev_switches_drop_repeat_and_delay_webhooks() {
    let local = Local::new();
    local.switch("drop_next_webhook");
    let s = ready(stripe().create_session(
        &local,
        &stripe_keys(),
        &SessionRequest {
            provider_ref: "pr_switchesswitchesswitchess",
            key: None,
            ..request("card", SurfaceKind::Page, false)
        },
    ))
    .expect("a session");
    local.submit(&hosted(&s), &card("4242424242424242"));
    let delivered = local.due();
    assert_eq!(local.state()["webhooks"]["dropped"], 1);
    let left = received(&stripe(), &stripe_keys(), &delivered, T);
    assert!(
        kinds(&left).contains(&"checkout.session.completed"),
        "only the first one is lost: {left:?}"
    );
    local.switch("duplicate_next_webhook");
    let (status, _) = local.call(
        "POST",
        "/_dev/delay",
        "application/json",
        br#"{"secs": 30}"#,
    );
    assert_eq!(status, 200);
    let s = ready(stripe().create_session(
        &local,
        &stripe_keys(),
        &SessionRequest {
            provider_ref: "pr_secondsecondsecondsecond",
            key: None,
            ..request("card", SurfaceKind::Page, false)
        },
    ))
    .expect("a session");
    local.submit(&hosted(&s), &card("4242424242424242"));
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

/// TESTREVIEW27 (fakes_tests.rs:675): the sandbox's duplicated delivery, sent to the token server
/// (on the real SQLite stand-in) as the sandbox sends it. The charge's event is lost and the
/// payment's success comes twice: the checkout is approved with one sale, and the second
/// delivery is answered as a duplicate by its event id. Before, only the sandbox's switches were
/// counted; nothing reached the token server.
#[test]
fn a_duplicated_sandbox_delivery_books_one_sale() {
    let local = Local::new();
    let reference = "pr_duplicateduplicateduplica";
    // a development server, the only one that takes a local stand-in
    let (svc, db) = crate::sqlite_db::sqlite_service();
    svc.cfg.lock().unwrap().dev = true;
    let list = crate::providers::Providers::build(vec![stripe_keys()], true, TOKEN)
        .expect("the providers");
    let svc = svc.with_providers(list, Some(Box::new(local.clone())));
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency, provider, provider_ref, provider_method) values('ck_dup', '1TB', 'card', 12, 5999, 'DE', 190, 'pending', {}, 'EUR', 'fake-stripe', '{reference}', 'card')",
        T - 86_400
    ));
    local.switch("drop_next_webhook");
    local.switch("duplicate_next_webhook");
    let s = ready(stripe().create_session(
        &local,
        &stripe_keys(),
        &SessionRequest {
            provider_ref: reference,
            key: None,
            ..request("card", SurfaceKind::Page, false)
        },
    ))
    .expect("a session");
    local.submit(&hosted(&s), &card("4242424242424242"));
    let mut answers = Vec::new();
    for d in local.due().iter().filter(|d| d.provider == "fake-stripe") {
        let req = Request {
            method: "POST".into(),
            path: d.url.strip_prefix(TOKEN).unwrap_or(&d.url).to_string(),
            query: None,
            headers: d.headers.clone(),
            body: d.body.clone(),
            client_ip: None,
        };
        let r = ready(svc.handle(req, T));
        let answer: Value = serde_json::from_slice(&r.body).unwrap_or_default();
        assert_eq!(r.status, 200, "{answer}");
        answers.push(answer);
    }
    let count =
        |field: &str| -> i64 { answers.iter().map(|a| a[field].as_i64().unwrap_or(0)).sum() };
    assert!(count("applied") >= 1, "{answers:?}");
    assert_eq!(
        count("duplicates"),
        1,
        "the second delivery is a duplicate: {answers:?}"
    );
    let status = db.column("select status from checkouts where id = 'ck_dup'");
    assert_eq!(status[0].as_deref(), Some("approved"));
    assert_eq!(
        db.count("from payment_events where kind = 'paid'"),
        1,
        "one sale"
    );
}

// ---- the local methods through the adapter ----

/// A one-off session of a local method as the token server asks for it: the route's own type,
/// converted by the provider when the payer's currency is not the euro price's.
fn local_request(
    method: &'static str,
    provider_type: &'static str,
    convert: bool,
) -> SessionRequest<'static> {
    SessionRequest {
        provider_type,
        convert,
        ..request(method, SurfaceKind::Page, false)
    }
}

/// The fake phone a page leads to: the redirect's target, or the QR box's loopback URL.
fn phone_of(local: &Local, page_url: &str) -> String {
    let path = page_url.strip_prefix(BASE).unwrap_or(page_url).to_string();
    let (_, html) = local.call("GET", &path, "", b"");
    let at = html.find("/stripe/phone/").expect("a fake phone");
    let rest = &html[at..];
    let end = rest.find(['"', '<', ' ']).unwrap_or(rest.len());
    rest[..end].to_string()
}

#[test]
fn a_one_off_blik_of_a_euro_price_is_converted_approved_on_the_phone_and_paid() {
    let local = Local::new();
    let s = ready(stripe().create_session(
        &local,
        &stripe_keys(),
        &local_request("blik", "blik", true),
    ))
    .expect("the sandbox takes the adapter's session");
    let (status, phone) = local.submit(&hosted(&s), &[("code", "123456")]);
    assert_eq!(status, 303, "{phone}");
    let first = received(&stripe(), &stripe_keys(), &local.due(), T);
    assert!(
        first
            .iter()
            .any(|(k, o)| k == "payment_intent.processing" && *o == Some(OutcomeKind::Pending)),
        "{first:?}"
    );
    let (status, _) = local.submit(&phone, &[("action", "authorize")]);
    assert_eq!(status, 200);
    let paid = received(&stripe(), &stripe_keys(), &local.due(), T);
    assert!(
        paid.iter()
            .any(|(_, o)| matches!(o, Some(OutcomeKind::Paid { .. }))),
        "{paid:?}"
    );
    assert!(
        paid.iter()
            .any(|(k, o)| k == "checkout.session.completed" && *o == Some(OutcomeKind::Authorized)),
        "paid at once: {paid:?}"
    );
}

#[test]
fn a_multibanco_voucher_is_pending_until_the_timeline_pays_it() {
    let local = Local::new();
    let s = ready(stripe().create_session(
        &local,
        &stripe_keys(),
        &local_request("multibanco", "multibanco", false),
    ))
    .expect("a session");
    let (status, page) = local.submit(&hosted(&s), &[("email", "succeed_immediately@example.com")]);
    assert_eq!(status, 200, "{page}");
    let issued = received(&stripe(), &stripe_keys(), &local.due(), T);
    assert!(
        issued
            .iter()
            .any(|(k, o)| k == "checkout.session.completed" && *o == Some(OutcomeKind::Pending)),
        "a voucher is no payment yet: {issued:?}"
    );
    assert!(
        !issued
            .iter()
            .any(|(_, o)| *o == Some(OutcomeKind::Authorized)),
        "{issued:?}"
    );
    local.at(T + 30);
    let later = received(&stripe(), &stripe_keys(), &local.due(), T + 30);
    assert!(
        later
            .iter()
            .any(|(k, o)| k == "checkout.session.async_payment_succeeded"
                && matches!(o, Some(OutcomeKind::Paid { .. }))),
        "{later:?}"
    );
}

#[test]
fn a_twint_qr_is_approved_on_the_fake_phone() {
    let local = Local::new();
    let s = ready(stripe().create_session(
        &local,
        &stripe_keys(),
        &local_request("twint", "twint", true),
    ))
    .expect("a session");
    let phone = phone_of(&local, &hosted(&s));
    let (status, _) = local.submit(&phone, &[("action", "authorize")]);
    assert_eq!(status, 200);
    let events = received(&stripe(), &stripe_keys(), &local.due(), T);
    assert!(
        events
            .iter()
            .any(|(_, o)| matches!(o, Some(OutcomeKind::Paid { .. }))),
        "{events:?}"
    );
}

#[test]
fn wechat_pay_through_the_adapter_names_its_web_client() {
    let local = Local::new();
    let s = ready(stripe().create_session(
        &local,
        &stripe_keys(),
        &local_request("wechat_pay", "wechat_pay", false),
    ));
    assert!(
        s.is_ok(),
        "the sandbox refuses WeChat Pay without its client, as Stripe does: {s:?}"
    );
}

/// A GoCardless session request: SEPA Direct Debit is the `sepa_core` scheme at GoCardless.
fn gc_request(surface: SurfaceKind, recurring: bool) -> SessionRequest<'static> {
    SessionRequest {
        provider_type: "sepa_core",
        ..request("sepa_debit", surface, recurring)
    }
}

#[test]
fn a_bacs_mandate_in_the_sandbox_takes_gocardless_s_documented_test_account() {
    let local = Local::new();
    let req = SessionRequest {
        method: "bacs_debit",
        provider_type: "bacs",
        currency: "GBP",
        ..request("bacs_debit", SurfaceKind::Page, false)
    };
    let s = ready(gc().create_session(&local, &gc_keys(), &req)).expect("a session");
    let url = hosted(&s);
    let (status, mandate) = local.submit(&url, &[("sort_code_account", "200000 55779911")]);
    assert_eq!(status, 200, "{mandate}");
    local.submit(&format!("{url}/mandate"), &[]);
    let (status, _) = local.submit(&format!("{url}/bank"), &[("decision", "confirm")]);
    assert_eq!(status, 303);
    let events = received(&gc(), &gc_keys(), &local.due(), T);
    assert!(
        events
            .iter()
            .any(|(_, o)| *o == Some(OutcomeKind::Authorized)),
        "{events:?}"
    );
}

// ---- dLocal and EBANX against their stand-ins: the payer's identity in one request only ----

fn dlocal_keys() -> Secrets {
    let k = Config::default().dlocal;
    Secrets {
        id: "fake-dlocal".into(),
        mode: Mode::Test,
        secret_key: k.secret_key.into(),
        webhook_secrets: vec![k.webhook_secret.into()],
        public: None,
        api_base: Some(format!("{BASE}/dlocal")),
        fields_page: None,
        test_clocks: false,
        login: Some(k.login.into()),
        trans_key: Some(k.trans_key.into()),
        timeout_secs: None,
        page_hosts: Vec::new(),
        jws_key: None,
        jws_kid: None,
        notify_key: None,
        notify_fingerprint: None,
        methods: vec!["pix".into(), "boleto".into()],
    }
}

fn ebanx_keys() -> Secrets {
    let k = Config::default().ebanx;
    Secrets {
        id: "fake-ebanx".into(),
        mode: Mode::Test,
        secret_key: k.secret_key.into(),
        webhook_secrets: vec![k.webhook_secret.into()],
        public: None,
        api_base: Some(format!("{BASE}/ebanx")),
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
        methods: vec!["pix".into(), "boleto".into()],
    }
}

fn the_payer() -> Payer {
    Payer {
        name: Some("Ana Testpagadora".into()),
        email: Some("ana.d37@example.test".into()),
        national_id: Some("53033315550".into()),
        ..Payer::default()
    }
}

fn brl<'a>(provider_type: &'static str, payer: &'a Payer) -> SessionRequest<'a> {
    SessionRequest {
        method: "pix",
        provider_type,
        currency: "BRL",
        amount_cents: 34_290,
        country: "BR",
        payer: Some(payer),
        ..request("pix", SurfaceKind::Browser, false)
    }
}

/// The fake phone's URL a hosted page links to.
fn phone_on(local: &Local, page: &str, prefix: &str) -> String {
    let (status, html) = local.call(
        "GET",
        page.strip_prefix(BASE).expect("on the sandbox"),
        "",
        b"",
    );
    assert_eq!(status, 200, "{html}");
    for secret in ["Ana Testpagadora", "ana.d37@example.test", "53033315550"] {
        assert!(!html.contains(secret), "the page shows {secret} back");
    }
    let needle = format!("{prefix}/phone/");
    let at = html.find(&needle).expect("a link to the fake phone");
    let rest = &html[at..];
    let end = rest.find(['"', '<', ' ']).unwrap_or(rest.len());
    format!("{BASE}{}", rest[..end].replace("&amp;", "&"))
}

#[test]
fn a_pix_through_dlocal_s_stand_in_is_paid_and_refunded_with_every_request_signed() {
    let local = Local::new();
    let a = DLocal::new("fake-dlocal", &format!("{BASE}/dlocal"));
    let p = the_payer();
    let s = ready(a.create_session(&local, &dlocal_keys(), &brl("PQ", &p))).expect("a session");
    let Surface::Browser { url } = s.surface.clone() else {
        panic!("{:?}", s.surface);
    };
    let phone = phone_on(&local, &url, "/dlocal");
    let (status, _) = local.submit(&phone, &[("action", "authorize")]);
    assert_eq!(status, 200);
    let events = received(&a, &dlocal_keys(), &local.due(), T);
    assert!(
        events
            .iter()
            .any(|(_, o)| *o == Some(OutcomeKind::Paid { period: None })),
        "{events:?}"
    );
    let read = ready(a.fetch(&local, &dlocal_keys(), &s.session_id, T)).expect("read back");
    assert_eq!(
        (read.kind.as_str(), read.provider_ref.as_deref()),
        ("payment.PAID", Some(REF))
    );
    let c = Checkout {
        provider_ref: REF.into(),
        currency: "BRL".into(),
        ..Checkout::default()
    };
    ready(a.refund(&local, &dlocal_keys(), &c, &s.session_id, 10_000, T)).expect("refunded");
    local.at(T + 60);
    let later = received(&a, &dlocal_keys(), &local.due(), T + 60);
    assert!(
        later
            .iter()
            .any(|(_, o)| *o == Some(OutcomeKind::Reversal(Reversal::Refund))),
        "{later:?}"
    );
    let kept = local.state().to_string();
    assert!(
        !kept.contains("Ana Testpagadora") && !kept.contains("53033315550"),
        "{kept}"
    );
}

#[test]
fn an_ebanx_notification_from_its_stand_in_is_read_back_and_approves_the_pix() {
    let local = Local::new();
    let a = Ebanx::new("fake-ebanx", &format!("{BASE}/ebanx"));
    let p = Payer {
        national_id: None,
        ..the_payer()
    };
    let s = ready(a.create_session(&local, &ebanx_keys(), &brl("pix", &p))).expect("a session");
    let Surface::Browser { url } = s.surface.clone() else {
        panic!("{:?}", s.surface);
    };
    let phone = phone_on(&local, &url, "/ebanx");
    local.submit(&phone, &[("action", "authorize")]);
    let mut outcomes = Vec::new();
    for d in local.due().iter().filter(|d| d.provider == "fake-ebanx") {
        let rest = d.url.strip_prefix(TOKEN).unwrap_or(&d.url);
        let (path, query) = rest.split_once('?').expect("our token in the URL");
        assert_eq!(path, "/v1/webhook/fake-ebanx");
        let req = Request {
            method: "POST".into(),
            path: path.into(),
            query: Some(query.into()),
            headers: d.headers.clone(),
            body: d.body.clone(),
            client_ip: None,
        };
        let v = a.verify_webhook(&req, &ebanx_keys(), T).expect("our token");
        assert!(
            v.events.is_empty(),
            "nothing is believed from the notification"
        );
        for hint in &v.hints {
            for ev in ready(a.read_hint(&local, &ebanx_keys(), hint, T)).expect("read back") {
                assert!(!format!("{ev:?}").contains("Ana"), "{ev:?}");
                outcomes.push(a.map(&ev).map(|o| o.kind));
            }
        }
    }
    assert!(
        outcomes.contains(&Some(OutcomeKind::Paid { period: None })),
        "{outcomes:?}"
    );
    let kept = local.state().to_string();
    assert!(
        !kept.contains("Ana Testpagadora") && !kept.contains("ana.d37"),
        "{kept}"
    );
}

// ---- KOMOJU against its stand-in: a konbini in yen, nothing of the payer asked ----

fn komoju_keys() -> Secrets {
    let k = Config::default().komoju;
    Secrets {
        id: "fake-komoju".into(),
        mode: Mode::Test,
        secret_key: k.secret_key.into(),
        webhook_secrets: vec![k.webhook_secret.into()],
        public: None,
        api_base: Some(format!("{BASE}/komoju/api/v1")),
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
        methods: vec!["konbini".into(), "paypay".into()],
    }
}

#[test]
fn a_konbini_through_komoju_s_stand_in_is_captured_read_back_and_refunded() {
    let local = Local::new();
    let a = crate::providers::komoju::Komoju::new("fake-komoju", &format!("{BASE}/komoju/api/v1"));
    let req = SessionRequest {
        method: "konbini",
        provider_type: "konbini",
        currency: "JPY",
        amount_cents: 8900,
        country: "JP",
        ..request("konbini", SurfaceKind::Browser, false)
    };
    let s = ready(a.create_session(&local, &komoju_keys(), &req)).expect("a session");
    let Surface::Browser { url } = s.surface.clone() else {
        panic!("{:?}", s.surface);
    };
    let phone = phone_on(&local, &url, "/komoju");
    let (status, _) = local.submit(&phone, &[("action", "authorize")]);
    assert_eq!(status, 200);
    let events = received(&a, &komoju_keys(), &local.due(), T);
    assert!(
        events
            .iter()
            .any(|(_, o)| *o == Some(OutcomeKind::Paid { period: None })),
        "{events:?}"
    );
    let read = ready(a.fetch(&local, &komoju_keys(), &s.session_id, T)).expect("read back");
    assert_eq!(
        (read.kind.as_str(), read.provider_ref.as_deref()),
        ("payment.captured", Some(REF))
    );
    let target = ready(a.refund_target(&local, &komoju_keys(), None, &s.objects, T))
        .expect("its payment")
        .expect("one");
    let c = Checkout {
        provider_ref: REF.into(),
        currency: "JPY".into(),
        ..Checkout::default()
    };
    ready(a.refund(&local, &komoju_keys(), &c, &target, 8900, T)).expect("refunded");
    local.at(T + 60);
    let later = received(&a, &komoju_keys(), &local.due(), T + 60);
    assert!(
        later
            .iter()
            .any(|(_, o)| *o == Some(OutcomeKind::Reversal(Reversal::Refund))),
        "{later:?}"
    );
}

#[test]
fn ebanx_s_stand_in_takes_our_jws_and_signs_its_notifications_as_ebanx_does() {
    let local = Local::new();
    let k = Config::default().ebanx;
    let keys = Secrets {
        jws_key: Some(k.jws_key.clone().into()),
        jws_kid: Some(k.jws_kid.clone()),
        notify_key: Some(k.notify_key.clone()),
        notify_fingerprint: Some(k.notify_fingerprint.clone()),
        ..ebanx_keys()
    };
    let mut a = Ebanx::new("fake-ebanx", &format!("{BASE}/ebanx"));
    a.use_rsa(std::sync::Arc::new(crate::tests::TestRsa));
    let p = Payer {
        national_id: None,
        ..the_payer()
    };
    // signed with our JWS key only: the stand-in takes it without an integration key
    let s = ready(a.create_session(&local, &keys, &brl("pix", &p)))
        .expect("a session the stand-in took by its JWS");
    let Surface::Browser { url } = s.surface.clone() else {
        panic!("{:?}", s.surface);
    };
    let phone = phone_on(&local, &url, "/ebanx");
    local.submit(&phone, &[("action", "authorize")]);
    let deliveries = local.due();
    assert!(!deliveries.is_empty(), "a notification");
    for d in deliveries.iter().filter(|d| d.provider == "fake-ebanx") {
        let req = Request {
            method: "POST".into(),
            path: "/v1/webhook/fake-ebanx".into(),
            query: Some(format!("token={}", k.webhook_secret)),
            headers: d.headers.clone(),
            body: d.body.clone(),
            client_ip: None,
        };
        a.verify_webhook(&req, &keys, T).expect("its token");
        ready(a.verify_signature(&req, &keys)).expect("signed RSA-SHA1 by its notify key");
        let tampered = Request {
            body: [d.body.as_slice(), b"&x=1"].concat(),
            ..req.clone()
        };
        assert_eq!(
            ready(a.verify_signature(&tampered, &keys)),
            Err(WebhookError::BadSignature)
        );
    }
    // a wrong JWS key is refused by the stand-in
    let other = Secrets {
        jws_key: Some(azlin_proto::b64(crate::tests::rsa_vectors::NOTIFY_KEY).into()),
        ..keys
    };
    assert!(
        ready(a.create_session(&local, &other, &brl("pix", &p))).is_err(),
        "signed by a key nobody registered"
    );
}

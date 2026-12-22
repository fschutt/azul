//! Strong customer authentication (3-D Secure, PSD2 SCA) at the token server.
//!
//! Three groups. The adapter against the payment sandbox: a card checkout asks for the contract's
//! one value, a renewal the issuer holds is found, confirmed on the provider's page and credited
//! once. The question route `POST /v1/checkout/{id}/action` on a real SQLite: the issue key first,
//! the provider read fresh, nothing stored, an unusable page address never passed on. The
//! webhooks: the issuer's request is applied once and writes no money, and a wrong signature, a
//! stale one and an old event replayed apply nothing.
//!
//! What this proves: our code against the behaviour Stripe's pages document (the sandbox's README
//! names each page and the day it was read). What it does not prove: what Stripe really does.
//! The helpers are written out here: the older tests keep theirs private.

use std::sync::{Arc, Mutex};

use azlin_contract::{ActionAnswer, ActionKind, ActionRefusal, PageUrl, Rfc3339};
use azlin_proto::acme::{AcmeHttp, BoxFut, HttpRequest, Reply};
use azul_pay_sandbox::{Config, Core, Delivery, Request as SandboxRequest};
use serde_json::{json, Value};

use crate::drives::pending_tests::body_of;
use crate::price_tests::T0;
use crate::providers::stripe::Stripe;
use crate::providers::{
    form_encode, stripe, Checkout, Mode, OutcomeKind, PlanAction, ProviderAdapter, Providers,
    Secrets, Session, SessionRequest, Surface, SurfaceKind, MAX_PAGE_URL,
};
use crate::sqlite_db::Sqlite;
use crate::tests::{post, ready};
use crate::{Request, Service};

/// 2026-10-05 12:00 UTC: the sandbox's clock.
const T: i64 = 1_791_255_600;
const REF: &str = "pr_abcdefghijklmnopqrstuvwxyz";
/// The references of the sessions a test makes next to the first one: a reference is the idempotency
/// key of its session, and the provider refuses a key that is reused with other parameters.
const REF_RECURRING: &str = "pr_bbcdefghijklmnopqrstuvwxyz";
const REF_DEBIT: &str = "pr_cbcdefghijklmnopqrstuvwxyz";
const BASE: &str = "http://127.0.0.1:8081";
const SANDBOX: &str = "http://127.0.0.1:8784";
/// A hosted invoice page as Stripe makes them: a secret of the payer.
const PAGE: &str = "https://invoice.stripe.com/i/acct_1Test/test_secretsecretsecret";
/// The documented card that is asked for a second factor on every payment, with the payer or not
/// (https://docs.stripe.com/testing, read 2026-12-09).
const ALWAYS: &str = "4000002760003184";
/// The documented card that is asked unless it was set up (same page).
const UNLESS_SET_UP: &str = "4000002500003155";

// ---- the adapter against the payment sandbox ----

/// The sandbox as the adapter's transport.
#[derive(Clone)]
struct Local {
    core: Arc<Mutex<Core>>,
}

impl Local {
    fn new() -> Local {
        let core = Core::new(&Config::default(), SANDBOX).expect("the sandbox");
        Local {
            core: Arc::new(Mutex::new(core)),
        }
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
        let req = SandboxRequest {
            method,
            path: &path,
            query: query.as_deref(),
            headers: &headers,
            body,
        };
        self.core.lock().unwrap().handle(&req, T)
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
        let path = url.strip_prefix(SANDBOX).unwrap_or(url);
        self.call(
            "POST",
            path,
            "application/x-www-form-urlencoded",
            form_encode(fields).as_bytes(),
        )
    }

    fn state(&self) -> Value {
        self.core.lock().unwrap().state()
    }

    /// The webhooks due now.
    fn due(&self) -> Vec<Delivery> {
        self.core.lock().unwrap().tick(T)
    }

    /// The plans charge their next month now.
    fn advance(&self) {
        let body = br#"{"provider": "fake-stripe", "months": 1}"#;
        let (status, _) = self.call("POST", "/_dev/advance", "application/json", body);
        assert_eq!(status, 200);
    }

    /// How many PaymentIntents the sandbox took money for.
    fn charged(&self) -> usize {
        self.state()["stripe"]["payment_intents"]
            .as_array()
            .map_or(0, |all| {
                all.iter()
                    .filter(|i| {
                        i["id"].as_str().is_some_and(|id| id.starts_with("pi_"))
                            && i["status"] == "succeeded"
                    })
                    .count()
            })
    }
}

impl AcmeHttp for Local {
    fn send<'a>(&'a self, req: HttpRequest<'a>) -> BoxFut<'a, Result<Reply, String>> {
        let path = req.url.strip_prefix(SANDBOX).unwrap_or(req.url).to_string();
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

fn sandbox_keys() -> Secrets {
    let k = azul_pay_sandbox::Keys::stripe_default();
    Secrets {
        id: "fake-stripe".into(),
        mode: Mode::Test,
        secret_key: k.secret_key.into(),
        webhook_secrets: vec![k.webhook_secret.into()],
        public: Some(k.publishable_key),
        api_base: Some(format!("{SANDBOX}/stripe")),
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

fn sandbox_stripe() -> Stripe {
    Stripe::new("fake-stripe", &format!("{SANDBOX}/stripe"), None)
}

fn request(method: &'static str, recurring: bool) -> SessionRequest<'static> {
    SessionRequest {
        provider_ref: REF,
        key: None,
        method,
        provider_type: method,
        convert: false,
        surface: SurfaceKind::Page,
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

fn hosted(s: &Session) -> String {
    match &s.surface {
        Surface::Page { url } | Surface::Browser { url } => url.clone(),
        other => panic!("{other:?}"),
    }
}

fn card(number: &str) -> Vec<(&str, &str)> {
    vec![
        ("card_number", number),
        ("exp", "12 / 34"),
        ("cvc", "123"),
        ("country", "DE"),
    ]
}

/// Each delivery as the token server receives it, verified and mapped: `(event kind, outcome)`.
fn received(local: &Local) -> Vec<(String, Option<OutcomeKind>)> {
    let (adapter, keys) = (sandbox_stripe(), sandbox_keys());
    let mut out = Vec::new();
    for d in local.due().iter().filter(|d| d.provider == keys.id) {
        let req = Request {
            method: "POST".into(),
            path: format!("/v1/webhook/{}", keys.id),
            query: None,
            headers: d.headers.clone(),
            body: d.body.clone(),
            client_ip: None,
        };
        let v = adapter
            .verify_webhook(&req, &keys, T)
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

/// The sandbox's session `id` as the provider's API answers it.
fn session_json(local: &Local, id: &str) -> Value {
    let key = azul_pay_sandbox::Keys::stripe_default().secret_key;
    let r = local.handle(
        "GET",
        &format!("/stripe/v1/checkout/sessions/{id}"),
        vec![("Authorization".into(), format!("Bearer {key}"))],
        b"",
    );
    assert_eq!(r.status, 200);
    serde_json::from_slice(&r.body).expect("a session")
}

/// A plan started on `number` at the sandbox: the session, the 3-D Secure step answered, the
/// start's events taken; its subscription's id.
fn start_plan(local: &Local, number: &str) -> (Session, String) {
    let s = ready(sandbox_stripe().create_session(local, &sandbox_keys(), &request("card", true)))
        .expect("a session");
    let (status, step) = local.submit(&hosted(&s), &card(number));
    assert_eq!(status, 303, "{step}");
    assert!(
        step.contains("/stripe/3ds/"),
        "the issuer is asked at the start: {step}"
    );
    let (status, back) = local.submit(&step, &[("action", "complete")]);
    assert_eq!(
        (status, back.as_str()),
        (303, "http://127.0.0.1:8081/return/ok")
    );
    let start = received(local);
    assert!(
        start
            .iter()
            .any(|(_, o)| *o == Some(OutcomeKind::Authorized)),
        "{start:?}"
    );
    let sub = local.state()["stripe"]["subscriptions"][0]["id"]
        .as_str()
        .expect("a subscription")
        .to_string();
    (s, sub)
}

fn plan_of(s: &Session, sub: &str) -> Checkout {
    Checkout {
        provider_ref: REF.into(),
        currency: "EUR".into(),
        session_id: Some(s.session_id.clone()),
        mandate_ref: Some(sub.to_string()),
        objects: vec![],
        recurring: true,
    }
}

#[test]
fn a_card_checkout_asks_for_the_contracts_one_value_a_debit_asks_for_nothing() {
    assert_eq!(azlin_contract::CARD_3DS_REQUEST, "challenge");
    let local = Local::new();
    let field = azlin_contract::CARD_3DS_FIELD;
    for (recurring, provider_ref) in [(false, REF), (true, REF_RECURRING)] {
        let one = SessionRequest {
            provider_ref,
            key: None,
            ..request("card", recurring)
        };
        let s = ready(sandbox_stripe().create_session(&local, &sandbox_keys(), &one))
            .expect("a session");
        let read = session_json(&local, &s.session_id);
        assert_eq!(
            read["payment_method_options"]["card"]["request_three_d_secure"],
            azlin_contract::CARD_3DS_REQUEST,
            "recurring {recurring}: the sandbox kept {field} as the adapter sent it: {read}"
        );
    }
    let debit = SessionRequest {
        provider_ref: REF_DEBIT,
        key: None,
        surface: SurfaceKind::Browser,
        ..request("sepa_debit", false)
    };
    let s =
        ready(sandbox_stripe().create_session(&local, &sandbox_keys(), &debit)).expect("a session");
    let read = session_json(&local, &s.session_id);
    assert_eq!(
        read["payment_method_options"],
        json!({}),
        "no card option on a debit: {read}"
    );
}

#[test]
fn a_card_that_asks_the_payer_present_is_paid_only_after_the_challenge() {
    let local = Local::new();
    let s =
        ready(sandbox_stripe().create_session(&local, &sandbox_keys(), &request("card", false)))
            .expect("a session");
    let (status, step) = local.submit(&hosted(&s), &card(UNLESS_SET_UP));
    assert_eq!(status, 303, "{step}");
    assert!(step.contains("/stripe/3ds/"), "{step}");
    assert!(
        local.due().is_empty(),
        "nothing is paid before the issuer's step"
    );
    assert_eq!(local.charged(), 0);
    let (status, back) = local.submit(&step, &[("action", "complete")]);
    assert_eq!(
        (status, back.as_str()),
        (303, "http://127.0.0.1:8081/return/ok")
    );
    let events = received(&local);
    let k = kinds(&events);
    assert!(
        k.contains(&"payment_intent.succeeded") && k.contains(&"checkout.session.completed"),
        "{k:?}"
    );
    assert!(events
        .iter()
        .any(|(_, o)| *o == Some(OutcomeKind::Authorized)));
    assert_eq!(local.charged(), 1);
}

#[test]
fn a_challenge_the_payer_fails_pays_nothing_and_is_a_failure_with_its_reason() {
    let local = Local::new();
    let s =
        ready(sandbox_stripe().create_session(&local, &sandbox_keys(), &request("card", false)))
            .expect("a session");
    let (_, step) = local.submit(&hosted(&s), &card(UNLESS_SET_UP));
    let (status, _) = local.submit(&step, &[("action", "fail")]);
    assert_eq!(status, 303);
    let events = received(&local);
    assert!(
        events.iter().any(|(k, o)| k == "payment_intent.payment_failed"
            && matches!(o, Some(OutcomeKind::Failed { reason }) if reason == "authentication_required")),
        "{events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|(_, o)| matches!(o, Some(OutcomeKind::Authorized | OutcomeKind::Paid { .. }))),
        "{events:?}"
    );
    assert_eq!(local.charged(), 0);
}

#[test]
fn a_renewal_the_issuer_holds_is_found_confirmed_on_the_page_and_credited_once() {
    let local = Local::new();
    let (adapter, keys) = (sandbox_stripe(), sandbox_keys());
    let (s, sub) = start_plan(&local, ALWAYS);
    let plan = plan_of(&s, &sub);
    // the free month: nothing waits
    assert_eq!(
        ready(adapter.plan_action(&local, &keys, &plan, T)).expect("read"),
        PlanAction::Settled
    );
    // the first renewal: the issuer asks for the payer, and nothing is paid
    local.advance();
    let asked = received(&local);
    let k = kinds(&asked);
    assert!(k.contains(&"invoice.payment_action_required"), "{k:?}");
    assert!(k.contains(&"payment_intent.requires_action"), "{k:?}");
    for (kind, outcome) in &asked {
        if kind == "invoice.payment_action_required" || kind == "payment_intent.requires_action" {
            assert_eq!(*outcome, Some(OutcomeKind::ActionRequired), "{kind}");
        }
    }
    assert!(
        !asked
            .iter()
            .any(|(_, o)| matches!(o, Some(OutcomeKind::Paid { .. }))),
        "{asked:?}"
    );
    assert_eq!(local.charged(), 0);
    // the app's question: the provider's own page, read fresh
    let waiting = ready(adapter.plan_action(&local, &keys, &plan, T)).expect("read");
    let PlanAction::Waiting { since, url } = waiting.clone() else {
        panic!("{waiting:?}");
    };
    assert_eq!(since, T, "the invoice's own time");
    assert!(url.starts_with(&format!("{SANDBOX}/stripe/i/in_")), "{url}");
    assert!(
        !format!("{waiting:?}").contains("/stripe/i/"),
        "the address is never shown by Debug"
    );
    // the plan is not charged again while it waits
    local.advance();
    assert!(local.due().is_empty());
    assert_eq!(local.charged(), 0, "no second charge for a waiting month");
    // the payer confirms on the page: one payment, one month
    let (status, _) = local.submit(&url, &[("action", "complete")]);
    assert_eq!(status, 200);
    let paid = received(&local);
    let months = paid
        .iter()
        .filter(|(_, o)| matches!(o, Some(OutcomeKind::Paid { period: Some(_) })))
        .count();
    assert_eq!(months, 1, "{paid:?}");
    assert_eq!(local.charged(), 1);
    assert_eq!(
        ready(adapter.plan_action(&local, &keys, &plan, T)).expect("read"),
        PlanAction::Settled,
        "nothing waits after the payment"
    );
    // a second confirmation of the same page changes nothing
    let (status, _) = local.submit(&url, &[("action", "complete")]);
    assert_eq!(status, 200);
    assert!(local.due().is_empty());
    assert_eq!(local.charged(), 1, "one charge for the month");
}

#[test]
fn a_renewal_the_payer_leaves_unconfirmed_keeps_waiting_for_them_on_the_same_page() {
    let local = Local::new();
    let (adapter, keys) = (sandbox_stripe(), sandbox_keys());
    let (s, sub) = start_plan(&local, ALWAYS);
    let plan = plan_of(&s, &sub);
    local.advance();
    let _ = received(&local);
    let PlanAction::Waiting { url, .. } =
        ready(adapter.plan_action(&local, &keys, &plan, T)).expect("read")
    else {
        panic!("it waits");
    };
    // the payer leaves the bank's step: the payment fails plainly, nothing is paid, and the
    // invoice stays open, so the plan still waits for them (no e-mail will remind them: D37)
    let (status, _) = local.submit(&url, &[("action", "fail")]);
    assert_eq!(status, 200);
    let failed = received(&local);
    assert!(
        failed
            .iter()
            .any(|(k, _)| k == "payment_intent.payment_failed"),
        "{failed:?}"
    );
    assert_eq!(local.charged(), 0);
    let again = ready(adapter.plan_action(&local, &keys, &plan, T)).expect("read");
    assert_eq!(
        again,
        PlanAction::Waiting {
            since: T,
            url: url.clone()
        }
    );
    // and the same page still takes the confirmation: one payment
    let (status, _) = local.submit(&url, &[("action", "complete")]);
    assert_eq!(status, 200);
    assert_eq!(local.charged(), 1);
    assert_eq!(
        ready(adapter.plan_action(&local, &keys, &plan, T)).expect("read"),
        PlanAction::Settled
    );
}

#[test]
fn a_cancelled_plan_is_ended_and_a_plan_the_provider_does_not_know_is_ended() {
    let local = Local::new();
    let (adapter, keys) = (sandbox_stripe(), sandbox_keys());
    let (s, sub) = start_plan(&local, ALWAYS);
    let plan = plan_of(&s, &sub);
    ready(adapter.cancel_recurring(&local, &keys, &plan, T)).expect("cancelled");
    assert_eq!(
        ready(adapter.plan_action(&local, &keys, &plan, T)).expect("read"),
        PlanAction::Ended
    );
    let unknown = plan_of(&s, "sub_unknown");
    assert_eq!(
        ready(adapter.plan_action(&local, &keys, &unknown, T)).expect("read"),
        PlanAction::Ended
    );
    // a checkout whose plan has not started has no subscription yet: nothing is due
    let started = Checkout {
        mandate_ref: None,
        ..plan
    };
    assert_eq!(
        ready(adapter.plan_action(&local, &keys, &started, T)).expect("read"),
        PlanAction::Settled
    );
}

// ---- the question route, on a real SQLite ----

/// A provider API that answers by URL: the first answer whose needle is in the URL (none: 500).
type Seen = Arc<Mutex<Vec<(String, String, String)>>>;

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
    let secrets = |id: &str, secret: &str, hook: &str| Secrets {
        id: id.into(),
        mode: Mode::Test,
        secret_key: secret.into(),
        webhook_secrets: vec![hook.into()],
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
    };
    vec![
        Secrets {
            public: Some("pk_test_public".into()),
            fields_page: Some(format!("{BASE}/fields/stripe/v1")),
            ..secrets("stripe", "sk_test_secret", "whsec_routes")
        },
        secrets("gocardless", "sandbox_token", "gc-routes"),
    ]
}

/// A server on a real SQLite, its provider answering `api`.
fn server(api: Vec<(&'static str, u16, Value)>) -> (Service<Sqlite>, Sqlite, Seen) {
    let (svc, db) = crate::sqlite_db::sqlite_service();
    let seen: Seen = Arc::default();
    let http = Api {
        answers: api,
        seen: seen.clone(),
    };
    let list = Providers::build(keys(), false, BASE).expect("the providers");
    (svc.with_providers(list, Some(Box::new(http))), db, seen)
}

/// Checkout `ck_sca` at stripe: approved, 40 days old, with the hash of its issue key, a monthly
/// plan (or prepaid), its plan `sub_1` linked, ended at the provider on `ended` (a day).
fn checkout(db: &Sqlite, hash: &str, recurring: bool, ended: Option<i64>) {
    let (months, amount) = if recurring { (1, 599) } else { (12, 5999) };
    let (_secret, public) = azlin_proto::claim::generate();
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency, provider, provider_ref, provider_method, recurring, claim_key, approved_at, issue_key_hash, recurring_ended) values('ck_sca', '1TB', 'card', {months}, {amount}, 'DE', 190, 'approved', {}, 'EUR', 'stripe', '{REF}', 'card', {}, '{}', {}, '{hash}', {})",
        T0 - 40 * 86_400,
        i64::from(recurring),
        crate::claim_key_tests::row("ck_sca", &public),
        azlin_proto::time::day_start(T0 - 39 * 86_400),
        ended.map_or("null".to_string(), |d| d.to_string())
    ));
    db.exec("insert into provider_objects(provider, object_id, checkout_id, day) values('stripe', 'sub_1', 'ck_sca', 0)");
}

fn ask(svc: &Service<Sqlite>, body: &Value) -> (u16, Value) {
    let r = ready(svc.handle(post("/v1/checkout/ck_sca/action", &body.to_string()), T0));
    (r.status, body_of(&r))
}

/// The provider's answers for a plan in state `plan` whose latest invoice is open, its payment
/// the PaymentIntent `intent`, the invoice's page `page` made at `created`.
fn provider_says(
    plan: &str,
    intent: Value,
    page: &str,
    created: i64,
) -> Vec<(&'static str, u16, Value)> {
    vec![
        (
            "/v1/subscriptions/sub_1",
            200,
            json!({"id": "sub_1", "object": "subscription", "status": plan, "latest_invoice": "in_1"}),
        ),
        (
            "/v1/invoices/in_1",
            200,
            json!({"id": "in_1", "object": "invoice", "status": "open", "created": created,
                   "hosted_invoice_url": page,
                   "payments": {"object": "list", "data": [{"payment": {"type": "payment_intent", "payment_intent": "pi_1"}}]}}),
        ),
        ("/v1/payment_intents/pi_1", 200, intent),
    ]
}

/// A PaymentIntent in state `status` whose last try failed with `code`, if it did.
fn intent(status: &str, code: Option<&str>) -> Value {
    let error = code.map(|c| json!({"type": "card_error", "code": c}));
    json!({"id": "pi_1", "object": "payment_intent", "status": status, "last_payment_error": error})
}

fn reads(seen: &Seen) -> Vec<String> {
    seen.lock()
        .unwrap()
        .iter()
        .map(|(m, u, _)| format!("{m} {u}"))
        .collect()
}

#[test]
fn the_action_question_is_answered_only_for_its_issue_key_and_asks_no_provider_before_it() {
    let (key, hash) = crate::payments::new_issue_key();
    let (svc, db, seen) = server(provider_says(
        "past_due",
        intent("requires_action", None),
        PAGE,
        T0,
    ));
    checkout(&db, &hash, true, None);
    let refused = [
        (json!({}), ActionRefusal::IssueKeyRequired),
        (json!({"issue_key": "AAAA"}), ActionRefusal::IssueKeyWrong),
        (json!({"issue_key": ""}), ActionRefusal::IssueKeyWrong),
        (json!({"issue_key": 7}), ActionRefusal::IssueKeyRequired),
    ];
    for (body, refusal) in refused {
        let (status, answer) = ask(&svc, &body);
        assert_eq!(
            (status, answer["error"].as_str()),
            (refusal.status(), Some(refusal.as_str())),
            "{body}: {answer}"
        );
    }
    let r = ready(svc.handle(
        post(
            "/v1/checkout/ck_nobody/action",
            &json!({"issue_key": key}).to_string(),
        ),
        T0,
    ));
    let answer = body_of(&r);
    assert_eq!(
        (r.status, answer["error"].as_str()),
        (
            ActionRefusal::NoSuchCheckout.status(),
            Some(ActionRefusal::NoSuchCheckout.as_str())
        ),
        "{answer}"
    );
    assert!(
        reads(&seen).is_empty(),
        "a stranger costs no provider call: {:?}",
        reads(&seen)
    );
    // the key opens it
    let (status, answer) = ask(&svc, &json!({"issue_key": key}));
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["status"], "needs_confirmation", "{answer}");
}

#[test]
fn a_prepaid_checkout_has_nothing_to_confirm_and_an_ended_plan_says_so_without_a_read() {
    let (key, hash) = crate::payments::new_issue_key();
    let (svc, db, seen) = server(provider_says(
        "past_due",
        intent("requires_action", None),
        PAGE,
        T0,
    ));
    checkout(&db, &hash, false, None);
    let (status, answer) = ask(&svc, &json!({"issue_key": key}));
    assert_eq!(
        (status, answer["error"].as_str()),
        (
            ActionRefusal::NotRecurring.status(),
            Some(ActionRefusal::NotRecurring.as_str())
        ),
        "{answer}"
    );
    // the same key on a prepaid checkout that is not the key's: refused as for any other
    let (status, _) = ask(&svc, &json!({"issue_key": "AAAA"}));
    assert_eq!(status, 403);
    let (svc, db, seen_ended) = server(provider_says(
        "past_due",
        intent("requires_action", None),
        PAGE,
        T0,
    ));
    checkout(&db, &hash, true, Some(azlin_proto::time::day_start(T0)));
    let (status, answer) = ask(&svc, &json!({"issue_key": key}));
    assert_eq!(
        (status, &answer["status"]),
        (200, &json!("plan_ended")),
        "{answer}"
    );
    assert!(reads(&seen).is_empty() && reads(&seen_ended).is_empty());
}

#[test]
fn a_plan_the_provider_runs_has_nothing_waiting_and_nothing_is_written() {
    let (key, hash) = crate::payments::new_issue_key();
    let (svc, db, seen) = server(provider_says(
        "active",
        intent("requires_action", None),
        PAGE,
        T0,
    ));
    checkout(&db, &hash, true, None);
    let (status, answer) = ask(&svc, &json!({"issue_key": key}));
    assert_eq!(
        (status, &answer["status"]),
        (200, &json!("none")),
        "{answer}"
    );
    assert_eq!(
        reads(&seen).len(),
        1,
        "one read of the plan, no more: {:?}",
        reads(&seen)
    );
    assert_eq!(db.count("from payment_events"), 0);
}

#[test]
fn a_past_due_plan_whose_payment_the_issuer_holds_answers_with_the_providers_page() {
    let (key, hash) = crate::payments::new_issue_key();
    let created = T0 - 3_600;
    let (svc, db, seen) = server(provider_says(
        "past_due",
        intent("requires_action", None),
        PAGE,
        created,
    ));
    checkout(&db, &hash, true, None);
    let before = db.column("select months || '/' || status from checkouts where id = 'ck_sca'");
    let (status, answer) = ask(&svc, &json!({"issue_key": key}));
    assert_eq!(status, 200, "{answer}");
    // the contract's own type reads it
    let read: ActionAnswer = serde_json::from_value(answer.clone()).expect("the contract's shape");
    assert_eq!(
        read,
        ActionAnswer::NeedsConfirmation {
            kind: ActionKind::AuthenticationRequired,
            // the day only, never the exact time (D37)
            since: Rfc3339::from_unix(azlin_proto::time::day_start(created)),
            url: PageUrl::new(PAGE),
        }
    );
    // three reads, all GETs, the invoice with its payments expanded
    let seen_reads = reads(&seen);
    assert_eq!(seen_reads.len(), 3, "{seen_reads:?}");
    assert!(
        seen_reads.iter().all(|r| r.starts_with("GET ")),
        "{seen_reads:?}"
    );
    assert!(
        seen_reads[1].contains("/v1/invoices/in_1?expand%5B%5D=payments"),
        "{seen_reads:?}"
    );
    // asked again, read again: the address is current, never kept
    let (_, again) = ask(&svc, &json!({"issue_key": key}));
    assert_eq!(again, answer);
    assert_eq!(reads(&seen).len(), 6);
    // nothing of it is stored, and the unpaid clock is not touched
    assert!(
        db.tables_holding("test_secretsecretsecret").is_empty(),
        "the page's address is in no table: {:?}",
        db.tables_holding("test_secretsecretsecret")
    );
    assert_eq!(db.count("from payment_events"), 0);
    assert_eq!(
        db.column("select months || '/' || status from checkouts where id = 'ck_sca'"),
        before
    );
    assert_eq!(
        db.count("from checkouts where recurring_ended is not null"),
        0
    );
}

#[test]
fn a_declined_renewal_is_no_confirmation_and_a_failed_or_left_challenge_still_is() {
    let (key, hash) = crate::payments::new_issue_key();
    let cases = [
        // the issuer holds the payment for the payer
        (intent("requires_action", None), true),
        // the payer left or failed the bank's step: the same page takes it again
        (
            intent("requires_payment_method", Some("authentication_required")),
            true,
        ),
        (
            intent(
                "requires_payment_method",
                Some("payment_intent_authentication_failure"),
            ),
            true,
        ),
        // a declined card is the provider's retry and the payer's own renewal
        (
            intent("requires_payment_method", Some("card_declined")),
            false,
        ),
        (intent("requires_payment_method", None), false),
        (intent("processing", None), false),
        (intent("succeeded", None), false),
    ];
    for (held, waits) in cases {
        let (svc, db, _) = server(provider_says("past_due", held.clone(), PAGE, T0));
        checkout(&db, &hash, true, None);
        let (status, answer) = ask(&svc, &json!({"issue_key": key}));
        let want = if waits { "needs_confirmation" } else { "none" };
        assert_eq!(
            (status, answer["status"].as_str()),
            (200, Some(want)),
            "{held}: {answer}"
        );
    }
}

#[test]
fn a_plan_cancelled_or_unknown_at_the_provider_is_ended() {
    let (key, hash) = crate::payments::new_issue_key();
    for says in [
        provider_says("canceled", intent("requires_action", None), PAGE, T0),
        vec![(
            "/v1/subscriptions/sub_1",
            404,
            json!({"error": {"type": "invalid_request_error", "code": "resource_missing"}}),
        )],
    ] {
        let (svc, db, _) = server(says);
        checkout(&db, &hash, true, None);
        let (status, answer) = ask(&svc, &json!({"issue_key": key}));
        assert_eq!(
            (status, &answer["status"]),
            (200, &json!("plan_ended")),
            "{answer}"
        );
        // asking changes nothing: the plan's end is the provider's webhook's to record
        assert_eq!(
            db.count("from checkouts where recurring_ended is not null"),
            0
        );
    }
}

#[test]
fn an_unusable_page_address_is_never_passed_on() {
    let (key, hash) = crate::payments::new_issue_key();
    let too_long = format!("https://invoice.stripe.com/i/{}", "a".repeat(MAX_PAGE_URL));
    for page in [
        "javascript:alert(1)",
        "http://invoice.stripe.com/i/acct_1Test/test_abc",
        "https://invoice.stripe.com/i/with space",
        "https://invoice.stripe.com/i/line\nbreak",
        "",
        too_long.as_str(),
    ] {
        let (svc, db, _) = server(provider_says(
            "past_due",
            intent("requires_action", None),
            page,
            T0,
        ));
        checkout(&db, &hash, true, None);
        let (status, answer) = ask(&svc, &json!({"issue_key": key}));
        let refusal = ActionRefusal::ProviderUnavailable;
        assert_eq!(
            (status, answer["error"].as_str()),
            (refusal.status(), Some(refusal.as_str())),
            "{page:?}: {answer}"
        );
        assert!(
            !answer.to_string().contains("javascript")
                && !answer.to_string().contains("stripe.com"),
            "the refusal names no address: {answer}"
        );
    }
}

#[test]
fn a_provider_that_does_not_answer_is_unavailable_and_changes_nothing() {
    let (key, hash) = crate::payments::new_issue_key();
    let (svc, db, seen) = server(vec![]);
    checkout(&db, &hash, true, None);
    let (status, answer) = ask(&svc, &json!({"issue_key": key}));
    let refusal = ActionRefusal::ProviderUnavailable;
    assert_eq!(
        (status, answer["error"].as_str()),
        (refusal.status(), Some(refusal.as_str())),
        "{answer}"
    );
    assert!(refusal.is_transient());
    assert_eq!(reads(&seen).len(), 1);
    assert_eq!(db.count("from payment_events"), 0);
}

// ---- the webhooks ----

fn open_invoice() -> Value {
    json!({"id": "in_1", "object": "invoice", "status": "open", "amount_paid": 0, "amount_due": 599,
           "currency": "eur", "billing_reason": "subscription_cycle", "hosted_invoice_url": PAGE,
           "parent": {"subscription_details": {"subscription": "sub_1", "metadata": {"provider_ref": REF}}}})
}

fn held_intent() -> Value {
    json!({"id": "pi_1", "object": "payment_intent", "status": "requires_action",
           "amount": 599, "currency": "eur", "metadata": {"provider_ref": REF}})
}

/// A Stripe event `id` of `kind`, made at `created`, signed at `signed_at` with `secret`.
fn event(
    id: &str,
    kind: &str,
    object: &Value,
    created: i64,
    signed_at: i64,
    secret: &str,
) -> Request {
    let body = serde_json::to_vec(&json!({"id": id, "object": "event", "created": created,
                                          "type": kind, "data": {"object": object}}))
    .unwrap();
    Request {
        headers: vec![(
            "Stripe-Signature".into(),
            stripe::sign(secret, signed_at, &body),
        )],
        body,
        ..post("/v1/webhook/stripe", "")
    }
}

fn signed(id: &str, kind: &str, object: &Value) -> Request {
    event(id, kind, object, T0 - 5, T0, "whsec_routes")
}

#[test]
fn the_issuers_request_for_a_renewal_is_applied_once_and_writes_no_money() {
    let (_key, hash) = crate::payments::new_issue_key();
    let (svc, db, _) = server(vec![]);
    checkout(&db, &hash, true, None);
    let months = db.column("select months from checkouts where id = 'ck_sca'");
    for (id, kind, object) in [
        ("evt_a1", "invoice.payment_action_required", open_invoice()),
        ("evt_a2", "payment_intent.requires_action", held_intent()),
    ] {
        let r = ready(svc.handle(signed(id, kind, &object), T0));
        let body = body_of(&r);
        assert_eq!(r.status, 200, "{kind}: {body}");
        assert_eq!(
            (body["applied"].as_i64(), body["duplicates"].as_i64()),
            (Some(1), Some(0)),
            "{kind}: {body}"
        );
        // the same delivery again (the provider retries): taken once
        let r = ready(svc.handle(signed(id, kind, &object), T0 + 60));
        let body = body_of(&r);
        assert_eq!(r.status, 200, "{kind}: {body}");
        assert_eq!(
            (body["applied"].as_i64(), body["duplicates"].as_i64()),
            (Some(0), Some(1)),
            "{kind}: {body}"
        );
        assert_eq!(
            db.count(&format!(
                "from webhook_events where event_id = 'stripe:{id}'"
            )),
            1
        );
    }
    // no money booked, no month counted, the checkout as it was
    assert_eq!(db.count("from payment_events"), 0);
    assert_eq!(
        db.column("select months from checkouts where id = 'ck_sca'"),
        months
    );
    assert_eq!(
        db.count("from checkouts where status = 'approved' and recurring_ended is null"),
        1
    );
    // the page's address is in the event, and in no table
    assert!(db.tables_holding("test_secretsecretsecret").is_empty());
}

#[test]
fn a_renewal_paid_after_the_issuers_request_is_credited_once_whatever_arrives_twice() {
    let (_key, hash) = crate::payments::new_issue_key();
    let (svc, db, _) = server(vec![]);
    checkout(&db, &hash, true, None);
    let ask_for_payer = signed(
        "evt_ask",
        "invoice.payment_action_required",
        &open_invoice(),
    );
    assert_eq!(ready(svc.handle(ask_for_payer, T0)).status, 200);
    let paid = json!({"id": "in_1", "object": "invoice", "status": "paid", "amount_paid": 599,
                      "currency": "eur", "billing_reason": "subscription_cycle",
                      "parent": {"subscription_details": {"subscription": "sub_1", "metadata": {"provider_ref": REF}}}});
    // two event ids for one invoice: the provider sent it twice
    for (id, at) in [("evt_paid1", T0 + 120), ("evt_paid2", T0 + 180)] {
        let r = ready(svc.handle(
            event(id, "invoice.paid", &paid, at - 5, at, "whsec_routes"),
            at,
        ));
        assert_eq!(r.status, 200, "{id}: {}", body_of(&r));
    }
    assert_eq!(
        db.count("from payment_events where kind = 'paid' and provider_ref = 'in_1'"),
        1,
        "one month booked once for one invoice"
    );
    assert_eq!(
        db.column("select months from checkouts where id = 'ck_sca'")[0].as_deref(),
        Some("2"),
        "one month more, once"
    );
}

#[test]
fn a_wrong_a_foreign_and_a_stale_signature_apply_nothing() {
    let (_key, hash) = crate::payments::new_issue_key();
    let (svc, db, _) = server(vec![]);
    checkout(&db, &hash, true, None);
    let object = open_invoice();
    let kind = "invoice.payment_action_required";
    // signed with another endpoint's secret
    let foreign = event("evt_f", kind, &object, T0 - 5, T0, "whsec_someone_else");
    // signed, then changed on the way
    let mut tampered = event("evt_t", kind, &object, T0 - 5, T0, "whsec_routes");
    tampered.body.push(b' ');
    // a signature made 301 s ago: outside the tolerance
    let stale = event("evt_s", kind, &object, T0 - 5, T0 - 301, "whsec_routes");
    for (what, req) in [("foreign", foreign), ("tampered", tampered)] {
        let r = ready(svc.handle(req, T0));
        let body = body_of(&r);
        assert!(matches!(r.status, 400 | 401), "{what}: {} {body}", r.status);
        assert_eq!(body["error"], "bad_signature", "{what}: {body}");
    }
    let r = ready(svc.handle(stale, T0));
    let body = body_of(&r);
    assert_eq!(
        (r.status, body["error"].as_str()),
        (400, Some("stale_event")),
        "{body}"
    );
    assert_eq!(db.count("from webhook_events"), 0, "no event was noted");
    assert_eq!(db.count("from payment_events"), 0);
    assert_eq!(
        db.count("from provider_objects where object_id = 'in_1'"),
        0,
        "nothing was linked"
    );
}

#[test]
fn an_old_event_replayed_with_a_fresh_signature_is_counted_stale_and_applies_nothing() {
    let (_key, hash) = crate::payments::new_issue_key();
    let (svc, db, _) = server(vec![]);
    checkout(&db, &hash, true, None);
    let old = event(
        "evt_old",
        "invoice.payment_action_required",
        &open_invoice(),
        T0 - 7 * 86_400 - 1,
        T0,
        "whsec_routes",
    );
    let r = ready(svc.handle(old, T0));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert_eq!(
        (body["stale"].as_i64(), body["applied"].as_i64()),
        (Some(1), Some(0)),
        "{body}"
    );
    assert_eq!(db.count("from webhook_events"), 0);
    assert_eq!(db.count("from payment_events"), 0);
}

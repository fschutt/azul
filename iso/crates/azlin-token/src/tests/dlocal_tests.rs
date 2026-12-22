//! dLocal: its hosted checkout in the payer's own currency, every request signed, the payer's
//! identity in the one request whose API wants it and nowhere else, notifications verified and
//! read without the payer's details.

use std::collections::VecDeque;
use std::sync::Mutex;

use azlin_proto::acme::{AcmeHttp, BoxFut, HttpRequest, Reply};
use serde_json::{json, Value};

use crate::providers::dlocal::{self, DLocal};
use crate::providers::{
    AdapterError, Checkout, Mode, OutcomeKind, Payer, ProviderAdapter, Reversal, Secrets,
    SessionRequest, Surface, SurfaceKind, WebhookError,
};
use crate::tests::ready;
use crate::Request;

/// 2026-10-06 03:00 UTC.
const T: i64 = 1_791_255_600;
const REF: &str = "pr_abcdefghijklmnopqrstuvwxyz";

/// `(method, url, body, headers)`.
type Sent = (String, String, String, Vec<(String, String)>);

#[derive(Default)]
struct Recorder {
    answers: Mutex<VecDeque<(u16, Value)>>,
    seen: Mutex<Vec<Sent>>,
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
        let body = String::from_utf8_lossy(req.body.as_deref().unwrap_or_default()).into_owned();
        let headers = req
            .headers
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        self.seen.lock().unwrap().push((
            req.method.to_string(),
            req.url.to_string(),
            body,
            headers,
        ));
        let (status, answer) = self
            .answers
            .lock()
            .unwrap()
            .pop_front()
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

fn header(h: &[(String, String)], name: &str) -> String {
    h.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.clone())
        .unwrap_or_default()
}

pub(crate) fn dlocal_keys() -> Secrets {
    Secrets {
        id: "dlocal".into(),
        mode: Mode::Test,
        secret_key: "dlocal-secret".into(),
        webhook_secrets: vec!["dlocal-secret".into()],
        public: None,
        api_base: None,
        fields_page: None,
        test_clocks: false,
        methods: vec!["pix".into()],
        login: Some("dlocal-login".into()),
        trans_key: Some("dlocal-trans".into()),
        timeout_secs: None,
        page_hosts: Vec::new(),
        jws_key: None,
        jws_kid: None,
        notify_key: None,
        notify_fingerprint: None,
    }
}

/// The payer's identity as the app asks it for a Pix through dLocal (its documented test CPF).
pub(crate) fn payer() -> Payer {
    Payer {
        name: Some("Ana Testpagadora".into()),
        email: Some("ana.d37@example.test".into()),
        national_id: Some("53033315550".into()),
        tax_id: None,
        phone: None,
    }
}

fn request(payer: Option<&Payer>) -> SessionRequest<'_> {
    SessionRequest {
        provider_ref: REF,
        key: None,
        method: "pix",
        provider_type: "PQ",
        convert: false,
        surface: SurfaceKind::Browser,
        amount_cents: 34_290,
        currency: "BRL",
        description: "Azlin Storage 1TB, 12 months",
        recurring: false,
        free_days: 0,
        success_url: "https://pay.azlin.io/return/ok",
        cancel_url: "https://pay.azlin.io/return/cancel",
        expires_at: T + 3600,
        locale: None,
        now: T,
        country: "BR",
        payer,
    }
}

fn adapter() -> DLocal {
    DLocal::new("dlocal", dlocal::SANDBOX_API)
}

#[test]
fn a_dlocal_payment_is_signed_and_carries_the_payer_only_in_its_one_request() {
    let http = Recorder::answering(vec![(
        200,
        json!({"id": "D-4-pq1", "status": "PENDING",
        "redirect_url": "https://sandbox.dlocal.com/collect/pay/pay/M-1"}),
    )]);
    let p = payer();
    let s = ready(adapter().create_session(&http, &dlocal_keys(), &request(Some(&p))))
        .expect("a session");
    assert_eq!(s.session_id, "D-4-pq1");
    assert_eq!(
        s.surface,
        Surface::Browser {
            url: "https://sandbox.dlocal.com/collect/pay/pay/M-1".into()
        }
    );
    assert!(s.objects.contains(&"D-4-pq1".to_string()));
    let seen = http.seen();
    assert_eq!(seen.len(), 1);
    let (method, url, body, headers) = &seen[0];
    assert_eq!(
        (method.as_str(), url.as_str()),
        ("POST", "https://sandbox.dlocal.com/payments")
    );
    assert_eq!(header(headers, "X-Login"), "dlocal-login");
    assert_eq!(header(headers, "X-Trans-Key"), "dlocal-trans");
    assert_eq!(header(headers, "X-Version"), "2.1");
    let date = header(headers, "X-Date");
    assert_eq!(date, "2026-10-06T03:00:00.000Z");
    let want = format!(
        "V2-HMAC-SHA256, Signature: {}",
        dlocal::signature("dlocal-secret", "dlocal-login", &date, body.as_bytes())
    );
    assert_eq!(header(headers, "Authorization"), want);
    assert!(
        body.contains("\"amount\":342.90") || body.contains("\"amount\":342.9"),
        "the exact decimal: {body}"
    );
    let j: Value = serde_json::from_str(body).expect("JSON");
    assert_eq!(j["currency"], "BRL");
    assert_eq!(j["country"], "BR");
    assert_eq!(j["payment_method_id"], "PQ");
    assert_eq!(j["payment_method_flow"], "REDIRECT");
    assert_eq!(j["order_id"], REF);
    assert_eq!(j["callback_url"], "https://pay.azlin.io/return/ok");
    assert_eq!(
        j["payer"],
        json!({"name": "Ana Testpagadora", "email": "ana.d37@example.test", "document": "53033315550"})
    );
    // what comes back and a payer's Debug name nothing of the payer
    let shown = format!("{s:?}{p:?}");
    assert!(
        !shown.contains("Ana") && !shown.contains("example.test") && !shown.contains("53033315550"),
        "{shown}"
    );
}

#[test]
fn a_dlocal_route_makes_no_request_without_the_payer_s_identity() {
    let http = Recorder::answering(vec![]);
    let err = ready(adapter().create_session(&http, &dlocal_keys(), &request(None)))
        .expect_err("refused");
    assert!(matches!(err, AdapterError::Unsupported(_)), "{err}");
    assert!(http.seen().is_empty());
}

/// A notification as dLocal posts it: the payment object, the payer included, signed with our
/// login, its date and our secret.
fn notification(object: &Value, date: &str) -> Request {
    let body = serde_json::to_vec(object).unwrap();
    let sig = dlocal::signature("dlocal-secret", "dlocal-login", date, &body);
    Request {
        method: "POST".into(),
        path: "/v1/webhook/dlocal".into(),
        query: None,
        headers: vec![
            ("X-Date".into(), date.into()),
            (
                "Authorization".into(),
                format!("V2-HMAC-SHA256, Signature: {sig}"),
            ),
        ],
        body,
        client_ip: None,
    }
}

pub(crate) fn paid(order_id: &str) -> Value {
    json!({"id": "D-4-pq1", "amount": 342.90, "status": "PAID", "status_detail": "The payment was paid.",
           "status_code": "200", "currency": "BRL", "country": "BR", "payment_method_id": "PQ",
           "payment_method_type": "BANK_TRANSFER", "payment_method_flow": "REDIRECT",
           "payer": {"name": "Ana Testpagadora", "email": "ana.d37@example.test", "document": "53033315550",
                     "user_reference": "u1"},
           "order_id": order_id, "created_date": "2026-10-06T02:59:00.000+0000"})
}

#[test]
fn a_dlocal_notification_counts_only_when_signed_and_keeps_nothing_of_the_payer() {
    let a = adapter();
    let v = a
        .verify_webhook(
            &notification(&paid(REF), "2026-10-06T03:00:00.000Z"),
            &dlocal_keys(),
            T,
        )
        .expect("verifies");
    let ev = v.events.first().expect("one event");
    let shown = format!("{ev:?}");
    assert!(
        !shown.contains("Ana") && !shown.contains("example.test") && !shown.contains("53033315550"),
        "{shown}"
    );
    assert_eq!(ev.id, "D-4-pq1.PAID");
    assert_eq!(
        ev.created_at, T,
        "the time of this delivery, which dLocal retries for days"
    );
    assert_eq!(
        (ev.amount_cents, ev.currency.as_deref()),
        (Some(34_290), Some("BRL"))
    );
    assert_eq!(ev.provider_ref.as_deref(), Some(REF));
    assert_eq!(
        a.map(ev).expect("an outcome").kind,
        OutcomeKind::Paid { period: None }
    );
    let mut forged = notification(&paid(REF), "2026-10-06T03:00:00.000Z");
    forged.body = serde_json::to_vec(&json!({"id": "D-4-pq1", "status": "PAID", "amount": 0.01, "currency": "BRL", "order_id": REF})).unwrap();
    assert_eq!(
        a.verify_webhook(&forged, &dlocal_keys(), T).err(),
        Some(WebhookError::BadSignature)
    );
}

#[test]
fn dlocal_s_statuses_map_to_what_the_payment_side_records() {
    let a = adapter();
    let kind = |status: &str| {
        let mut o = paid(REF);
        o["status"] = json!(status);
        let v = a
            .verify_webhook(
                &notification(&o, "2026-10-06T03:00:00.000Z"),
                &dlocal_keys(),
                T,
            )
            .expect("verifies");
        a.map(&v.events[0]).map(|o| o.kind)
    };
    assert_eq!(kind("PENDING"), Some(OutcomeKind::Pending));
    assert!(matches!(
        kind("REJECTED"),
        Some(OutcomeKind::Declined { .. })
    ));
    assert!(matches!(
        kind("CANCELLED"),
        Some(OutcomeKind::Declined { .. })
    ));
    assert_eq!(kind("EXPIRED"), Some(OutcomeKind::Expired));
    let refund = json!({"id": "REF42342", "payment_id": "D-4-pq1", "status": "SUCCESS", "status_code": 200,
                        "amount": 100.00, "currency": "BRL", "amount_refunded": 100.00});
    let v = a
        .verify_webhook(
            &notification(&refund, "2026-10-06T03:00:00.000Z"),
            &dlocal_keys(),
            T,
        )
        .expect("verifies");
    let o = a.map(&v.events[0]).expect("a refund");
    assert_eq!(o.kind, OutcomeKind::Reversal(Reversal::Refund));
    assert_eq!(o.key.as_deref(), Some("REF42342"));
    assert_eq!(o.amount_cents, Some(10_000));
    assert!(
        o.objects.contains(&"D-4-pq1".to_string()),
        "found through its payment"
    );
}

#[test]
fn a_dlocal_refund_and_a_read_back_are_signed_requests() {
    let http = Recorder::answering(vec![
        (
            200,
            json!({"id": "REF1", "payment_id": "D-4-pq1", "status": "PENDING", "amount": 100.00, "currency": "BRL"}),
        ),
        (
            200,
            json!({"id": "D-4-pq1", "status": "PAID", "amount": 342.90, "currency": "BRL", "order_id": REF}),
        ),
    ]);
    let a = adapter();
    let c = Checkout {
        provider_ref: REF.into(),
        currency: "BRL".into(),
        ..Checkout::default()
    };
    ready(a.refund(&http, &dlocal_keys(), &c, "D-4-pq1", 10_000, T)).expect("refunded");
    let ev = ready(a.fetch(&http, &dlocal_keys(), "D-4-pq1", T)).expect("read back");
    assert_eq!(ev.kind, "payment.PAID");
    assert_eq!(ev.provider_ref.as_deref(), Some(REF));
    let seen = http.seen();
    let (method, url, body, headers) = &seen[0];
    assert_eq!(
        (method.as_str(), url.as_str()),
        ("POST", "https://sandbox.dlocal.com/refunds")
    );
    let j: Value = serde_json::from_str(body).expect("JSON");
    assert_eq!(
        (j["payment_id"].as_str(), j["currency"].as_str()),
        (Some("D-4-pq1"), Some("BRL"))
    );
    assert!(
        body.contains("\"amount\":100.00")
            || body.contains("\"amount\":100.0")
            || body.contains("\"amount\":100"),
        "{body}"
    );
    assert!(header(headers, "Authorization").starts_with("V2-HMAC-SHA256, Signature: "));
    let (method, url, body, headers) = &seen[1];
    assert_eq!(
        (method.as_str(), url.as_str(), body.as_str()),
        ("GET", "https://sandbox.dlocal.com/payments/D-4-pq1", "")
    );
    let date = header(headers, "X-Date");
    let want = format!(
        "V2-HMAC-SHA256, Signature: {}",
        dlocal::signature("dlocal-secret", "dlocal-login", &date, b"")
    );
    assert_eq!(header(headers, "Authorization"), want);
}

#[test]
fn dlocal_charges_no_later_period_by_itself_and_shows_its_page_in_the_browser_only() {
    let a = adapter();
    assert!(!a.recurs(), "a monthly plan is not offered through it");
    assert!(a.can_show(SurfaceKind::Browser));
    assert!(
        !a.can_show(SurfaceKind::Page) && !a.can_show(SurfaceKind::Fields),
        "dLocal's pages may not be framed"
    );
    assert_eq!(a.routes_of(), Some("dlocal"));
}

/// TESTREVIEW27 (dlocal_tests.rs:238): the date is signed. A notification whose `X-Date` is
/// moved while its signature stays is refused; one without its date or its signature too.
#[test]
fn a_dlocal_notification_with_its_date_moved_is_refused() {
    let a = adapter();
    let signed = notification(&paid(REF), "2026-10-06T03:00:00.000Z");
    let mut moved = signed.clone();
    for (k, v) in moved.headers.iter_mut() {
        if k == "X-Date" {
            *v = "2026-10-06T05:00:00.000Z".into();
        }
    }
    assert_eq!(
        a.verify_webhook(&moved, &dlocal_keys(), T).err(),
        Some(WebhookError::BadSignature)
    );
    for drop in ["X-Date", "Authorization"] {
        let mut without = signed.clone();
        without.headers.retain(|(k, _)| k != drop);
        assert!(
            a.verify_webhook(&without, &dlocal_keys(), T).is_err(),
            "without {drop}"
        );
    }
}

//! KOMOJU: its hosted page in yen, requests with Basic authentication, the pinned version and an
//! idempotency key, no payer identity in any of them, webhooks signed with the hex HMAC of the
//! body, and the payment's statuses as the payment side's outcomes.

use std::collections::VecDeque;
use std::sync::Mutex;

use azlin_proto::acme::{AcmeHttp, BoxFut, HttpRequest, Reply};
use serde_json::{json, Value};

use crate::providers::komoju::{self, Komoju};
use crate::providers::{
    AdapterError, Checkout, Mode, OutcomeKind, ProviderAdapter, Reversal, Secrets, SessionRequest,
    Surface, SurfaceKind, WebhookError,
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

pub(crate) fn komoju_keys() -> Secrets {
    Secrets {
        id: "komoju".into(),
        mode: Mode::Test,
        secret_key: "komoju-secret".into(),
        webhook_secrets: vec!["komoju-webhook".into()],
        public: None,
        api_base: None,
        fields_page: None,
        test_clocks: false,
        methods: vec!["konbini".into(), "paypay".into()],
        login: None,
        trans_key: None,
        timeout_secs: None,
        page_hosts: Vec::new(),
        jws_key: None,
        jws_kid: None,
        notify_key: None,
        notify_fingerprint: None,
    }
}

fn adapter() -> Komoju {
    Komoju::new("komoju", komoju::API)
}

fn konbini() -> SessionRequest<'static> {
    SessionRequest {
        provider_ref: REF,
        key: None,
        method: "konbini",
        provider_type: "konbini",
        convert: false,
        surface: SurfaceKind::Browser,
        amount_cents: 8900,
        currency: "JPY",
        description: "Azlin Storage 1TB, 12 months",
        recurring: false,
        free_days: 0,
        success_url: "https://pay.azlin.io/return/ok",
        cancel_url: "https://pay.azlin.io/return/cancel",
        expires_at: T + 3600,
        locale: None,
        now: T,
        country: "JP",
        payer: None,
    }
}

#[test]
fn a_konbini_session_names_the_yen_the_method_and_our_reference_and_nothing_of_the_payer() {
    let http = Recorder::answering(vec![(
        200,
        json!({"id": "sess_1", "status": "pending", "session_url": "https://komoju.com/sessions/sess_1"}),
    )]);
    let s = ready(adapter().create_session(&http, &komoju_keys(), &konbini())).expect("a session");
    assert!(
        matches!(&s.surface, Surface::Browser { url } if url == "https://komoju.com/sessions/sess_1"),
        "{:?}",
        s.surface
    );
    let sent = http.seen();
    let (method, url, body, headers) = &sent[0];
    assert_eq!(
        (method.as_str(), url.as_str()),
        ("POST", "https://komoju.com/api/v1/sessions")
    );
    assert_eq!(
        header(headers, "Authorization"),
        format!("Basic {}", azlin_proto::b64(b"komoju-secret:"))
    );
    assert_eq!(header(headers, "X-KOMOJU-API-VERSION"), komoju::VERSION);
    assert_eq!(
        header(headers, "X-KOMOJU-IDEMPOTENCY"),
        format!("{REF}/session"),
        "a retried POST is one session"
    );
    let b: Value = serde_json::from_str(body).unwrap();
    assert_eq!(
        (b["amount"].as_i64(), b["currency"].as_str()),
        (Some(8900), Some("JPY")),
        "yen have no minor unit"
    );
    assert_eq!(b["payment_types"], json!(["konbini"]));
    assert_eq!(b["external_order_num"], REF);
    assert!(
        b.get("email").is_none() && b.get("customer").is_none(),
        "KOMOJU's page asks the payer: {b}"
    );
    // the browser only
    let page = SessionRequest {
        surface: SurfaceKind::Page,
        ..konbini()
    };
    assert!(matches!(
        ready(adapter().create_session(&http, &komoju_keys(), &page)),
        Err(AdapterError::Unsupported(_))
    ));
}

fn hook(body: &Value, secret: &str) -> Request {
    let bytes = serde_json::to_vec(body).unwrap();
    Request {
        method: "POST".into(),
        path: "/v1/webhook/komoju".into(),
        query: None,
        headers: vec![(
            "X-Komoju-Signature".into(),
            komoju::signature(secret, &bytes),
        )],
        body: bytes,
        client_ip: None,
    }
}

fn payment_event(kind: &str, status: &str) -> Value {
    json!({"id": "evt_1", "type": kind, "resource": "event", "created_at": "2026-10-06T03:00:00Z",
           "data": {"id": "pay_1", "resource": "payment", "status": status, "amount": 8900, "currency": "JPY",
                    "external_order_num": REF, "session": "sess_1", "metadata": {"provider_ref": REF},
                    "customer": {"email": "taro@example.test", "name": "Taro Test"},
                    "payment_details": {"type": "konbini", "email": "taro@example.test", "phone": "09012345678"},
                    "refunds": []}})
}

#[test]
fn a_webhook_verifies_by_the_hex_hmac_of_its_body_and_reads_nothing_of_the_payer() {
    let v = adapter()
        .verify_webhook(
            &hook(
                &payment_event("payment.captured", "captured"),
                "komoju-webhook",
            ),
            &komoju_keys(),
            T,
        )
        .expect("verified");
    let ev = &v.events[0];
    assert_eq!(
        (
            ev.kind.as_str(),
            ev.provider_ref.as_deref(),
            ev.amount_cents
        ),
        ("payment.captured", Some(REF), Some(8900))
    );
    assert!(
        ev.objects.contains(&"pay_1".to_string()) && ev.objects.contains(&"sess_1".to_string())
    );
    let read = format!("{ev:?}");
    for payer in ["taro@example.test", "Taro", "09012345678"] {
        assert!(!read.contains(payer), "{payer} was read");
    }
    let forged = hook(
        &payment_event("payment.captured", "captured"),
        "someone-else",
    );
    assert_eq!(
        adapter().verify_webhook(&forged, &komoju_keys(), T).err(),
        Some(WebhookError::BadSignature)
    );
    // the endpoint's ping changes nothing
    let ping = adapter()
        .verify_webhook(
            &hook(
                &json!({"id": "evt_p", "type": "ping", "resource": "event", "data": {}}),
                "komoju-webhook",
            ),
            &komoju_keys(),
            T,
        )
        .expect("ping");
    assert!(ping.events.is_empty());
}

#[test]
fn a_payment_s_statuses_are_the_payment_side_s_outcomes() {
    let outcome = |kind: &str, status: &str| {
        let v = adapter()
            .verify_webhook(
                &hook(&payment_event(kind, status), "komoju-webhook"),
                &komoju_keys(),
                T,
            )
            .unwrap();
        adapter().map(&v.events[0]).map(|o| o.kind)
    };
    assert_eq!(
        outcome("payment.captured", "captured"),
        Some(OutcomeKind::Paid { period: None })
    );
    assert_eq!(
        outcome("payment.authorized", "authorized"),
        Some(OutcomeKind::Pending),
        "a voucher waits for the cash"
    );
    assert_eq!(
        outcome("payment.expired", "expired"),
        Some(OutcomeKind::Expired)
    );
    assert_eq!(
        outcome("payment.cancelled", "cancelled"),
        Some(OutcomeKind::Declined {
            reason: "cancelled".into()
        })
    );
    let mut refunded = payment_event("payment.refund.created", "captured");
    refunded["data"]["refunds"] = json!([{"id": "ref_1", "amount": 8900}]);
    let v = adapter()
        .verify_webhook(&hook(&refunded, "komoju-webhook"), &komoju_keys(), T)
        .unwrap();
    let o = adapter().map(&v.events[0]).expect("a refund");
    assert_eq!(
        (o.kind, o.key.as_deref(), o.amount_cents),
        (
            OutcomeKind::Reversal(Reversal::Refund),
            Some("ref_1"),
            Some(8900)
        )
    );
}

#[test]
fn a_refund_names_the_captured_payment_and_is_one_request_however_often_it_is_asked() {
    let http = Recorder::answering(vec![
        (404, json!({"error": {"code": "not_found"}})),
        (
            200,
            json!({"id": "pay_1", "resource": "payment", "status": "captured", "amount": 8900, "currency": "JPY"}),
        ),
        (200, json!({"id": "pay_1", "status": "refunded"})),
    ]);
    let objects = vec!["sess_1".to_string(), "pay_1".to_string()];
    let target =
        ready(adapter().refund_target(&http, &komoju_keys(), None, &objects, T)).expect("one");
    assert_eq!(target.as_deref(), Some("pay_1"));
    let c = Checkout {
        provider_ref: REF.into(),
        currency: "JPY".into(),
        session_id: Some("sess_1".into()),
        mandate_ref: None,
        objects,
        recurring: false,
    };
    ready(adapter().refund(&http, &komoju_keys(), &c, "pay_1", 8900, T)).expect("refunded");
    let sent = http.seen();
    let (method, url, body, headers) = sent.last().unwrap();
    assert_eq!(
        (method.as_str(), url.as_str()),
        ("POST", "https://komoju.com/api/v1/payments/pay_1/refund")
    );
    assert_eq!(serde_json::from_str::<Value>(body).unwrap()["amount"], 8900);
    assert_eq!(
        header(headers, "X-KOMOJU-IDEMPOTENCY"),
        format!("{REF}/refund/pay_1/8900")
    );
}

/// TESTREVIEW27 (provider_tests.rs:375, existing: Komoju had no header case): a Komoju webhook
/// counts only with its whole signature under a secret of ours - a missing, empty or cut short
/// header, one of another secret, and one of another body are refused, each before anything is
/// read from the body. The provider's own form in capitals still counts.
#[test]
fn a_komoju_webhook_without_its_whole_signature_is_refused() {
    let body = payment_event("payment.captured", "captured");
    let good = hook(&body, "komoju-webhook");
    let signature = good
        .headers
        .iter()
        .find(|(k, _)| k == "X-Komoju-Signature")
        .map(|(_, v)| v.clone())
        .expect("signed");
    let with = |headers: Vec<(String, String)>| Request {
        headers,
        ..good.clone()
    };
    let header = |v: &str| vec![("X-Komoju-Signature".to_string(), v.to_string())];
    let other_body = hook(
        &payment_event("payment.captured", "refunded"),
        "komoju-webhook",
    );
    let cases = [
        ("no header", with(vec![])),
        ("an empty one", with(header(""))),
        ("cut short", with(header(&signature[..signature.len() / 2]))),
        ("another secret's", hook(&body, "not-our-secret")),
        ("another body's", with(other_body.headers.clone())),
    ];
    for (what, req) in cases {
        assert_eq!(
            adapter().verify_webhook(&req, &komoju_keys(), T).err(),
            Some(WebhookError::BadSignature),
            "{what}"
        );
    }
    let upper = with(header(&signature.to_ascii_uppercase()));
    assert!(
        adapter().verify_webhook(&upper, &komoju_keys(), T).is_ok(),
        "the same signature in capitals"
    );
    assert!(adapter().verify_webhook(&good, &komoju_keys(), T).is_ok());
}

/// K5 (TESTREVIEW27 komoju.rs:416): an event without a `created_at` that reads is malformed.
/// Before the fix it was dated now, always inside the replay window, so an old event replayed
/// counted as fresh.
#[test]
fn a_komoju_event_without_a_created_at_is_malformed() {
    for created in [None, Some(json!("yesterday")), Some(json!(17))] {
        let mut ev = payment_event("payment.captured", "captured");
        match &created {
            Some(v) => ev["created_at"] = v.clone(),
            None => {
                ev.as_object_mut().unwrap().remove("created_at");
            }
        }
        let r = adapter().verify_webhook(&hook(&ev, "komoju-webhook"), &komoju_keys(), T);
        assert!(
            matches!(r, Err(WebhookError::Malformed(_))),
            "K5: created_at {created:?} reads as now: {:?}",
            r.map(|v| v.events.len())
        );
    }
}

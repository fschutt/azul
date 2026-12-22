//! EBANX: its Payment Page in the payer's own currency, the payer's name and email in the one
//! request that wants them, notifications taken as a hint and read back from EBANX itself, and
//! nothing of the payer in what comes back.

use std::collections::VecDeque;
use std::sync::Mutex;

use azlin_proto::acme::{AcmeHttp, BoxFut, HttpRequest, Reply};
use serde_json::{json, Value};

use crate::providers::ebanx::{self, Ebanx};
use crate::providers::{
    AdapterError, Checkout, Mode, OutcomeKind, Payer, ProviderAdapter, Reversal, Rsa, Secrets,
    SessionRequest, Surface, SurfaceKind, WebhookError,
};
use crate::tests::ready;
use crate::Request;

/// 2026-10-06 03:00 UTC.
const T: i64 = 1_791_255_600;
const REF: &str = "pr_abcdefghijklmnopqrstuvwxyz";
const HASH: &str = "5ef6208cc0ae84cee0a3850148e1417a0a2e70495c6b2807";

/// `(method, url, body)`.
type Sent = (String, String, String);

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
        self.seen
            .lock()
            .unwrap()
            .push((req.method.to_string(), req.url.to_string(), body));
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

pub(crate) fn ebanx_keys() -> Secrets {
    Secrets {
        id: "ebanx".into(),
        mode: Mode::Test,
        secret_key: "ebanx-integration-key".into(),
        webhook_secrets: vec!["ebanx-hook-token".into()],
        public: None,
        api_base: None,
        fields_page: None,
        test_clocks: false,
        methods: vec!["pix".into()],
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

/// The payer's identity as the app asks it for a Pix through EBANX: its page asks the rest.
fn payer() -> Payer {
    Payer {
        name: Some("Ana Testpagadora".into()),
        email: Some("ana.d37@example.test".into()),
        ..Payer::default()
    }
}

fn request(payer: Option<&Payer>) -> SessionRequest<'_> {
    SessionRequest {
        provider_ref: REF,
        key: None,
        method: "pix",
        provider_type: "pix",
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

fn adapter() -> Ebanx {
    Ebanx::new("ebanx", ebanx::SANDBOX_API)
}

fn page_answer() -> Value {
    json!({"payment": {"hash": HASH, "country": "br", "merchant_payment_code": REF, "status": "OP",
                       "amount_ext_requested": "342.90", "currency_ext": "BRL"},
           "redirect_url": format!("https://sandbox.ebanxpay.com/checkout?hash={HASH}"),
           "status": "SUCCESS"})
}

#[test]
fn an_ebanx_payment_page_carries_the_payer_s_name_and_email_only_in_its_one_request() {
    let http = Recorder::answering(vec![(200, page_answer())]);
    let p = payer();
    let s = ready(adapter().create_session(&http, &ebanx_keys(), &request(Some(&p))))
        .expect("a session");
    assert_eq!(s.session_id, HASH);
    assert_eq!(
        s.surface,
        Surface::Browser {
            url: format!("https://sandbox.ebanxpay.com/checkout?hash={HASH}")
        }
    );
    assert!(s.objects.contains(&HASH.to_string()));
    let seen = http.seen();
    assert_eq!(seen.len(), 1);
    let (method, url, body) = &seen[0];
    assert_eq!(
        (method.as_str(), url.as_str()),
        ("POST", "https://sandbox.ebanxpay.com/ws/request")
    );
    assert!(
        body.contains("\"amount\":342.90"),
        "the exact decimal: {body}"
    );
    let j: Value = serde_json::from_str(body).expect("JSON");
    assert_eq!(j["integration_key"], "ebanx-integration-key");
    assert_eq!(
        (j["name"].as_str(), j["email"].as_str()),
        (Some("Ana Testpagadora"), Some("ana.d37@example.test"))
    );
    assert_eq!(j["country"], "br");
    assert_eq!(j["payment_type_code"], "pix");
    assert_eq!(j["currency_code"], "BRL");
    assert_eq!(j["merchant_payment_code"], REF);
    assert_eq!(j["redirect_url"], "https://pay.azlin.io/return/ok");
    assert!(
        j.get("document").is_none() && j.get("phone_number").is_none(),
        "its page asks those: {body}"
    );
    let shown = format!("{s:?}{p:?}");
    assert!(
        !shown.contains("Ana") && !shown.contains("example.test"),
        "{shown}"
    );
}

#[test]
fn an_ebanx_route_makes_no_request_without_the_payer_s_name_and_email() {
    let http = Recorder::answering(vec![]);
    let err =
        ready(adapter().create_session(&http, &ebanx_keys(), &request(None))).expect_err("refused");
    assert!(matches!(err, AdapterError::Unsupported(_)), "{err}");
    let half = Payer {
        name: Some("Ana Testpagadora".into()),
        ..Payer::default()
    };
    let err = ready(adapter().create_session(&http, &ebanx_keys(), &request(Some(&half))))
        .expect_err("refused");
    assert!(matches!(err, AdapterError::Unsupported(_)), "{err}");
    assert!(http.seen().is_empty());
}

#[test]
fn an_ebanx_error_is_its_code_and_never_its_message() {
    // EBANX answers an error with HTTP 200 and its own status; the message may repeat the payer
    let http = Recorder::answering(vec![(
        200,
        json!({"status": "ERROR", "status_code": "BP-R-4",
        "status_message": "Field email is invalid: ana.d37@example.test"}),
    )]);
    let p = payer();
    let err = ready(adapter().create_session(&http, &ebanx_keys(), &request(Some(&p))))
        .expect_err("refused");
    assert_eq!(
        err,
        AdapterError::Refused {
            status: 400,
            code: "BP-R-4".into()
        }
    );
    assert!(!err.to_string().contains("example.test"));
}

/// A notification as EBANX posts it to the URL set in its Merchant Area (with our token).
fn notification(token: Option<&str>, body: &str) -> Request {
    Request {
        method: "POST".into(),
        path: "/v1/webhook/ebanx".into(),
        query: token.map(|t| format!("token={t}")),
        headers: vec![(
            "Content-Type".into(),
            "application/x-www-form-urlencoded".into(),
        )],
        body: body.as_bytes().to_vec(),
        client_ip: None,
    }
}

#[test]
fn an_ebanx_notification_is_only_a_hint_to_read_the_payment_back() {
    let a = adapter();
    let body =
        format!("operation=payment_status_change&notification_type=update&hash_codes={HASH}%2Cb2");
    let v = a
        .verify_webhook(
            &notification(Some("ebanx-hook-token"), &body),
            &ebanx_keys(),
            T,
        )
        .expect("taken");
    assert!(
        v.events.is_empty(),
        "nothing is believed from the notification itself"
    );
    assert_eq!(v.hints, vec![HASH.to_string(), "b2".to_string()]);
    let cb = "operation=payment_status_change&notification_type=chargeback&hash_codes=b3";
    let v = a
        .verify_webhook(
            &notification(Some("ebanx-hook-token"), cb),
            &ebanx_keys(),
            T,
        )
        .expect("taken");
    assert_eq!(v.hints, vec!["chargeback:b3".to_string()]);
    // our token in the notification URL, or nothing is read at all
    for token in [None, Some("guess")] {
        assert_eq!(
            a.verify_webhook(&notification(token, &body), &ebanx_keys(), T)
                .err(),
            Some(WebhookError::BadSignature)
        );
    }
    let other = "operation=something_else&hash_codes=b2";
    assert!(matches!(
        a.verify_webhook(
            &notification(Some("ebanx-hook-token"), other),
            &ebanx_keys(),
            T
        ),
        Err(WebhookError::Malformed(_))
    ));
}

/// `/ws/query`'s answer for the Pix: confirmed, one refund confirmed and one only requested, and
/// the payer's details as EBANX keeps them.
pub(crate) fn queried(merchant_code: &str) -> Value {
    json!({"payment": {"hash": HASH, "country": "br", "merchant_payment_code": merchant_code, "status": "CO",
                       "amount_br": "342.90", "amount_ext": "342.90", "amount_ext_requested": "342.90",
                       "currency_ext": "BRL", "payment_type_code": "pix",
                       "refunds": [{"id": "77", "status": "CO", "amount_ext": "100.00"},
                                   {"id": "78", "status": "RE", "amount_ext": "50.00"}],
                       "customer": {"document": "85351346893", "email": "ana.d37@example.test",
                                    "name": "Ana Testpagadora", "phone_number": "5511955550000"}},
           "status": "SUCCESS"})
}

#[test]
fn an_ebanx_read_back_names_the_payment_and_its_refunds_and_nothing_of_the_payer() {
    let http = Recorder::answering(vec![(200, queried(REF))]);
    let events = ready(adapter().read_hint(&http, &ebanx_keys(), HASH, T)).expect("read back");
    let shown = format!("{events:?}");
    assert!(
        !shown.contains("Ana") && !shown.contains("example.test") && !shown.contains("85351346893"),
        "{shown}"
    );
    assert_eq!(
        events.len(),
        2,
        "the payment and its confirmed refund: {shown}"
    );
    let pay = &events[0];
    assert_eq!(
        (pay.id.as_str(), pay.kind.as_str()),
        (format!("{HASH}.CO").as_str(), "payment.CO")
    );
    assert_eq!(
        (pay.amount_cents, pay.currency.as_deref()),
        (Some(34_290), Some("BRL"))
    );
    assert_eq!(pay.provider_ref.as_deref(), Some(REF));
    assert_eq!(pay.created_at, T, "read now");
    let refund = &events[1];
    assert_eq!(refund.kind, "refund.CO");
    assert_eq!(refund.amount_cents, Some(10_000));
    assert_eq!(refund.payment.as_deref(), Some(HASH));
    let (method, url, body) = &http.seen()[0];
    assert_eq!(
        (method.as_str(), url.as_str()),
        ("POST", "https://sandbox.ebanxpay.com/ws/query")
    );
    let j: Value = serde_json::from_str(body).expect("JSON");
    assert_eq!(
        j,
        json!({"integration_key": "ebanx-integration-key", "hash": HASH})
    );
    // a chargeback hint reads the same payment and says what happened to it
    let http = Recorder::answering(vec![(200, queried(REF))]);
    let events = ready(adapter().read_hint(&http, &ebanx_keys(), &format!("chargeback:{HASH}"), T))
        .expect("read back");
    let o = adapter().map(&events[0]).expect("a chargeback");
    assert_eq!(o.kind, OutcomeKind::Reversal(Reversal::Chargeback));
    assert_eq!(o.key, Some(format!("cb.{HASH}")));
    assert_eq!(o.amount_cents, Some(34_290));
}

#[test]
fn ebanx_s_statuses_map_to_what_the_payment_side_records() {
    let a = adapter();
    let kind = |status: &str| {
        let mut q = queried(REF);
        q["payment"]["status"] = json!(status);
        q["payment"]["refunds"] = json!([]);
        let http = Recorder::answering(vec![(200, q)]);
        let events = ready(a.read_hint(&http, &ebanx_keys(), HASH, T)).expect("read back");
        a.map(&events[0]).map(|o| o.kind)
    };
    assert_eq!(kind("CO"), Some(OutcomeKind::Paid { period: None }));
    assert_eq!(kind("PE"), Some(OutcomeKind::Pending));
    assert!(matches!(kind("CA"), Some(OutcomeKind::Declined { .. })));
    assert_eq!(kind("OP"), None, "an open page is nothing yet");
    let http = Recorder::answering(vec![(200, queried(REF))]);
    let events = ready(a.read_hint(&http, &ebanx_keys(), HASH, T)).expect("read back");
    let o = a.map(&events[1]).expect("a refund");
    assert_eq!(o.kind, OutcomeKind::Reversal(Reversal::Refund));
    assert_eq!(o.key.as_deref(), Some("refund.77"));
    assert!(
        o.objects.contains(&HASH.to_string()),
        "found through its payment"
    );
}

#[test]
fn an_ebanx_refund_a_cancel_and_a_read_are_its_own_requests_with_the_key() {
    let http = Recorder::answering(vec![
        (
            200,
            json!({"payment": {"hash": HASH, "status": "CO", "refunds": [{"id": "79", "status": "RE"}]}, "status": "SUCCESS"}),
        ),
        (
            200,
            json!({"payment": {"hash": HASH, "status": "CA"}, "status": "SUCCESS"}),
        ),
        (200, queried(REF)),
    ]);
    let a = adapter();
    let c = Checkout {
        provider_ref: REF.into(),
        currency: "BRL".into(),
        ..Checkout::default()
    };
    ready(a.refund(&http, &ebanx_keys(), &c, HASH, 10_000, T)).expect("refunded");
    ready(a.expire_session(&http, &ebanx_keys(), HASH, T)).expect("cancelled");
    let ev = ready(a.fetch(&http, &ebanx_keys(), HASH, T)).expect("read back");
    assert_eq!(ev.kind, "payment.CO");
    let seen = http.seen();
    let urls: Vec<&str> = seen.iter().map(|(_, u, _)| u.as_str()).collect();
    assert_eq!(
        urls,
        vec![
            "https://sandbox.ebanxpay.com/ws/refund",
            "https://sandbox.ebanxpay.com/ws/cancel",
            "https://sandbox.ebanxpay.com/ws/query",
        ]
    );
    let refund: Value = serde_json::from_str(&seen[0].2).expect("JSON");
    assert_eq!(refund["operation"], "request");
    assert_eq!(refund["hash"], HASH);
    assert_eq!(refund["amount"], "100.00");
    assert_eq!(refund["integration_key"], "ebanx-integration-key");
    let cancel: Value = serde_json::from_str(&seen[1].2).expect("JSON");
    assert_eq!(
        cancel,
        json!({"integration_key": "ebanx-integration-key", "payment_hash": HASH})
    );
}

#[test]
fn ebanx_charges_no_later_period_by_itself_and_shows_its_page_in_the_browser_only() {
    let a = adapter();
    assert!(!a.recurs(), "a monthly plan is not offered through it");
    assert!(a.can_show(SurfaceKind::Browser));
    assert!(!a.can_show(SurfaceKind::Page) && !a.can_show(SurfaceKind::Fields));
    assert_eq!(a.routes_of(), Some("ebanx"));
}

#[test]
fn with_our_jws_key_a_request_is_signed_rs256_detached_and_carries_no_integration_key() {
    use std::sync::Arc;
    let keys = Secrets {
        jws_key: Some(azlin_proto::b64(crate::tests::rsa_vectors::JWS_KEY).into()),
        jws_kid: Some("sandbox-kid".into()),
        ..ebanx_keys()
    };
    /// Keeps the one request's body and headers.
    #[derive(Default)]
    struct Kept(std::sync::Mutex<Vec<(String, Vec<(String, String)>)>>);
    impl AcmeHttp for Kept {
        fn send<'a>(&'a self, req: HttpRequest<'a>) -> BoxFut<'a, Result<Reply, String>> {
            let body =
                String::from_utf8_lossy(req.body.as_deref().unwrap_or_default()).into_owned();
            self.0.lock().unwrap().push((
                body,
                req.headers
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.clone()))
                    .collect(),
            ));
            let answer = serde_json::to_vec(
                &json!({"status": "SUCCESS", "payment": {"hash": "h1", "status": "CO"}}),
            )
            .unwrap();
            Box::pin(async move {
                Ok(Reply {
                    status: 200,
                    headers: vec![],
                    body: answer,
                })
            })
        }
    }
    let http = Kept::default();
    let mut a = Ebanx::new("ebanx", ebanx::SANDBOX_API);
    a.use_rsa(Arc::new(crate::tests::TestRsa));
    ready(a.fetch(
        &http,
        &keys,
        "5ef6208cc0ae84cee0a3850148e1417a0a2e70495c6b2807",
        T,
    ))
    .ok();
    let (body, headers) = http.0.lock().unwrap()[0].clone();
    assert!(
        !body.contains("integration_key") && !body.contains("ebanx-integration-key"),
        "{body}"
    );
    let jws = header(&headers, "X-JWS-Signature");
    let (h, sig) = jws
        .split_once("..")
        .expect("BASE64URL(header)..BASE64URL(signature)");
    let decoded = String::from_utf8(azlin_proto::b64url_decode(h).unwrap()).unwrap();
    assert_eq!(
        decoded,
        r#"{"alg":"RS256","kid":"sandbox-kid","b64":false,"crit":["b64"]}"#
    );
    let want = ready(crate::tests::TestRsa.sign_sha256(
        crate::tests::rsa_vectors::JWS_KEY,
        format!("{h}.{body}").as_bytes(),
    ))
    .unwrap();
    assert_eq!(
        sig,
        azlin_proto::b64url(&want),
        "RS256 over the header and the exact body"
    );
    // a key without its id (or the other way round) is no setting
    let half = Secrets {
        jws_kid: None,
        ..keys
    };
    assert!(matches!(
        ready(a.fetch(&http, &half, "h1", T)),
        Err(AdapterError::Unsupported(_))
    ));
}

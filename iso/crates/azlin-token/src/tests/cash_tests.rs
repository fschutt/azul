//! Cash by post (CONTRACT cash v1): the activation code, the checkout that waits for the post,
//! the poll's answers, and the operator's activation through the provider's path.

use super::*;
use crate::asks::body_of;
use crate::tests::{post, ready, scripted, scripted_sent, Row};
use crate::Request;
use serde_json::{json, Value as J};

const T: i64 = 1_791_255_600;
const KEY: &[u8] = b"cash-key-for-tests";

fn config() -> CashConfig {
    CashConfig {
        key: String::from_utf8(KEY.to_vec()).expect("utf-8").into(),
        mail_to: MailTo {
            name: "Test Operator".into(),
            lines: vec!["Box 1".into(), "12345 Town".into(), "Germany".into()],
        },
    }
}

fn checkout_id() -> String {
    azlin_proto::random_id("ck_")
}

#[test]
fn an_activation_code_carries_its_checkout_amount_and_currency_under_a_mac() {
    let id = checkout_id();
    let code = activation_code(KEY, &id, 1188, "EUR").expect("a code");
    assert!(code.starts_with(CODE_PREFIX), "{code}");
    let blocks: Vec<&str> = code[CODE_PREFIX.len()..].split('-').collect();
    let (last, full) = blocks.split_last().expect("blocks");
    assert!(full.iter().all(|b| b.len() == 4), "{code}");
    assert!((1..=4).contains(&last.len()), "{code}");
    let alphabet = |c: char| c.is_ascii_uppercase() || ('2'..='7').contains(&c);
    assert!(blocks.concat().chars().all(alphabet), "base32: {code}");
    let a = parse_code(&code).expect("reads");
    assert_eq!(a.checkout_id, id);
    assert_eq!(a.amount_cents, 1188);
    assert_eq!(a.currency, "EUR");
    assert!(a.mac_ok(KEY), "{code}");
    assert!(!a.mac_ok(b"another server's key"), "{code}");
    assert_ne!(
        code,
        activation_code(KEY, &id, 1189, "EUR").expect("a code")
    );
}

#[test]
fn a_code_typed_by_hand_still_reads() {
    let id = checkout_id();
    let code = activation_code(KEY, &id, 4990, "EUR").expect("a code");
    let typed = code.to_ascii_lowercase().replace('-', " ");
    assert_eq!(parse_code(&typed), parse_code(&code));
    let misread = code.replace('O', "0").replace('I', "1").replace('B', "8");
    assert_eq!(parse_code(&misread), parse_code(&code));
    assert_eq!(parse_code("AZC2-AAAA"), Err(CodeError::Prefix));
    let short = &code[..code.len() - 5];
    assert_eq!(parse_code(short), Err(CodeError::Length), "{short}");
}

#[test]
fn a_code_with_one_character_changed_does_not_pass_its_mac() {
    let id = checkout_id();
    let code = activation_code(KEY, &id, 999, "EUR").expect("a code");
    for at in [CODE_PREFIX.len() + 2, code.len() / 2, code.len() - 3] {
        let mut chars: Vec<char> = code.chars().collect();
        if chars[at] == '-' {
            continue;
        }
        chars[at] = if chars[at] == 'Q' { 'R' } else { 'Q' };
        let changed: String = chars.into_iter().collect();
        let passes = parse_code(&changed).map(|a| a.mac_ok(KEY));
        assert_ne!(passes, Ok(true), "{changed}");
    }
}

#[test]
fn the_cash_settings_need_the_key_and_a_postal_address() {
    let address = r#"{"name": "Test Operator", "lines": ["Box 1", "12345 Town"]}"#;
    let both = CashConfig::from_parts(Some("k".into()), Some(address)).expect("reads");
    let both = both.expect("cash on");
    assert_eq!(both.key.expose(), "k");
    assert_eq!(both.mail_to.name, "Test Operator");
    assert_eq!(both.mail_to.lines, ["Box 1", "12345 Town"]);
    assert_eq!(CashConfig::from_parts(None, Some(address)), Ok(None));
    assert_eq!(CashConfig::from_parts(Some("k".into()), None), Ok(None));
    assert_eq!(
        CashConfig::from_parts(Some(String::new()), Some(address)),
        Ok(None)
    );
    let nameless = r#"{"name": "", "lines": ["Box 1"]}"#;
    assert!(CashConfig::from_parts(Some("k".into()), Some(nameless)).is_err());
    assert!(CashConfig::from_parts(Some("k".into()), Some("Box 1, Town")).is_err());
}

/// A checkout request for `method`.
fn checkout_body(method: &str) -> String {
    let (_, public) = azlin_proto::claim::generate();
    json!({
        "tier": "100GB", "method": method, "months": 12, "country": "DE",
        "shown": crate::price_tests::shown(1, 1499, "EUR"),
        "claim_key": azlin_proto::b64(&public),
    })
    .to_string()
}

#[test]
fn a_cash_checkout_waits_for_the_post_with_its_code_and_the_operator_s_address() {
    // the operator's signed ladder prices it
    let ladder = crate::price_tests::decided(1, 0);
    let answers = crate::price_tests::priced_answers(&[(ladder.clone(), true)]);
    let (svc, sent) = crate::price_tests::priced(answers);
    svc.cfg.lock().unwrap().cash = Some(config());
    let r = ready(svc.handle(post("/v1/checkout", &checkout_body("cash")), T));
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    assert_eq!(body["status"], AWAITING, "{body}");
    let tier = ladder.tier("100GB").expect("tier");
    let amount = tier.amount_cents("EUR", 12).expect("a yearly price");
    assert_eq!(body["amount_cents"], amount, "{body}");
    assert_eq!(body["currency"], "EUR", "{body}");
    let id = body["checkout_id"].as_str().unwrap_or("").to_string();
    let code = body["activation_code"].as_str().unwrap_or("");
    let a = parse_code(code).expect("a code that reads");
    assert_eq!(a.checkout_id, id, "{body}");
    assert_eq!(i64::from(a.amount_cents), amount, "{body}");
    assert!(a.mac_ok(KEY), "{body}");
    let mail_to = json!({"name": "Test Operator", "lines": ["Box 1", "12345 Town", "Germany"]});
    assert_eq!(body["mail_to"], mail_to, "{body}");
    let expires = azlin_proto::time::day_start(T) + EXPIRES_SECS.to_i64();
    let want = azlin_proto::time::rfc3339(expires);
    assert_eq!(body["expires_at"], want.as_str(), "{body}");
    assert!(body.get("pay_url").is_none(), "no provider page: {body}");
    // stored as waiting for cash, not as a provider's pending payment
    let sent = sent.lock().unwrap().clone();
    let insert = sent
        .iter()
        .find(|s| {
            let sql = s["sql"].as_str().unwrap_or("");
            sql.starts_with("insert into checkouts")
        })
        .cloned()
        .expect("the checkout is stored");
    let args = insert["args"].as_array().cloned().unwrap_or_default();
    let has = |v: &str| args.iter().any(|a| a["value"] == v);
    assert!(has(AWAITING) && has(METHOD), "{insert}");
    assert!(!has("pending"), "{insert}");
}

#[test]
fn a_server_without_cash_settings_takes_no_cash() {
    let (svc, seen) = scripted(vec![]);
    let r = ready(svc.handle(post("/v1/checkout", &checkout_body("cash")), T));
    let body = body_of(&r);
    assert_eq!(r.status, 400, "{body}");
    assert_eq!(body["error"], "cash_unavailable", "{body}");
    let seen = seen.lock().unwrap();
    let stored = seen
        .iter()
        .any(|s| s.contains("insert into checkouts") || s.contains("tax_evidence"));
    assert!(!stored, "{seen:#?}");
}

/// A cash checkout `id` in `status`, made on `T`'s day for EUR 11.88.
fn cash_row(id: &str, status: &str) -> Row {
    let (_, public) = azlin_proto::claim::generate();
    vec![
        ("claim_key", json!(crate::claim_key_tests::row(id, &public))),
        ("id", json!(id)),
        ("claim_key", json!(crate::claim_key_tests::row(id, &public))),
        ("status", json!(status)),
        ("tier", json!("100GB")),
        ("months", json!(12)),
        ("amount_cents", json!(1188)),
        ("method", json!(METHOD)),
        ("created_at", json!(azlin_proto::time::day_start(T))),
    ]
}

fn poll(svc: &crate::Service<crate::tests::Scripted>, id: &str, at: i64) -> J {
    let req = Request {
        method: "GET".into(),
        ..post(&format!("/v1/checkout/{id}"), "")
    };
    let r = ready(svc.handle(req, at));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    body
}

#[test]
fn the_poll_says_awaiting_cash_until_the_post_arrives_and_expired_after_60_days() {
    let id = checkout_id();
    let rows = || vec![("from checkouts where id", vec![cash_row(&id, AWAITING)])];
    let (svc, _) = scripted(rows());
    svc.cfg.lock().unwrap().cash = Some(config());
    let body = poll(&svc, &id, T + 20 * 86_400);
    assert_eq!(body["status"], AWAITING, "{body}");
    assert!(body["expires_at"].is_string(), "{body}");
    let code = body["activation_code"].as_str().unwrap_or("");
    assert_eq!(parse_code(code).map(|a| a.checkout_id), Ok(id.clone()));
    assert!(body.get("sealed_signup").is_none(), "{body}");
    // after the 60 days: expired, and so it stays
    let (svc, seen) = scripted(rows());
    svc.cfg.lock().unwrap().cash = Some(config());
    let body = poll(&svc, &id, T + 61 * 86_400);
    assert_eq!(body["status"], EXPIRED, "{body}");
    assert!(body.get("activation_code").is_none(), "{body}");
    let seen = seen.lock().unwrap();
    let marked = seen.iter().any(|s| s.contains("status = 'expired'"));
    assert!(marked, "{seen:#?}");
}

#[test]
fn a_rejected_cash_checkout_tells_why() {
    let id = checkout_id();
    let reason: Row = vec![("reason", json!("the envelope held EUR 5, not EUR 11.88"))];
    let (svc, _) = scripted(vec![
        ("from checkouts where id", vec![cash_row(&id, REJECTED)]),
        ("kind = 'cash_rejected'", vec![reason]),
    ]);
    let body = poll(&svc, &id, T + 86_400);
    assert_eq!(body["status"], REJECTED, "{body}");
    assert_eq!(body["reason"], "the envelope held EUR 5, not EUR 11.88");
}

/// The operator's `paid` event for checkout `id`: `received` cents, signed with `secret`.
fn paid_event(id: &str, received: i64, secret: &str) -> Request {
    let body = json!({
        "event": "paid", "event_id": format!("cash-{id}"), "created_at": T,
        "checkout_id": id, "amount_cents": received, "provider_ref": METHOD,
    })
    .to_string();
    let sig = crate::payments::webhook_signature(secret, body.as_bytes());
    Request {
        headers: vec![(crate::payments::SIGNATURE_HEADER.into(), sig)],
        ..post("/v1/webhook/provider", &body)
    }
}

#[test]
fn the_operator_s_paid_event_activates_a_cash_checkout_and_books_what_arrived() {
    let id = checkout_id();
    let (svc, seen, sent) = scripted_sent(vec![(
        "from checkouts where id",
        vec![cash_row(&id, AWAITING)],
    )]);
    svc.cfg.lock().unwrap().webhook_secret = Some("whsec_cash".into());
    let r = ready(svc.handle(paid_event(&id, 1000, "whsec_cash"), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let seen = seen.lock().unwrap().clone();
    let approved = seen.iter().any(|s| s.contains("status = 'approved'"));
    assert!(approved, "{seen:#?}");
    let sent = sent.lock().unwrap().clone();
    let paid = sent
        .iter()
        .find(|s| {
            let sql = s["sql"].as_str().unwrap_or("");
            sql.starts_with("insert into payment_events") && sql.contains("'paid'")
        })
        .cloned()
        .expect("a paid event");
    let amount = paid["args"][2]["value"].clone();
    assert_eq!(amount, "1000", "what arrived, not the price: {paid}");
}

#[test]
fn a_cash_checkout_past_its_60_days_is_not_activated() {
    let id = checkout_id();
    let (svc, seen) = scripted(vec![(
        "from checkouts where id",
        vec![cash_row(&id, AWAITING)],
    )]);
    svc.cfg.lock().unwrap().webhook_secret = Some("whsec_cash".into());
    let late = T + 61 * 86_400;
    let event = Request {
        ..paid_event(&id, 1188, "whsec_cash")
    };
    let body: J = serde_json::from_slice(&event.body).unwrap_or_default();
    let mut body = body;
    body["created_at"] = json!(late);
    let raw = body.to_string();
    let sig = crate::payments::webhook_signature("whsec_cash", raw.as_bytes());
    let event = Request {
        headers: vec![(crate::payments::SIGNATURE_HEADER.into(), sig)],
        ..post("/v1/webhook/provider", &raw)
    };
    let r = ready(svc.handle(event, late));
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "cash_expired");
    let seen = seen.lock().unwrap();
    let approved = seen.iter().any(|s| s.contains("status = 'approved'"));
    assert!(!approved, "{seen:#?}");
}

#[test]
fn the_activation_code_matches_the_contract_s_test_vector() {
    // computed apart from this code (Python: base64.b32encode, hmac, hashlib) for the app side
    // and the mock to check against: the id bytes 00 01 .. 0f, EUR 11.88, key "cash-key-for-tests"
    let id = "ck_aaaqeayeaudaocajbifqydiob4";
    let want = "AZC1-AAAQ-EAYE-AUDA-OCAJ-BIFQ-YDIO-B4AA-ABFE-IVKV-F3QG-5NDF-5KZK-SMTY-I";
    assert_eq!(activation_code(KEY, id, 1188, "EUR").as_deref(), Some(want));
    let a = parse_code(want).expect("reads");
    assert_eq!((a.checkout_id.as_str(), a.amount_cents), (id, 1188));
    assert!(a.mac_ok(KEY));
}

#[test]
fn the_tiers_name_cash_as_a_method_only_where_the_server_takes_it() {
    let methods = |svc: &crate::Service<crate::tests::Scripted>| {
        let req = Request {
            method: "GET".into(),
            ..post("/v1/tiers", "")
        };
        let body = body_of(&ready(svc.handle(req, T)));
        body["methods"].as_array().cloned().unwrap_or_default()
    };
    let (svc, _) = scripted(vec![]);
    assert!(!methods(&svc).contains(&json!(METHOD)), "no cash settings");
    svc.cfg.lock().unwrap().cash = Some(config());
    assert!(methods(&svc).contains(&json!(METHOD)));
}

/// TESTREVIEW27 (cash_tests.rs:267): the edge of the 60 days. A cash checkout paid a second
/// before its end is activated; at its end it is expired.
#[test]
fn a_cash_checkout_is_activated_until_the_last_second_of_its_60_days() {
    let id = checkout_id();
    let end = azlin_proto::time::day_start(T) + crate::cash::EXPIRES_SECS.to_i64();
    for (at, activated) in [(end - 1, true), (end, false)] {
        let (svc, seen) = scripted(vec![(
            "from checkouts where id",
            vec![cash_row(&id, AWAITING)],
        )]);
        svc.cfg.lock().unwrap().webhook_secret = Some("whsec_cash".into());
        let event = paid_event(&id, 1188, "whsec_cash");
        let mut body: J = serde_json::from_slice(&event.body).unwrap_or_default();
        body["created_at"] = json!(at);
        let raw = body.to_string();
        let sig = crate::payments::webhook_signature("whsec_cash", raw.as_bytes());
        let event = Request {
            headers: vec![(crate::payments::SIGNATURE_HEADER.into(), sig)],
            ..post("/v1/webhook/provider", &raw)
        };
        let r = ready(svc.handle(event, at));
        let approved = seen
            .lock()
            .unwrap()
            .iter()
            .any(|s| s.contains("status = 'approved'"));
        if activated {
            assert!(r.status < 300, "{at}: {}", body_of(&r));
            assert!(approved, "{at}: activated a second before its end");
        } else {
            assert_eq!(r.status, 409, "{at}: {}", body_of(&r));
            assert_eq!(body_of(&r)["error"], "cash_expired");
            assert!(!approved, "{at}: expired at its end");
        }
    }
}

/// K5 (TESTREVIEW27): a cash `paid` event says what arrived. One without an amount, or with 0
/// or less, is refused before anything is written. Before the fix `unwrap_or(0)` approved the
/// checkout and booked 0; a reversal without an amount booked 0 and, as a refund, left the
/// checkout paid.
#[test]
fn a_cash_paid_event_without_a_positive_amount_is_refused_and_approves_nothing() {
    let id = checkout_id();
    for amount in [None, Some(json!(0)), Some(json!(-500)), Some(json!("1000"))] {
        let (svc, seen) = scripted(vec![(
            "from checkouts where id",
            vec![cash_row(&id, AWAITING)],
        )]);
        svc.cfg.lock().unwrap().webhook_secret = Some("whsec_cash".into());
        let mut body = json!({
            "event": "paid", "event_id": format!("cash-{id}"), "created_at": T,
            "checkout_id": id, "provider_ref": METHOD,
        });
        if let Some(a) = &amount {
            body["amount_cents"] = a.clone();
        }
        let raw = body.to_string();
        let sig = crate::payments::webhook_signature("whsec_cash", raw.as_bytes());
        let event = Request {
            headers: vec![(crate::payments::SIGNATURE_HEADER.into(), sig)],
            ..post("/v1/webhook/provider", &raw)
        };
        let r = ready(svc.handle(event, T));
        assert!(
            (400..500).contains(&r.status),
            "K5: a cash paid event with amount {amount:?} is answered {}: {}",
            r.status,
            body_of(&r)
        );
        let seen = seen.lock().unwrap().clone();
        assert!(
            !seen.iter().any(|s| s.contains("status = 'approved'")),
            "K5: a cash checkout approved with amount {amount:?}: {seen:#?}"
        );
        assert!(
            !seen
                .iter()
                .any(|s| s.starts_with("insert into payment_events")),
            "K5: something was booked with amount {amount:?}: {seen:#?}"
        );
    }
}

//! The token server's API: tiers, a development sign-up, a checkout and its sealed sign-up, a
//! refresh.

use azul_storage::{config::DriveAuth, config::DriveLocation, Method};

use super::{bundle, header, json, quoted, Fake, Shared, TOKEN};
use crate::{
    claim::seal,
    token::{
        check_id, check_token_url, is_loopback_host, CheckoutStatus, CheckoutVia, IssueAnswer,
        OptionsQuery, TokenError, TokenServer,
    },
    ClaimKey, CloudError, DriveBundle,
};

/// An amount as a pair to compare: the cents and the currency's code.
fn money(price: Option<&azlin_contract::Cents>) -> Option<(u64, &str)> {
    price.map(|p| (p.amount, p.currency.as_str()))
}

/// azlin-token's price ladder (tiers.rs), as GET /v1/tiers answers.
const LADDER: &str = r#"{"tiers": [
    {"id": "100GB", "quota_bytes": 100000000000, "price_cents_month": 99,
     "price_cents_year": 990, "currency": "EUR", "first_month_free": true,
     "prepay_months": [1, 3, 6, 12, 24]},
    {"id": "1TB", "quota_bytes": 1000000000000, "price_cents_month": 499,
     "price_cents_year": 4990, "currency": "EUR", "first_month_free": true,
     "prepay_months": [1, 3, 6, 12, 24]},
    {"id": "12TB", "quota_bytes": 12000000000000, "price_cents_month": 3499,
     "price_cents_year": 34990, "currency": "EUR", "first_month_free": true,
     "prepay_months": [1, 3, 6, 12, 24]}],
  "methods": ["sepa", "bank_transfer", "prepaid", "voucher", "app_store", "card"],
  "legal": {"withdrawal_consent": "I agree that the service starts immediately."}}"#;

#[test]
fn the_tier_ladder_reads_with_its_prices() {
    let fake = Fake::new(|_, _| Ok(json(200, LADDER)));
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let tiers = server.tiers().unwrap();
    assert_eq!(tiers.tiers.len(), 3);
    let first = &tiers.tiers[0];
    assert_eq!(first.id, "100GB");
    assert_eq!(first.quota_text(), "100 GB");
    assert_eq!(money(first.price(false)), Some((99, "EUR")));
    assert_eq!(money(first.price(true)), Some((990, "EUR")));
    assert!(first.first_month_free);
    assert_eq!(tiers.tiers[1].quota_text(), "1 TB");
    assert_eq!(tiers.tiers[2].quota_text(), "12 TB");
    assert_eq!(money(tiers.tiers[2].price(false)), Some((3499, "EUR")));
    assert!(tiers.methods.contains(&"sepa".to_string()));
    assert!(tiers.withdrawal_consent.unwrap().contains("immediately"));
    let call = &fake.calls()[0];
    assert_eq!(call.method, Method::Get);
    assert_eq!(call.url, format!("{TOKEN}/v1/tiers"));
    assert_eq!(header(call, "authorization"), None);
}

/// The ladder's rows in zloty, as GET /v1/tiers?country=PL answers for a buyer in Poland.
const LADDER_PLN: &str = r#"{"tiers": [
    {"id": "100GB", "quota_bytes": 100000000000, "price_cents_month": 449,
     "price_cents_year": 4490, "currency": "PLN", "first_month_free": true,
     "prepay_months": [1, 3, 6, 12, 24]}],
  "methods": ["card"]}"#;

#[test]
fn the_tier_list_is_asked_for_in_the_buyers_country_and_priced_in_its_currency() {
    let fake = Fake::new(|_, _| Ok(json(200, LADDER_PLN)));
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let tiers = server.tiers_in(" pl ").unwrap();
    assert_eq!(tiers.tiers[0].currency.as_str(), "PLN");
    assert_eq!(money(tiers.tiers[0].price(false)), Some((449, "PLN")));
    let call = &fake.calls()[0];
    assert_eq!(call.method, Method::Get);
    assert_eq!(call.url, format!("{TOKEN}/v1/tiers?country=PL"));
    assert_eq!(header(call, "authorization"), None);
    let any = Fake::new(|_, _| Ok(json(200, LADDER)));
    let transport = Shared(any.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    server.tiers_in("").unwrap();
    assert_eq!(any.calls()[0].url, format!("{TOKEN}/v1/tiers"), "no country: the ladder as it is");
}

#[test]
fn a_ladder_without_prices_still_reads() {
    let fake = Fake::new(|_, _| {
        Ok(json(
            200,
            r#"{"tiers": [{"id": "100GB", "quota_bytes": 100000000000, "currency": "EUR",
                           "prepay_months": [1, 12]}]}"#,
        ))
    });
    let transport = Shared(fake);
    let tiers = TokenServer::new(TOKEN, &transport).unwrap().tiers().unwrap();
    assert_eq!(money(tiers.tiers[0].price(false)), None);
    assert_eq!(tiers.tiers[0].quota_text(), "100 GB");
}

#[test]
fn a_development_token_server_signs_up_a_test_drive() {
    let fake = Fake::new(|_, _| {
        Ok(json(
            201,
            &bundle("AKID1", "2026-10-08T21:15:00Z", "dt_f.0.aaa"),
        ))
    });
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let drive: DriveBundle = server.create_dev_drive("Test drive", "100GB").unwrap();
    assert_eq!(drive.drive_id(), "d_1");
    assert_eq!(drive.drive_token, "dt_f.0.aaa");
    assert_eq!(drive.credentials.access_key_id, "AKID1");
    assert_eq!(drive.quota_bytes, Some(100_000_000_000));
    match &drive.entry.location {
        DriveLocation::S3 { auth, bucket, .. } => {
            assert_eq!(bucket, "d-1");
            assert!(matches!(auth, DriveAuth::Azlin { drive_id, .. } if drive_id == "d_1"));
        }
        other => panic!("not an S3 drive: {other:?}"),
    }
    let call = &fake.calls()[0];
    assert_eq!(call.method, Method::Post);
    assert_eq!(call.url, format!("{TOKEN}/v1/drives"));
    assert_eq!(call.content_type, "application/json");
    let body: serde_json::Value = serde_json::from_slice(&call.body).unwrap();
    assert_eq!(body["name"], "Test drive");
    assert_eq!(body["tier"], "100GB");
    assert_eq!(header(call, "authorization"), None, "a sign-up has no drive token");
}

#[test]
fn a_production_token_server_refuses_test_drives_with_its_own_sentence() {
    let fake = Fake::new(|_, _| {
        Ok(json(
            404,
            r#"{"error": "not_found", "message": "signups go through /v1/checkout"}"#,
        ))
    });
    let transport = Shared(fake);
    let error = TokenServer::new(TOKEN, &transport)
        .unwrap()
        .create_dev_drive("Test drive", "100GB")
        .unwrap_err();
    assert!(error.is_checkout_only(), "{error:?}");
    match &error {
        TokenError::Refused {
            status,
            code,
            message,
        } => {
            assert_eq!(*status, 404);
            assert_eq!(code, "not_found");
            assert!(message.contains("checkout"));
        }
        other => panic!("not a refusal: {other:?}"),
    }
    assert!(error.to_string().contains("checkout"), "{error}");
}

#[test]
fn a_checkout_names_its_claim_key_and_its_status_opens_the_sealed_signup_every_time() {
    let claim = ClaimKey::generate().unwrap();
    let checkout = r#"{"checkout_id": "ck_1", "pay_url": "http://127.0.0.1:18081/v1/pay/ck_1",
        "tier": "100GB", "method": "sepa", "months": 12, "amount_cents": 990, "currency": "EUR",
        "first_month_free": true, "withdrawal_consent_required": true, "mock": true}"#;
    let sealed = seal(
        &claim.public_base64(),
        "ck_1",
        bundle("AKID1", "2026-10-08T21:15:00Z", "dt_f.0.aaa").as_bytes(),
    );
    let approved = format!(
        r#"{{"checkout_id": "ck_1", "status": "approved", "tier": "100GB", "months": 12,
             "amount_cents": 990, "sealed_signup": "{sealed}"}}"#
    );
    let answers = vec![
        json(201, checkout),
        json(
            200,
            r#"{"checkout_id": "ck_1", "status": "pending", "tier": "100GB", "months": 12,
                "amount_cents": 990}"#,
        ),
        json(200, &approved),
        // The token server keeps the sealed sign-up 30 days: a second poll opens it again.
        json(200, &approved),
        json(
            200,
            r#"{"checkout_id": "ck_2", "status": "declined", "tier": "100GB", "months": 1,
                "amount_cents": 99, "reason": "insufficient funds"}"#,
        ),
        json(
            200,
            r#"{"checkout_id": "ck_3", "status": "reversed", "tier": "100GB", "months": 1,
                "amount_cents": 99}"#,
        ),
    ];
    let fake = Fake::new(move |_, n| Ok(answers[n.min(answers.len() - 1)].clone()));
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();

    let started = server.checkout(&quoted("100GB", 12), "sepa", &claim, crate::token::CheckoutFor::NewDrive).unwrap();
    assert_eq!(started.checkout_id, "ck_1");
    assert_eq!(started.pay_url, "http://127.0.0.1:18081/v1/pay/ck_1");
    assert_eq!(money(Some(started.charge.cents())), Some((990, "EUR")));
    assert_eq!(started.months, 12);
    assert!(started.mock);
    let call = &fake.calls()[0];
    assert_eq!(call.method, Method::Post);
    assert_eq!(call.url, format!("{TOKEN}/v1/checkout"));
    let body: serde_json::Value = serde_json::from_slice(&call.body).unwrap();
    assert_eq!(body["tier"], "100GB");
    assert_eq!(body["months"], 12);
    assert_eq!(body["method"], "sepa");
    assert_eq!(
        body["shown"],
        serde_json::json!({"of": "list", "list": 7, "price": {"amount": 990, "currency": "EUR"}}),
        "the price that stood on the button"
    );
    // The public half of the claim key, never its secret. A suite 3 key goes as `claim_kem`, and
    // no X25519 key goes with it.
    assert_eq!(body["claim_kem"], claim.public_base64().as_str());
    assert!(body.get("claim_key").is_none(), "{body}");
    let sent = String::from_utf8_lossy(&call.body).into_owned();
    assert!(!sent.contains(claim.to_base64().as_str()), "{sent}");

    assert_eq!(
        server.checkout_status("ck_1", &claim).unwrap(),
        CheckoutStatus::Pending
    );
    for _ in 0..2 {
        match server.checkout_status("ck_1", &claim).unwrap() {
            CheckoutStatus::Approved(drive, _) => {
                assert_eq!(drive.drive_id(), "d_1");
                assert_eq!(drive.drive_token, "dt_f.0.aaa");
                assert_eq!(drive.credentials.access_key_id, "AKID1");
            }
            other => panic!("not approved with its drive: {other:?}"),
        }
    }
    assert_eq!(
        server.checkout_status("ck_2", &claim).unwrap(),
        CheckoutStatus::Declined(String::from("insufficient funds"))
    );
    // a reversed payment is its own answer, not a decline: the token server may put it back
    // (X-DELTA-MONEY5-1)
    assert!(matches!(
        server.checkout_status("ck_3", &claim).unwrap(),
        CheckoutStatus::Reversed(_)
    ));
    assert_eq!(fake.calls()[1].method, Method::Get);
    assert_eq!(fake.calls()[1].url, format!("{TOKEN}/v1/checkout/ck_1"));
}

#[test]
fn a_checkout_the_token_server_no_longer_has_is_gone() {
    let fake = Fake::new(|call, _| {
        Ok(if call.url.ends_with("/ck_old") {
            json(
                200,
                r#"{"checkout_id": "ck_old", "status": "expired", "tier": "100GB", "months": 1,
                    "amount_cents": 99}"#,
            )
        } else {
            json(
                404,
                r#"{"error": "no_such_checkout", "message": "unknown checkout"}"#,
            )
        })
    });
    let transport = Shared(fake);
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let claim = ClaimKey::generate().unwrap();
    assert!(matches!(
        server.checkout_status("ck_old", &claim).unwrap(),
        CheckoutStatus::Gone(_)
    ));
    match server.checkout_status("ck_nobody", &claim).unwrap() {
        CheckoutStatus::Gone(why) => assert!(why.contains("unknown checkout"), "{why}"),
        other => panic!("a 404 is a checkout that is gone, not {other:?}"),
    }
}

#[test]
fn an_approved_checkout_whose_signup_is_not_sealed_to_its_claim_key_is_refused() {
    let claim = ClaimKey::generate().unwrap();
    let other = ClaimKey::generate().unwrap();
    let signup = bundle("AKID1", "2026-10-08T21:15:00Z", "dt_f.0.aaa");
    let answers = vec![
        // A token server without claims: the plaintext sign-up, readable by anyone who knows
        // the checkout id - not taken: for this app the drive's hand-over is not there.
        format!(r#"{{"checkout_id": "ck_1", "status": "approved", "signup": {signup}}}"#),
        // Sealed to another checkout's key.
        format!(
            r#"{{"checkout_id": "ck_1", "status": "approved", "sealed_signup": "{}"}}"#,
            seal(&other.public_base64(), "ck_1", signup.as_bytes())
        ),
        // Sealed for another checkout.
        format!(
            r#"{{"checkout_id": "ck_1", "status": "approved", "sealed_signup": "{}"}}"#,
            seal(&claim.public_base64(), "ck_2", signup.as_bytes())
        ),
        // Opens, but holds no drive bundle.
        format!(
            r#"{{"checkout_id": "ck_1", "status": "approved", "sealed_signup": "{}"}}"#,
            seal(&claim.public_base64(), "ck_1", b"{}")
        ),
    ];
    let fake = Fake::new(move |_, n| Ok(json(200, &answers[n.min(answers.len() - 1)])));
    let transport = Shared(fake);
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    assert_eq!(
        server.checkout_status("ck_1", &claim).unwrap(),
        CheckoutStatus::HandoverGone
    );
    // Sealed to another key, sealed for another checkout: it does not OPEN - a strike.
    for case in 1..3 {
        assert!(
            matches!(
                server.checkout_status("ck_1", &claim),
                Ok(CheckoutStatus::Unopenable(_))
            ),
            "answer {case}"
        );
    }
    // Opens, and holds no drive bundle: it does not READ - never a strike (AZ-P6).
    assert!(
        matches!(
            server.checkout_status("ck_1", &claim),
            Ok(CheckoutStatus::Unreadable(_))
        ),
        "answer 3"
    );
}

#[test]
fn a_yearly_only_tier_is_read_with_its_periods_and_methods_and_without_a_monthly_price() {
    let fake = Fake::new(|_, _| {
        Ok(json(
            200,
            r#"{"tiers": [{"id": "12TB", "quota_bytes": 12000000000000,
                           "price_cents_month": null, "price_cents_year": 34990,
                           "currency": "EUR", "yearly_only": true, "methods": ["sepa", "card"],
                           "first_month_free": true, "prepay_months": [12, 24]}],
                "methods": ["sepa", "card", "cash"]}"#,
        ))
    });
    let transport = Shared(fake);
    let tiers = TokenServer::new(TOKEN, &transport).unwrap().tiers().unwrap();
    let tier = &tiers.tiers[0];
    assert!(tier.yearly_only);
    let months: Vec<u32> = tier.prepay.months().iter().map(|m| m.get()).collect();
    assert_eq!(months, [12, 24]);
    assert!(!tier.sells_monthly() && tier.sells_yearly());
    assert!(!tier.sells_months(1) && tier.sells_months(24));
    assert_eq!(money(tier.price(false)), None, "no monthly price to show");
    assert!(tier.takes("card") && !tier.takes("cash"), "cash is the server's, not this tier's");
}

#[test]
fn a_tier_list_that_is_not_the_contract_s_is_refused() {
    for answer in [
        // No periods: nothing could be ordered.
        r#"{"tiers": [{"id": "1TB", "quota_bytes": 1000000000000, "currency": "EUR",
                       "prepay_months": []}]}"#,
        // No size.
        r#"{"tiers": [{"id": "1TB", "quota_bytes": 0, "currency": "EUR",
                       "prepay_months": [1]}]}"#,
        r#"{"no": "tiers"}"#,
    ] {
        let fake = Fake::new(move |_, _| Ok(json(200, answer)));
        let transport = Shared(fake);
        let read = TokenServer::new(TOKEN, &transport).unwrap().tiers();
        assert!(matches!(read, Err(TokenError::Protocol(_))), "{answer}: {read:?}");
    }
}

#[test]
fn a_refresh_spends_the_drive_token_and_answers_the_next_one() {
    let fake = Fake::new(|call, _| {
        if header(call, "authorization") == Some("Bearer dt_f.0.aaa") {
            Ok(json(
                200,
                &bundle("AKID2", "2026-10-09T09:15:00Z", "dt_f.1.bbb"),
            ))
        } else {
            Ok(json(
                401,
                r#"{"error": "token_reuse", "message": "an old token was reused"}"#,
            ))
        }
    });
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let dir = azul_storage::testing::TempDir::new("azcloud-token-refresh");
    let shared = super::keyring_holding(&dir, "dt_f.0.aaa");
    let fresh = server.refresh(shared.spend("d_1").unwrap(), None).rotated().unwrap();
    assert_eq!(fresh.bundle().drive_token, "dt_f.1.bbb");
    assert_eq!(fresh.bundle().credentials.access_key_id, "AKID2");
    drop(fresh);
    let call = &fake.calls()[0];
    assert_eq!(call.method, Method::Post);
    assert_eq!(call.url, format!("{TOKEN}/v1/drives/d_1/credentials"));
    let old_dir = azul_storage::testing::TempDir::new("azcloud-token-refresh-old");
    let old = super::keyring_holding(&old_dir, "dt_f.0.old");
    assert!(matches!(
        server.refresh(old.spend("d_1").unwrap(), None).rotated(),
        Err(TokenError::SignIn(_))
    ));
    let blank_dir = azul_storage::testing::TempDir::new("azcloud-token-refresh-blank");
    let blank = super::keyring_holding(&blank_dir, "dt_f.0.aaa");
    let no_token = r#"{"drive_id": "d_1", "drive_token": " ", "access_key_id": "AKID1",
                       "secret_access_key": "s"}"#;
    blank
        .set(&azul_storage::config::keyring_key("d_1"), no_token)
        .unwrap();
    assert!(blank.spend("d_1").is_err(), "no token to spend");
    assert!(shared.spend(" ").is_err(), "no session of a blank drive");
}

#[test]
fn a_request_without_an_answer_is_a_connection_error() {
    let fake = Fake::new(|_, _| Err("connection refused".to_string()));
    let transport = Shared(fake);
    match TokenServer::new(TOKEN, &transport).unwrap().tiers() {
        Err(TokenError::Connect(why)) => assert!(why.contains("refused")),
        other => panic!("not a connection error: {other:?}"),
    }
}

#[test]
fn an_unencrypted_token_server_must_be_on_this_computer() {
    assert!(check_token_url("http://127.0.0.1:8081").is_ok());
    assert!(check_token_url("http://localhost:8081/").is_ok());
    assert!(check_token_url("http://[::1]:8081").is_ok());
    assert!(check_token_url("https://token.example").is_ok());
    assert!(matches!(
        check_token_url("http://token.example"),
        Err(TokenError::Config(_))
    ));
    assert!(check_token_url("ftp://127.0.0.1").is_err());
    assert!(check_token_url("").is_err());
    assert!(is_loopback_host("127.0.0.1"));
    assert!(is_loopback_host("[::1]"));
    assert!(!is_loopback_host("example.com"));
    let fake = Fake::new(|_, _| Ok(json(200, "{}")));
    let transport = Shared(fake);
    assert!(TokenServer::new("http://token.example", &transport).is_err());
}

#[test]
fn an_answer_that_is_no_bundle_is_a_protocol_error() {
    let fake = Fake::new(|_, _| Ok(json(201, r#"{"drive": {"id": "d_1"}}"#)));
    let transport = Shared(fake);
    assert!(matches!(
        TokenServer::new(TOKEN, &transport)
            .unwrap()
            .create_dev_drive("x", "100GB"),
        Err(TokenError::Protocol(_))
    ));
}

#[test]
fn a_named_refresh_tells_the_token_server_what_this_device_calls_the_drive() {
    let fake = Fake::new(|_, _| {
        Ok(json(
            200,
            &bundle("AKID2", "2026-10-09T09:15:00Z", "dt_f.1.bbb"),
        ))
    });
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let dir = azul_storage::testing::TempDir::new("azcloud-token-refresh-named");
    let shared = super::keyring_holding(&dir, "dt_f.0.aaa");
    let fresh = server
        .refresh(shared.spend("d_1").unwrap(), Some(" Ann's drive "))
        .rotated()
        .unwrap();
    assert_eq!(fresh.bundle().drive_token, "dt_f.1.bbb");
    let call = &fake.calls()[0];
    assert_eq!(call.url, format!("{TOKEN}/v1/drives/d_1/credentials"));
    assert_eq!(header(call, "authorization"), Some("Bearer dt_f.0.aaa"));
    let body: serde_json::Value = serde_json::from_slice(&call.body).unwrap();
    assert_eq!(body["name"], "Ann's drive");
}

#[test]
fn the_account_calls_go_to_the_drives_routes_with_this_devices_drive_token() {
    let fake = Fake::new(|call, _| {
        let url = call.url.as_str();
        Ok(match call.method {
            Method::Post if url.ends_with("/members") => json(
                201,
                r#"{"member": "m_laptop", "drive_token": "dt_m.0.joins"}"#,
            ),
            Method::Post if url.ends_with("/lockdown/cancel") => json(204, ""),
            Method::Post if url.ends_with("/restore") => json(
                202,
                r#"{"request_id": "rs_1", "status": "queued"}"#,
            ),
            Method::Get if url.ends_with("/restore/rs_1") => json(
                200,
                r#"{"request_id": "rs_1", "status": "done"}"#,
            ),
            Method::Get if url.ends_with("/v1/drives/d_1") => {
                json(200, r#"{"id": "d_1", "tier": "100GB"}"#)
            }
            _ => json(404, r#"{"error": "not_found"}"#),
        })
    });
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let member = server
        .add_member("d_1", "dt_f.0.aaa", Some("laptop"), &super::grant_key())
        .unwrap();
    assert_eq!(member["drive_token"], "dt_m.0.joins");
    assert_eq!(server.info("d_1", "dt_f.0.aaa").unwrap()["tier"], "100GB");
    assert_eq!(
        server
            .lockdown_cancel_signed("d_1", |m| Ok(format!("sig({})", m.len())))
            .unwrap(),
        serde_json::Value::Null,
        "an empty answer is no error"
    );
    let queued = server
        .restore("d_1", "dt_f.0.aaa", "docs/", "2026-10-08T09:00:00Z", &super::grant_key())
        .unwrap();
    assert_eq!(queued["request_id"], "rs_1");
    assert_eq!(
        server
            .restore_status("d_1", "dt_f.0.aaa", "rs_1")
            .unwrap()["status"],
        "done"
    );
    let calls = fake.calls();
    assert_eq!(calls.len(), 5);
    // the grants carry their idempotency key, the reads none
    let key = super::grant_key().header_value();
    let keys: Vec<Option<&str>> = calls.iter().map(|c| header(c, "x-azlin-idempotency")).collect();
    assert_eq!(keys, vec![Some(key.as_str()), None, None, Some(key.as_str()), None]);
    assert_eq!(calls[0].url, format!("{TOKEN}/v1/drives/d_1/members"));
    let body: serde_json::Value = serde_json::from_slice(&calls[0].body).unwrap();
    assert_eq!(body["member"], "laptop");
    assert_eq!(calls[1].method, Method::Get);
    assert_eq!(calls[1].url, format!("{TOKEN}/v1/drives/d_1"));
    assert_eq!(
        calls[2].url,
        format!("{TOKEN}/v1/drives/d_1/lockdown/cancel")
    );
    assert_eq!(calls[3].url, format!("{TOKEN}/v1/drives/d_1/restore"));
    let body: serde_json::Value = serde_json::from_slice(&calls[3].body).unwrap();
    assert_eq!(body["prefix"], "docs/");
    assert_eq!(body["as_of"], "2026-10-08T09:00:00Z");
    assert_eq!(calls[4].url, format!("{TOKEN}/v1/drives/d_1/restore/rs_1"));
    for (at, call) in calls.iter().enumerate() {
        // F12: the cancel of a recovery lockdown is signed by the recovery key alone - it
        // carries no drive token (a stolen device must not cancel the owner's recovery).
        let expected = if at == 2 { None } else { Some("Bearer dt_f.0.aaa") };
        assert_eq!(header(call, "authorization"), expected, "{}", call.url);
    }
    assert!(matches!(
        server.info("../d_1", "dt_f.0.aaa"),
        Err(TokenError::Config(_))
    ));
    assert!(matches!(
        server.restore_status("d_1", "dt_f.0.aaa", "rs_1/../x"),
        Err(TokenError::Config(_))
    ));
    assert!(matches!(
        server.lockdown("d_1", " ", &super::grant_key()),
        Err(TokenError::SignIn(_))
    ));
    assert_eq!(fake.calls().len(), 5, "a bad id or no token sends nothing");
}

#[test]
fn an_id_that_could_change_the_url_is_refused() {
    assert!(check_id("d_k3f9-x").is_ok());
    for bad in ["", "../keys", "d_1/members", "d 1", "d_1?x", "%2e%2e"] {
        assert!(check_id(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn a_refused_drive_token_means_signing_in_again_under_any_context() {
    let refused = CloudError::from(TokenError::SignIn(String::from(
        "an old token was reused, token_reuse",
    )))
    .context("credential refresh");
    assert!(refused.is_sign_in());
    let text = refused.to_string();
    assert!(text.starts_with("credential refresh: "), "{text}");
    assert!(text.contains("token_reuse") && text.contains("sign in"), "{text}");
    let busy = CloudError::from(TokenError::Refused {
        status: 503,
        code: String::from("busy"),
        message: String::new(),
    });
    assert!(!busy.is_sign_in());
}

// ==== The checkout through a provider (azul-apps/iso/docs/PRICES.md §12.10: claim contract v1, extended) ====

#[test]
fn the_payment_options_are_asked_for_the_tier_period_country_and_surfaces() {
    let fake = Fake::new(|_, _| {
        Ok(json(
            200,
            r#"{"offers": [{"provider": "stripe", "methods": [{"method": "card"}]}]}"#,
        ))
    });
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let query = OptionsQuery {
        tier: "1TB",
        months: 12,
        country: "DE",
        currency: "EUR",
        surfaces: &["fields", "page", "browser"],
    };
    let text = server.checkout_options(&query).unwrap().expect("options");
    assert!(text.contains("\"stripe\""), "{text}");
    let call = &fake.calls()[0];
    assert_eq!(call.method, Method::Get);
    assert_eq!(
        call.url,
        format!(
            "{TOKEN}/v1/checkout/options?tier=1TB&months=12&country=DE&currency=EUR&\
             surfaces=fields%2Cpage%2Cbrowser"
        )
    );
    assert_eq!(header(call, "authorization"), None, "the options are no account call");
}

#[test]
fn a_token_server_without_payment_options_answers_none() {
    let fake = Fake::new(|_, _| {
        Ok(json(404, r#"{"error": "not_found", "message": "no route"}"#))
    });
    let transport = Shared(fake);
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let query = OptionsQuery {
        tier: "100GB",
        months: 1,
        country: "de",
        currency: "EUR",
        surfaces: &[],
    };
    assert_eq!(server.checkout_options(&query).unwrap(), None);
    let failing = Fake::new(|_, _| Ok(json(500, r#"{"error": "internal"}"#)));
    let transport = Shared(failing);
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    assert!(matches!(
        server.checkout_options(&query),
        Err(TokenError::Busy { status: 500, .. })
    ));
}

#[test]
fn a_checkout_through_a_provider_names_it_and_answers_its_surface() {
    let claim = ClaimKey::generate().unwrap();
    let fake = Fake::new(|_, _| {
        Ok(json(
            201,
            r#"{"checkout_id": "ck_9", "pay_url": "https://pay.azlin.io/legacy/ck_9",
                "provider": "stripe", "method": "card", "tier": "1TB", "months": 12,
                "amount_cents": 4990, "currency": "EUR",
                "surface": {"kind": "fields", "page": "https://pay.azlin.io/fields/stripe/v1",
                            "publishable_key": "pk_test_1", "client_secret": "pi_1_secret_2"}}"#,
        ))
    });
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let via = CheckoutVia {
        provider: "stripe",
        method: "card",
        surface: "fields",
        vat_country: "DE",
        business_vat_id: None,
        withdrawal_consent: true,
        payer: &[],
    };
    let (started, answer) = server.checkout_via(&quoted("1TB", 12), &via, &claim, crate::token::CheckoutFor::NewDrive).unwrap();
    assert_eq!(started.checkout_id, "ck_9");
    assert_eq!(money(Some(started.charge.cents())), Some((4990, "EUR")));
    assert_eq!(started.months, 12);
    assert_eq!(answer["surface"]["kind"], "fields");
    assert_eq!(answer["surface"]["client_secret"], "pi_1_secret_2");
    let call = &fake.calls()[0];
    assert_eq!(call.method, Method::Post);
    assert_eq!(call.url, format!("{TOKEN}/v1/checkout"));
    let body: serde_json::Value = serde_json::from_slice(&call.body).unwrap();
    assert_eq!(body["tier"], "1TB");
    assert_eq!(body["months"], 12);
    assert_eq!(body["provider"], "stripe");
    assert_eq!(body["method"], "card");
    assert_eq!(body["surface"], "fields");
    assert_eq!(body["vat_country"], "DE");
    assert_eq!(body["withdrawal_consent"], true);
    assert_eq!(body["claim_kem"], claim.public_base64().as_str());
    assert!(body.get("claim_key").is_none(), "{body}");
    let sent = String::from_utf8_lossy(&call.body).into_owned();
    assert!(!sent.contains(claim.to_base64().as_str()), "{sent}");
}

/// A business names its VAT number, in the order of a provider and in one by post; a person's order has no
/// such field, and a log shows the country of the number only.
#[test]
fn an_order_of_a_business_names_its_vat_number() {
    let claim = ClaimKey::generate().unwrap();
    let fake = Fake::new(|_, _| {
        Ok(json(201, r#"{"checkout_id": "ck_12", "amount_cents": 599, "currency": "EUR", "surface": {}}"#))
    });
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let id = azlin_contract::VatId::parse("de 123 456 789").unwrap();
    let of = |business_vat_id| CheckoutVia {
        provider: "stripe",
        method: "card",
        surface: "fields",
        vat_country: "DE",
        business_vat_id,
        withdrawal_consent: true,
        payer: &[],
    };
    let new = crate::token::CheckoutFor::NewDrive;
    server.checkout_via(&quoted("100GB", 1), &of(Some(&id)), &claim, new).unwrap();
    server.checkout_via(&quoted("100GB", 1), &of(None), &claim, new).unwrap();
    server.checkout_cash(&quoted("100GB", 12), "DE", Some(&id), true, &claim, new).unwrap();
    let named: Vec<serde_json::Value> = fake
        .calls()
        .iter()
        .map(|call| {
            let body: serde_json::Value = serde_json::from_slice(&call.body).unwrap();
            body.get("business_vat_id").cloned().unwrap_or_default()
        })
        .collect();
    assert_eq!(named, ["DE123456789".into(), serde_json::Value::Null, "DE123456789".into()]);
    assert!(!format!("{:?}", of(Some(&id))).contains("123456789"));
}

#[test]
fn a_checkout_sends_the_payers_details_only_for_a_method_that_asks_the_app() {
    let claim = ClaimKey::generate().unwrap();
    let fake = Fake::new(|_, _| {
        Ok(json(
            201,
            r#"{"checkout_id": "ck_11", "provider": "fake-dlocal", "method": "pix",
                "amount_cents": 599, "currency": "BRL",
                "surface": {"kind": "browser", "url": "http://127.0.0.1:8784/dlocal/pay/1"}}"#,
        ))
    });
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let asked = [("name", "Ana Souza"), ("national_id", "123.456.789-09")];
    let via = CheckoutVia {
        provider: "fake-dlocal",
        method: "pix",
        surface: "browser",
        vat_country: "BR",
        business_vat_id: None,
        withdrawal_consent: true,
        payer: &asked,
    };
    server.checkout_via(&quoted("100GB", 1), &via, &claim, crate::token::CheckoutFor::NewDrive).unwrap();
    let body: serde_json::Value = serde_json::from_slice(&fake.calls()[0].body).unwrap();
    assert_eq!(
        body["payer"],
        serde_json::json!({"name": "Ana Souza", "national_id": "123.456.789-09"})
    );
    let anonymous = CheckoutVia { payer: &[], ..via };
    server.checkout_via(&quoted("100GB", 1), &anonymous, &claim, crate::token::CheckoutFor::NewDrive).unwrap();
    let body: serde_json::Value = serde_json::from_slice(&fake.calls()[1].body).unwrap();
    assert!(body.get("payer").is_none(), "nothing of the payer for a method that asks nothing");
}

#[test]
fn a_checkout_through_a_provider_needs_an_id_but_no_payment_page() {
    let claim = ClaimKey::generate().unwrap();
    let via = CheckoutVia {
        provider: "fake-paypal",
        method: "paypal",
        surface: "browser",
        vat_country: "DE",
        business_vat_id: None,
        withdrawal_consent: true,
        payer: &[],
    };
    let without_page = Fake::new(|_, _| {
        Ok(json(
            201,
            r#"{"checkout_id": "ck_10", "amount_cents": 990, "currency": "EUR",
                "surface": {"kind": "browser",
                "url": "http://localhost:18081/fake-paypal/checkoutnow?token=ck_10"}}"#,
        ))
    });
    let transport = Shared(without_page);
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let (started, _) = server.checkout_via(&quoted("100GB", 12), &via, &claim, crate::token::CheckoutFor::NewDrive).unwrap();
    assert_eq!(started.checkout_id, "ck_10");
    assert_eq!(started.months, 12, "the months asked for when the answer names none");
    // Its amount and currency are there: it is refused for the id it lacks, not for the price.
    let without_id = Fake::new(|_, _| {
        Ok(json(
            201,
            r#"{"amount_cents": 990, "currency": "EUR", "surface": {"kind": "browser"}}"#,
        ))
    });
    let transport = Shared(without_id);
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    match server.checkout_via(
        &quoted("100GB", 12),
        &via,
        &claim,
        crate::token::CheckoutFor::NewDrive,
    ) {
        Err(TokenError::Protocol(why)) => assert!(why.contains("no id"), "{why}"),
        other => panic!("not refused for its id: {other:?}"),
    }
}

#[test]
fn the_same_checkout_moves_to_another_surface_and_is_abandoned() {
    let fake = Fake::new(|call, _| {
        Ok(if call.url.ends_with("/surface") {
            json(
                200,
                r#"{"checkout_id": "ck_9", "surface": {"kind": "browser",
                    "url": "https://checkout.stripe.com/c/pay/cs_test_1"}}"#,
            )
        } else {
            json(200, r#"{"checkout_id": "ck_9", "status": "expired"}"#)
        })
    });
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let answer = server.checkout_surface("ck_9", "browser").unwrap();
    assert_eq!(answer["surface"]["kind"], "browser");
    assert_eq!(
        server.abandon_checkout("ck_9").unwrap(),
        azlin_contract::AbandonAnswer::Expired
    );
    let calls = fake.calls();
    assert_eq!(calls[0].method, Method::Post);
    assert_eq!(calls[0].url, format!("{TOKEN}/v1/checkout/ck_9/surface"));
    let body: serde_json::Value = serde_json::from_slice(&calls[0].body).unwrap();
    assert_eq!(body["kind"], "browser");
    assert_eq!(calls[1].method, Method::Post);
    assert_eq!(calls[1].url, format!("{TOKEN}/v1/checkout/ck_9/abandon"));
    assert!(matches!(
        server.abandon_checkout("ck/../drives"),
        Err(TokenError::Config(_))
    ));
    assert!(matches!(
        server.checkout_surface("", "browser"),
        Err(TokenError::Config(_))
    ));
    assert_eq!(fake.calls().len(), 2, "a bad id never reaches the network");
}

#[test]
fn only_a_401_to_a_call_with_the_drive_token_means_signing_in_again() {
    let fake = Fake::new(|call, _| {
        Ok(if call.url.ends_with("/credentials") {
            json(
                403,
                r#"{"error": "forbidden", "message": "the pending device cannot do that"}"#,
            )
        } else {
            json(
                403,
                r#"{"error": "issue_key_wrong", "message": "not this checkout's issue key"}"#,
            )
        })
    });
    let transport = Shared(fake);
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    // A 403 to a call with the drive token: the token server refused this one call, the token
    // is not gone.
    let dir = azul_storage::testing::TempDir::new("azcloud-token-refresh-403");
    let shared = super::keyring_holding(&dir, "dt_f.0.aaa");
    match server.refresh(shared.spend("d_1").unwrap(), None).rotated() {
        Err(TokenError::Refused { status, code, .. }) => {
            assert_eq!(status, 403);
            assert_eq!(code, "forbidden");
        }
        other => panic!("not a refusal: {other:?}"),
    }
    // A 403 to a call without one: its code is the answer.
    match server.tiers() {
        Err(TokenError::Refused { status, code, .. }) => {
            assert_eq!(status, 403);
            assert_eq!(code, "issue_key_wrong");
        }
        other => panic!("not a refusal: {other:?}"),
    }
}

#[test]
fn a_refresh_answered_503_is_tried_again_with_the_same_token_and_never_drops_it() {
    let not_verified =
        r#"{"error": "not_verified", "message": "not verified yet; try again later"}"#;
    let try_again = r#"{"error": "try_again", "message": "the token changed meanwhile"}"#;
    let fresh = bundle("AKID2", "2026-10-09T09:15:00Z", "dt_f.1.bbb");
    let fake = Fake::new(move |_, n| {
        Ok(match n {
            0 => json(503, not_verified),
            1 => json(503, try_again),
            _ => json(200, &fresh),
        })
    });
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport)
        .unwrap()
        .with_retry_pause(std::time::Duration::ZERO);
    let dir = azul_storage::testing::TempDir::new("azcloud-token-refresh-503");
    let shared = super::keyring_holding(&dir, "dt_f.0.aaa");
    let rotation = server.refresh(shared.spend("d_1").unwrap(), None).rotated().unwrap();
    assert_eq!(rotation.bundle().drive_token, "dt_f.1.bbb");
    drop(rotation);
    let calls = fake.calls();
    assert_eq!(calls.len(), 3, "two 503s, then the answer");
    for call in &calls {
        assert_eq!(
            header(call, "authorization"),
            Some("Bearer dt_f.0.aaa"),
            "the SAME token"
        );
    }
    // A token server that keeps answering 503: a refusal after three tries - the token stays
    // the device's (only a 401 says it is gone).
    let busy = Fake::new(move |_, _| Ok(json(503, not_verified)));
    let transport = Shared(busy.clone());
    let server = TokenServer::new(TOKEN, &transport)
        .unwrap()
        .with_retry_pause(std::time::Duration::ZERO);
    let error = server
        .refresh(shared.spend("d_1").unwrap(), None)
        .rotated()
        .unwrap_err();
    assert!(
        matches!(&error, TokenError::Busy { status: 503, code, .. } if code == "not_verified"),
        "{error:?}"
    );
    assert!(!CloudError::from(error).is_sign_in());
    assert_eq!(busy.calls().len(), 3);
}

/// The issue key of a test checkout's period tokens (base64url of 32 bytes).
const ISSUE_KEY: &str = "Zm9yIHRoZSBwZXJpb2QgdG9rZW5zIG9mIGNrXzEgb25seQ";

#[test]
fn a_paid_checkouts_signup_carries_the_issue_key_of_its_period_tokens() {
    let signup = bundle("AKID1", "2026-10-08T21:15:00Z", "dt_f.0.aaa").replace(
        r#""tier": "100GB"}"#,
        &format!(
            r#""tier": "100GB", "period_tokens": {{"checkout_id": "ck_1", "months": 3,
                 "issue_key": "{ISSUE_KEY}"}}}}"#
        ),
    );
    let drive = DriveBundle::parse(&signup).unwrap();
    let period = drive.period_tokens.clone().expect("the period tokens' grant");
    assert_eq!(period.checkout_id, "ck_1");
    assert_eq!(period.months, 3);
    assert_eq!(period.issue_key, ISSUE_KEY);
    let shown = format!("{drive:?} {period:?}");
    assert!(!shown.contains(ISSUE_KEY), "Debug shows no issue key: {shown}");
    // A development sign-up (no payment) has none.
    let free = DriveBundle::parse(&bundle("AKID1", "2026-10-08T21:15:00Z", "dt_f.0.aaa")).unwrap();
    assert_eq!(free.period_tokens, None);
}

#[test]
fn period_tokens_are_issued_only_with_the_issue_key_the_sealed_signup_carries() {
    let fake = Fake::new(|call, n| {
        let body: serde_json::Value = serde_json::from_slice(&call.body).unwrap();
        Ok(match n {
            0 => {
                assert_eq!(body["checkout_id"], "ck_1");
                assert_eq!(body["issue_key"], ISSUE_KEY);
                assert_eq!(body["key_id"], "100GB/2026", "the key the messages are blinded for");
                assert_eq!(body["blinded"], serde_json::json!(["Ymxp", "bmQ="]));
                json(
                    200,
                    r#"{"tier": "100GB", "key_id": "100GB/2026",
                        "public_key_pem": "-----BEGIN PUBLIC KEY-----",
                        "blind_signatures": ["c2ln", "bmVk"],
                        "schedule": {"months": 3, "issued": 2,
                                     "next_issue_at": "2026-11-21T08:00:00Z"}}"#,
                )
            }
            1 => json(
                400,
                r#"{"error": "issue_key_required", "message": "issue_key required"}"#,
            ),
            2 => json(
                403,
                r#"{"error": "issue_key_wrong", "message": "not this checkout's issue key"}"#,
            ),
            3 => json(
                400,
                r#"{"error": "key_id_required", "message": "key_id required"}"#,
            ),
            // The year turned: nothing signed, blind again for this key.
            4 => json(
                409,
                r#"{"error": "key_changed", "message": "blind the messages for this key",
                    "key_id": "100GB/2027", "public_key_pem": "-----BEGIN PUBLIC KEY-----"}"#,
            ),
            5 => json(
                409,
                r#"{"error": "key_changed", "message": "blind the messages for this key",
                    "key_id": "100GB/2027", "public_key_pem": null}"#,
            ),
            _ => json(
                200,
                r#"{"tier": "100GB", "key_id": "100GB/2026", "public_key_pem": "",
                    "blind_signatures": ["c2ln"], "schedule": {"months": 3, "issued": 3}}"#,
            ),
        })
    });
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let blinded = vec![String::from("Ymxp"), String::from("bmQ=")];
    let issue = |issue_key: &str, key_id: &str| {
        server.issue_period_tokens("ck_1", issue_key, key_id, &blinded)
    };
    let issued = match issue(ISSUE_KEY, "100GB/2026").unwrap() {
        IssueAnswer::Signed(issued) => issued,
        other => panic!("not signed: {other:?}"),
    };
    assert_eq!(issued.tier, "100GB");
    assert_eq!(issued.key_id, "100GB/2026");
    assert_eq!(issued.signatures, vec!["c2ln", "bmVk"]);
    assert_eq!((issued.schedule.months, issued.schedule.issued), (3, 2), "the schedule after it");
    let call = &fake.calls()[0];
    assert_eq!(call.method, Method::Post);
    assert_eq!(call.url, format!("{TOKEN}/v1/tokens/issue"));
    assert_eq!(header(call, "authorization"), None, "no drive token");
    // No issue key, no key id: nothing is sent (the checkout id alone issues nothing).
    for (issue_key, key_id) in [(" ", "100GB/2026"), (ISSUE_KEY, " ")] {
        assert!(matches!(issue(issue_key, key_id), Err(TokenError::Config(_))));
    }
    assert_eq!(fake.calls().len(), 1);
    // The token server's refusals, as the contract words them.
    for refusal in [
        azlin_contract::IssueRefusal::IssueKeyRequired,
        azlin_contract::IssueRefusal::IssueKeyWrong,
        azlin_contract::IssueRefusal::KeyIdRequired,
    ] {
        assert_eq!(issue(ISSUE_KEY, "100GB/2026").unwrap(), IssueAnswer::Refused(refusal));
    }
    // Another key than the one the messages were blinded for: its id, and its key when the token
    // server holds it - no refusal, the messages are blinded again.
    assert_eq!(
        issue(ISSUE_KEY, "100GB/2026").unwrap(),
        IssueAnswer::Refused(azlin_contract::IssueRefusal::KeyChanged {
            key_id: String::from("100GB/2027"),
            public_key_pem: Some(String::from("-----BEGIN PUBLIC KEY-----")),
        })
    );
    assert_eq!(
        issue(ISSUE_KEY, "100GB/2026").unwrap(),
        IssueAnswer::Refused(azlin_contract::IssueRefusal::KeyChanged {
            key_id: String::from("100GB/2027"),
            public_key_pem: None,
        })
    );
    // One signature for two blinded messages: an answer that makes no sense.
    assert!(matches!(
        issue(ISSUE_KEY, "100GB/2026"),
        Err(TokenError::Protocol(_))
    ));
}

#[test]
fn a_bundle_reads_the_cluster_maps_epoch_and_why_the_drive_is_read_only() {
    let text = bundle("AKID1", "2026-10-08T21:15:00Z", "dt_f.0.aaa").replace(
        r#""nodes": []"#,
        r#""nodes": [], "map": {"cluster": "c1", "epoch": 12, "hash": "9f86"},
           "read_only_reason": "lockdown_pending""#,
    );
    let read = DriveBundle::parse(&text).unwrap();
    assert_eq!(read.map_epoch, Some(12));
    assert_eq!(read.read_only_why, Some(azlin_contract::ReadOnlyWhy::LockdownPending));
    let plain = DriveBundle::parse(&bundle("AKID1", "2026-10-08T21:15:00Z", "dt_f.0.aaa")).unwrap();
    assert_eq!(plain.map_epoch, None, "a server that trusts no map names none");
    assert_eq!(plain.read_only_why, None);
    let null_map = bundle("AKID1", "2026-10-08T21:15:00Z", "dt_f.0.aaa")
        .replace(r#""nodes": []"#, r#""nodes": [], "map": null"#);
    assert_eq!(DriveBundle::parse(&null_map).unwrap().map_epoch, None);
}

// ==== RF52: the money of an order is typed ====

/// X-AR5b-6: a checkout whose answer names no amount, or no currency, is no checkout - it is not
/// a free order and not one in euros.
#[test]
fn x_ar5b_6_a_checkout_answer_without_its_amount_or_currency_is_a_protocol_error() {
    let claim = ClaimKey::generate().unwrap();
    for body in [
        r#"{"checkout_id": "ck_1", "pay_url": "http://127.0.0.1:18081/v1/pay/ck_1", "currency": "EUR"}"#,
        r#"{"checkout_id": "ck_1", "pay_url": "http://127.0.0.1:18081/v1/pay/ck_1", "amount_cents": 990}"#,
        r#"{"checkout_id": "ck_1", "pay_url": "http://127.0.0.1:18081/v1/pay/ck_1", "amount_cents": 990, "currency": "euro"}"#,
        r#"{"checkout_id": "ck_1", "pay_url": "http://127.0.0.1:18081/v1/pay/ck_1", "amount_cents": "990", "currency": "EUR"}"#,
    ] {
        let fake = Fake::new(move |_, _| Ok(json(201, body)));
        let transport = Shared(fake);
        let server = TokenServer::new(TOKEN, &transport).unwrap();
        let error = server
            .checkout(
                &quoted("100GB", 12),
                "sepa",
                &claim,
                crate::token::CheckoutFor::NewDrive,
            )
            .expect_err(body);
        assert!(
            matches!(error, TokenError::Protocol(_)),
            "{body}: {error:?}"
        );
        let via = CheckoutVia {
            provider: "stripe",
            method: "card",
            surface: "fields",
            vat_country: "DE",
            business_vat_id: None,
            withdrawal_consent: true,
            payer: &[],
        };
        assert!(
            matches!(
                server.checkout_via(
                    &quoted("100GB", 12),
                    &via,
                    &claim,
                    crate::token::CheckoutFor::NewDrive
                ),
                Err(TokenError::Protocol(_))
            ),
            "{body}"
        );
    }
}

/// AZ-P2: what the buyer was shown is compared with what the token server charges, before
/// anything of the checkout is shown. A PL buyer shown EUR 0.99 (the SEPA route's own charge) is
/// not sent to a page that asks PLN 4.49; a lock renewal pays at most what was shown.
#[test]
fn az_p2_a_quote_is_checked_against_the_charge_before_anything_is_shown() {
    use crate::token::{Charge, Quote};
    let charge = |amount: u64, currency: &str| {
        Charge::of_answer(&serde_json::json!({"amount_cents": amount, "currency": currency}))
            .unwrap()
    };
    let cents = |amount: u64, currency: &str| azlin_contract::Cents {
        amount,
        currency: azlin_contract::Currency::parse(currency).unwrap(),
    };
    let quote = |amount: u64, currency: &str, at_most: bool| Quote {
        list: 7,
        price: cents(amount, currency),
        tier: String::from("100GB"),
        months: 1,
        at_most,
    };
    // Exactly what was shown.
    assert!(quote(99, "EUR", false).check(&charge(99, "EUR")).is_ok());
    // Another amount, in either direction, and another currency: refused, with both said.
    let changed = quote(99, "EUR", false)
        .check(&charge(449, "PLN"))
        .expect_err("another currency");
    assert_eq!((changed.shown.amount, changed.charged.amount), (99, 449));
    assert_eq!(changed.charged.currency.as_str(), "PLN");
    assert!(
        quote(99, "EUR", false).check(&charge(100, "EUR")).is_err(),
        "dearer"
    );
    assert!(
        quote(99, "EUR", false).check(&charge(98, "EUR")).is_err(),
        "cheaper is a changed price too"
    );
    // A renewal under a price lock pays that price or today's when lower: never more, never
    // another currency.
    assert!(quote(99, "EUR", true).check(&charge(99, "EUR")).is_ok());
    assert!(
        quote(99, "EUR", true).check(&charge(79, "EUR")).is_ok(),
        "the lock is a ceiling"
    );
    assert!(quote(99, "EUR", true).check(&charge(100, "EUR")).is_err());
    assert!(
        quote(99, "EUR", true).check(&charge(79, "PLN")).is_err(),
        "not another currency"
    );
}

/// X-DELTA-AZDRIVE-MONEY-10: what the buyer was shown is the price of an order for a tier and a
/// number of months. An answer for another tier or another period at the SAME amount in the same
/// currency passed `Quote::check`; `check_checkout` refuses it, saying what each is for. An
/// answer that names no tier is judged by its price alone; one that names no months is for the
/// months asked.
#[test]
fn x_delta_azdrive_money_10_a_charge_for_another_tier_or_period_at_the_same_price_is_refused() {
    use crate::token::Quote;
    let cents = |amount: u64| azlin_contract::Cents {
        amount,
        currency: azlin_contract::Currency::parse("EUR").unwrap(),
    };
    let quote = |at_most: bool| Quote {
        list: 7,
        price: cents(99),
        tier: String::from("100GB"),
        months: 1,
        at_most,
    };
    // The checkout as the token server answers the order, read by the kit.
    let answered = |extra: &str, amount: u64| {
        let body = format!(
            r#"{{"checkout_id": "ck_1", "pay_url": "https://pay.example/ck_1", {extra}
                "amount_cents": {amount}, "currency": "EUR"}}"#
        );
        let transport = Shared(Fake::new(move |_, _| Ok(json(200, &body))));
        let server = TokenServer::new(TOKEN, &transport).unwrap();
        server
            .checkout(
                &quoted("100GB", 1),
                "sepa",
                &ClaimKey::generate().unwrap(),
                crate::token::CheckoutFor::NewDrive,
            )
            .unwrap()
    };
    let same = answered(r#""tier": "100GB", "months": 1,"#, 99);
    assert!(quote(false).check_checkout(&same).is_ok());
    // Another tier at the same amount.
    let other_tier = answered(r#""tier": "1TB", "months": 1,"#, 99);
    assert!(
        quote(false).check(&other_tier.charge).is_ok(),
        "the price alone cannot tell"
    );
    let changed = quote(false)
        .check_checkout(&other_tier)
        .expect_err("another tier");
    assert_eq!((changed.shown.amount, changed.charged.amount), (99, 99));
    let (shown, charged) = *changed.order.expect("what each is for");
    assert_eq!((shown.tier.as_str(), shown.months), ("100GB", 1));
    assert_eq!((charged.tier.as_str(), charged.months), ("1TB", 1));
    // Another period at the same amount.
    let other_months = answered(r#""tier": "100GB", "months": 12,"#, 99);
    let changed = quote(false)
        .check_checkout(&other_months)
        .expect_err("another period");
    assert_eq!(changed.order.map(|pair| pair.1.months), Some(12));
    // Another order at another price: both are said.
    let both = answered(r#""tier": "1TB", "months": 12,"#, 4990);
    let changed = quote(false).check_checkout(&both).expect_err("both");
    assert_eq!(changed.charged.amount, 4990);
    assert!(changed.order.is_some());
    assert!(
        changed.to_string().contains("1TB for 12 month(s)"),
        "{changed}"
    );
    // A lock's ceiling does not make another order fit.
    let cheaper_other_tier = answered(r#""tier": "1TB", "months": 1,"#, 79);
    assert!(quote(true).check(&cheaper_other_tier.charge).is_ok());
    assert!(quote(true).check_checkout(&cheaper_other_tier).is_err());
    // No tier named: judged by its price alone; no months named: the months asked.
    let unnamed = answered("", 99);
    assert!(quote(false).check_checkout(&unnamed).is_ok());
    let dearer = answered("", 100);
    assert!(quote(false).check_checkout(&dearer).is_err());
}

/// `Quote::check` and `Quote::check_checkout` return a `Result` of `PriceChanged` for every checkout. The error stays under
/// the 128 bytes at which clippy's `result_large_err` speaks: the two orders of a changed order are boxed, so a price that is
/// as shown, and one that only differs in its amount, carry none of them.
#[test]
fn a_price_change_is_small_enough_to_be_returned_by_value() {
    use crate::token::PriceChanged;
    let size = std::mem::size_of::<PriceChanged>();
    assert!(size < 128, "PriceChanged is {size} bytes");
}

/// AZ-P3: the payment page of a v1 checkout is built (`{token}/v1/pay/{id}`) and an answer's
/// `pay_url` must be exactly that - the same host, the same path. A page on another scheme or
/// host, with another path or a query, is not it, and nothing opens it.
#[test]
fn az_p3_the_payment_page_is_built_and_an_answer_must_name_the_same_one() {
    use crate::token::{page_is, pay_page};
    assert_eq!(
        pay_page("https://token.azlin.io/", "ck_1").unwrap(),
        "https://token.azlin.io/v1/pay/ck_1"
    );
    assert!(pay_page("https://token.azlin.io", "not a checkout").is_err());
    let ours = "https://token.azlin.io";
    assert!(page_is(ours, "ck_1", "https://token.azlin.io/v1/pay/ck_1"));
    assert!(
        page_is(ours, "ck_1", " HTTPS://Token.Azlin.IO/v1/pay/ck_1 "),
        "scheme and host in any case"
    );
    for other in [
        "file:///etc/passwd",
        "smb://host/x.exe",
        "javascript:alert(1)",
        "http://token.azlin.io/v1/pay/ck_1",
        "https://token.azlin.io.evil.example/v1/pay/ck_1",
        "https://evil.example/v1/pay/ck_1",
        "https://token.azlin.io/v1/pay/ck_2",
        "https://token.azlin.io/v1/pay/ck_1?next=https://evil.example",
        "https://token.azlin.io/v1/pay/ck_1/",
        "https://user@token.azlin.io/v1/pay/ck_1",
        "",
    ] {
        assert!(!page_is(ours, "ck_1", other), "{other:?}");
    }
}

/// X-DELTA-AZDRIVE-KEYS-21: a bundle cannot carry the record of a drive's encryption in. The drives
/// file's entry is made from the server's JSON, and a server that wrote `"encrypted": true` with a
/// key id of its own made a drive that no key of this device opens (and one a re-add turned from
/// "found plain" to "found encrypted by a key that was never ours"). The record is this device's
/// word: the entry a bundle makes has none.
#[test]
fn x_delta_azdrive_keys_21_a_bundle_cannot_carry_the_record_of_a_drives_encryption() {
    let honest = bundle("AKID1", "2026-10-08T21:15:00Z", "dt_f.0.aaa");
    let hostile = honest.replace(
        &format!(r#""account_url": "{TOKEN}""#),
        &format!(
            r#""account_url": "{TOKEN}", "encrypted": true, "key_id": "ffeeddccbbaa99887766554433221100""#
        ),
    );
    assert_ne!(hostile, honest, "the fixture really names a record");
    let read = DriveBundle::parse(&hostile).unwrap();
    let entry = read.entry_named("Cloud", TOKEN);
    let record = entry.encryption_record().expect("an Azlin drive");
    assert!(
        !record.encrypted,
        "the server's word is not the device's: {record:?}"
    );
    assert_eq!(record.key_id, None);
    assert_eq!(
        read.entry.encryption_record(),
        Some(record),
        "nor in the raw entry"
    );
}

/// X-DELTA-APPS3-2: an app that is about to let go of what the drive no longer lists asks the
/// token server NOW (`GET /v1/drives/{id}`), because the announcement its session carries is the
/// one its last sign-in saw, hours old. The answer is read by the same function as a bundle's
/// (`bundle::restore_of`): an announced restore is its epoch, prefix, kind and moment; `null` is
/// the server's word that none was announced; and an answer that does not SAY - an empty body, no
/// `restore`, one that names no epoch, a refusal - is an error, never "none".
#[test]
fn x_delta_apps3_2_the_newest_restore_announcement_is_asked_now_and_an_answer_that_does_not_say_is_an_error(
) {
    let asked = |status: u16, body: &'static str| {
        let fake = Fake::new(move |_, _| Ok(json(status, body)));
        let transport = Shared(fake.clone());
        let server = TokenServer::new(TOKEN, &transport).unwrap();
        let answer = server.restore_notice("d_1", "dt_f.0.aaa");
        (answer, fake.calls())
    };
    let (answer, calls) = asked(
        200,
        r#"{"id": "d_1", "restore": {"epoch": 4, "prefix": "mail/", "kind": "point_in_time",
            "as_of": "2026-10-12T10:00:00Z"}}"#,
    );
    let notice = answer.unwrap().expect("an announced restore");
    assert_eq!(
        (notice.epoch, notice.prefix.as_str()),
        (4, "mail/"),
        "{notice:?}"
    );
    assert_eq!(notice.kind, crate::sync::RestoreKind::PointInTime);
    assert_eq!(
        notice.as_of,
        azul_storage::time::parse_iso8601("2026-10-12T10:00:00Z").map(|s| s as i64)
    );
    // The one call is a GET of the drive's own address with the drive token: nothing is spent.
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, Method::Get);
    assert_eq!(calls[0].url, format!("{TOKEN}/v1/drives/d_1"));
    assert_eq!(
        header(&calls[0], "authorization"),
        Some("Bearer dt_f.0.aaa")
    );
    // The server says that none was announced.
    let (answer, _) = asked(200, r#"{"id": "d_1", "tier": "100GB", "restore": null}"#);
    assert_eq!(answer.unwrap(), None);
    // The same reading as a refresh's bundle: one function, one answer.
    let value: serde_json::Value =
        serde_json::from_str(r#"{"restore": {"epoch": 2, "kind": "offsite"}}"#).unwrap();
    assert_eq!(crate::bundle::restore_of(&value).map(|n| n.epoch), Some(2));
    // Answers that do not say, and a refusal: an error each, never "none".
    for (status, body) in [
        (200, ""),
        (200, r#"{"id": "d_1", "tier": "100GB"}"#),
        (200, r#"{"id": "d_1", "restore": {}}"#),
        (200, r#"{"id": "d_1", "restore": 3}"#),
        (200, "this is not json"),
        (500, r#"{"error": "boom"}"#),
        (403, r#"{"error": "forbidden"}"#),
    ] {
        let (answer, _) = asked(status, body);
        assert!(
            answer.is_err(),
            "{status} {body:?} must be an error, was {answer:?}"
        );
    }
}

//! The contract's `purchase.json`: the orders this client sends, by its own code, and the token
//! server's real answers to one of them. The token server's tests take the same orders and compare
//! their answers with the same file, so neither side renames a field alone.

use serde_json::Value;

use super::{json, Fake, Shared, TOKEN};
use crate::claim::ClaimKey;
use crate::token::{CheckoutFor, CheckoutStatus, CheckoutVia, Quote, TokenError, TokenServer};
use crate::vault::RenewalLock;

fn fixture() -> Value {
    let text = azlin_contract::fixture("purchase.json").expect("the fixture");
    serde_json::from_str(text).expect("JSON")
}

fn text<'a>(v: &'a Value, field: &str) -> &'a str {
    v[field].as_str().unwrap_or_else(|| panic!("no {field}: {v}"))
}

/// Sends the order named `what` by the client's own code.
fn send(server: &TokenServer<'_>, what: &str, claim: &ClaimKey) -> Result<(), TokenError> {
    let lock = RenewalLock {
        checkout_id: "ck_earlier".into(),
        issue_key: "ik_earlier".into(),
        tier: "1TB".into(),
        ladder_version: None,
        kept_at: 0,
        used_by: None,
    };
    let via = CheckoutVia {
        provider: "stripe",
        method: "card",
        surface: "page",
        vat_country: "DE",
        withdrawal_consent: true,
        payer: &[],
        business_vat_id: None,
    };
    // the shop of the fixture sells 1TB for EUR 59.99 a year by its list 1, which is also the price of the lock
    let shown = Quote {
        list: 1,
        price: azlin_contract::Cents {
            amount: 5999,
            currency: azlin_contract::Currency::parse("EUR").expect("a currency"),
        },
        tier: "1TB".into(),
        months: 12,
        at_most: what == "the next months under the price lock",
    };
    let new = CheckoutFor::NewDrive;
    match what {
        "a new drive, by a payment page" | "a new drive, by an app of 9 December 2026" => {
            server.checkout(&shown, "sepa", claim, new).map(|_| ())
        }
        "a new drive, by a provider" => {
            server.checkout_via(&shown, &via, claim, new).map(|_| ())
        }
        "a new drive, by cash" => {
            server.checkout_cash(&shown, "DE", None, true, claim, new).map(|_| ())
        }
        "the next months under the price lock" => {
            let renewal = CheckoutFor::Renewal(&lock);
            server.checkout_via(&shown, &via, claim, renewal).map(|_| ())
        }
        "period tokens for a drive" => {
            let tokens = CheckoutFor::PeriodTokens { upgrade: false };
            server.checkout_via(&shown, &via, claim, tokens).map(|_| ())
        }
        other => panic!("no such order: {other}"),
    }
}

#[test]
fn the_orders_of_this_client_are_the_fixtures() {
    let f = fixture();
    let orders = f["orders"].as_array().expect("orders");
    assert_eq!(orders.len(), 6);
    for order in orders {
        let what = text(order, "what");
        let claim = ClaimKey::from_base64(text(&f, text(order, "claim"))).expect("a claim key");
        let answer = f["checkout"].to_string();
        let fake = Fake::new(move |_, _| Ok(json(201, &answer)));
        let transport = Shared(fake.clone());
        let server = TokenServer::new(TOKEN, &transport).unwrap();
        send(&server, what, &claim).unwrap_or_else(|e| panic!("{what}: {e}"));
        let call = &fake.calls()[0];
        assert_eq!(call.url, format!("{TOKEN}/v1/checkout"));
        let sent: Value = serde_json::from_slice(&call.body).expect("JSON");
        assert_eq!(sent, order["request"], "{what}");
        // one claim key, of the form this order's key has
        let named = [crate::claim::CLAIM_KEM_FIELD, crate::claim::CLAIM_KEY_FIELD];
        let named = named.map(|field| sent.get(field).is_some());
        assert_eq!(named, [claim.is_strong(), !claim.is_strong()], "{what}");
    }
}

/// What the token server answered to the first order, once it was paid, is a drive.
#[test]
fn the_token_servers_real_answers_open_the_drive() {
    let f = fixture();
    let claim = ClaimKey::from_base64(text(&f, "new_claim")).expect("a claim key");
    let approved = f["approved"].to_string();
    let fake = Fake::new(move |_, _| Ok(json(200, &approved)));
    let transport = Shared(fake);
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let id = text(&f["checkout"], "checkout_id");
    match server.checkout_status(id, &claim).expect("a status") {
        CheckoutStatus::Approved(drive, paid) => {
            assert_eq!(drive.drive_id(), text(&f["signup"]["drive"], "id"));
            assert!(!drive.drive_token.is_empty());
            assert!(!drive.credentials.access_key_id.is_empty());
            let _ = paid;
        }
        other => panic!("not a drive: {other:?}"),
    }
    // another key, and another checkout, open nothing
    let other = ClaimKey::generate().unwrap();
    let sealed = text(&f["approved"], "sealed_signup");
    assert!(other.open(id, sealed).is_err());
    assert!(claim.open("ck_other", sealed).is_err());
}

//! Withdrawing from an order: what is sent, what the answers are read as, which orders of a drive there are, and the
//! buyer's consent in the language of the app.

use azul_storage::Method;

use super::{header, json, period::ISSUE_KEY, Fake, Shared, TOKEN};
use crate::{
    token::{orders_of, OrderKey, Tiers, TokenError, TokenServer},
    vault::{RenewalLock, VaultGrant, VaultState},
};

const ORDER: &str = "ck_abcdefghijklmnopqrstuvwxyz";

fn view(of: &str, withdrawn: &str) -> String {
    format!(
        r#"{{"checkout_id": "{of}", "tier": "1TB", "months": 12, "ordered_at": "2026-12-22T00:00:00Z",
            "last_day": "2027-01-05T00:00:00Z", "open": {}, "name_asked": true,
            "paid": {{"amount": 4990, "currency": "EUR"}}, "refund": {{"amount": 4990, "currency": "EUR"}},
            "days": {{"used": 0, "of": 365}}, "code": "AZW1-AAAA"{withdrawn}}}"#,
        withdrawn.is_empty()
    )
}

const DONE: &str = r#", "withdrawn": {"received_at": "2026-12-23T09:12:44Z", "name": "Ada Lovelace",
    "refund_by": "2027-01-06T00:00:00Z"}"#;

#[test]
fn an_order_is_asked_about_and_withdrawn_from_with_its_key_and_never_with_a_drive_token() {
    let fake = Fake::new(move |call, _| {
        Ok(json(200, &view(ORDER, if call.url.ends_with("/withdraw") { DONE } else { "" })))
    });
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let before = server.withdrawal(ORDER, Some(ISSUE_KEY)).unwrap();
    assert!(before.open && before.withdrawn.is_none());
    let (after, receipt) = server.withdraw(ORDER, Some(ISSUE_KEY), Some("  Ada \n Lovelace ")).unwrap();
    assert!(!after.open);
    assert_eq!(receipt.received_at.as_str(), "2026-12-23T09:12:44Z");
    let calls = fake.calls();
    assert_eq!(calls.len(), 2);
    for (call, what) in calls.iter().zip(["withdrawal", "withdraw"]) {
        assert_eq!(call.method, Method::Post);
        assert_eq!(call.url, format!("{TOKEN}/v1/checkout/{ORDER}/{what}"));
        assert_eq!(header(call, "authorization"), None);
        let sent: serde_json::Value = serde_json::from_slice(&call.body).unwrap();
        assert_eq!(sent["issue_key"], ISSUE_KEY);
    }
    let sent: serde_json::Value = serde_json::from_slice(&calls[1].body).unwrap();
    assert_eq!(sent["name"], "Ada Lovelace", "one line");
    // Before it is paid an order has no key: its id is what the app holds.
    server.withdraw(ORDER, None, None).unwrap();
}

#[test]
fn an_answer_without_a_confirmation_or_about_another_order_is_no_withdrawal() {
    for body in [view(ORDER, ""), view("ck_zzzzzzzzzzzzzzzzzzzzzzzzzz", DONE), String::from(r#"{"ok": true}"#)] {
        let fake = Fake::new(move |_, _| Ok(json(200, &body)));
        let transport = Shared(fake);
        let server = TokenServer::new(TOKEN, &transport).unwrap();
        let said = server.withdraw(ORDER, Some(ISSUE_KEY), Some("Ada"));
        assert!(matches!(said, Err(TokenError::Protocol(_))), "{said:?}");
    }
}

#[test]
fn a_key_that_cannot_be_one_is_not_sent_and_a_refusal_keeps_its_word() {
    let fake = Fake::new(|_, _| Ok(json(409, r#"{"error": "withdrawal_over", "last_day": "2027-01-05T00:00:00Z"}"#)));
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    for bad in ["", " ", &"k".repeat(200)] {
        assert!(matches!(server.withdraw(ORDER, Some(bad), None), Err(TokenError::Config(_))));
    }
    assert!(server.withdraw("ck_1/../../drives", Some(ISSUE_KEY), None).is_err());
    assert!(fake.calls().is_empty(), "nothing was sent");
    match server.withdraw(ORDER, Some(ISSUE_KEY), Some("Ada")) {
        Err(TokenError::Refused { status: 409, code, .. }) => assert_eq!(code, "withdrawal_over"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_orders_of_a_drive_are_those_that_bring_months_and_those_kept_for_their_price_each_once() {
    let lock = |id: &str| RenewalLock {
        checkout_id: id.into(),
        tier: "1TB".into(),
        issue_key: format!("key of {id}"),
        ladder_version: None,
        kept_at: 0,
        used_by: None,
    };
    let state = VaultState {
        locks: vec![lock("ck_a"), lock("ck_b")],
        grants: vec![VaultGrant::new("ck_b", "1TB", 12, "key of ck_b"), VaultGrant::new("ck_c", "1TB", 1, "key of ck_c")],
        ..VaultState::default()
    };
    let orders = orders_of(&state);
    let ids: Vec<&str> = orders.iter().map(|order| order.checkout_id.as_str()).collect();
    assert_eq!(ids, ["ck_a", "ck_b", "ck_c"]);
    assert_eq!(orders[2].issue_key, "key of ck_c");
    assert!(!format!("{orders:?}").contains("key of"), "a key is a secret");
    assert!(orders_of(&VaultState::default()).is_empty());
}

/// The example of azlin-token's `the_apps_and_the_servers_code_are_one`.
#[test]
fn the_code_on_the_receipt_is_the_one_the_token_server_takes() {
    let order = |id: &str| OrderKey { checkout_id: id.into(), issue_key: "A".repeat(43) };
    assert_eq!(
        order("ck_abcdefghijklmnopqrstuvwxy4").withdrawal_code().as_deref(),
        Some("AZW1-ABCD-EFGH-IJKL-MNOP-QRST-UVWX-Y6GJ-H3L3-PMRO-LISH-RQ")
    );
    for id in ["", "ck_1", "ck_abcdefghijklmnopqrstuvwxyz", "abcdefghijklmnopqrstuvwxy4"] {
        assert_eq!(order(id).withdrawal_code(), None, "{id}");
    }
}

#[test]
fn the_buyer_reads_the_consent_in_the_language_of_the_app() {
    let list = r#"{"tiers": [], "unavailable": [], "unavailable_reason": null, "methods": [], "retention_addons": [],
        "legal": {"withdrawal_consent": "I ask you to start.",
                  "withdrawal_consent_by_language": {"de": "Ich verlange den Beginn.", "en": "I ask you to start."}},
        "scheduled_changes": [], "ladder": null}"#;
    let said = |language: &str, body: &'static str| -> Tiers {
        let fake = Fake::new(move |_, _| Ok(json(200, body)));
        let transport = Shared(fake);
        TokenServer::new(TOKEN, &transport).unwrap().in_language(language).tiers().unwrap()
    };
    assert_eq!(said("de", list).withdrawal_consent.as_deref(), Some("Ich verlange den Beginn."));
    assert_eq!(said("de-AT", list).withdrawal_consent.as_deref(), Some("Ich verlange den Beginn."));
    assert_eq!(said("fr", list).withdrawal_consent.as_deref(), Some("I ask you to start."));
    assert_eq!(said("", list).withdrawal_consent.as_deref(), Some("I ask you to start."));
}

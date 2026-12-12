//! A monthly plan whose renewal waits for its payer (the bank asks to confirm it): the question
//! `POST /v1/checkout/{id}/action`, its answer in the contract's words, the refusals, and the
//! inputs that are never sent.

use std::time::Duration;

use azlin_contract::{ActionAnswer, ActionKind, ActionRefusal};
use azul_storage::Method;

use super::{header, json, period::ISSUE_KEY, Fake, Shared, TOKEN};
use crate::token::{TokenError, TokenServer, MAX_ISSUE_KEY};

const PAGE: &str = "https://invoice.stripe.com/i/acct_1/test_secretsecretsecret";

fn waiting() -> String {
    format!(
        r#"{{"status": "needs_confirmation", "kind": "authentication_required",
            "since": "2026-12-09T00:00:00Z", "url": "{PAGE}"}}"#
    )
}

#[test]
fn the_question_names_the_plan_and_sends_its_issue_key_and_no_drive_token() {
    let body = waiting();
    let fake = Fake::new(move |_, _| Ok(json(200, &body)));
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let answer = server.plan_action("ck_1", &format!("  {ISSUE_KEY}  ")).unwrap();
    let calls = fake.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, Method::Post);
    assert_eq!(calls[0].url, format!("{TOKEN}/v1/checkout/ck_1/action"));
    assert_eq!(header(&calls[0], "authorization"), None, "the plan's key, no drive token");
    let sent: serde_json::Value = serde_json::from_slice(&calls[0].body).unwrap();
    assert_eq!(sent, serde_json::json!({ "issue_key": ISSUE_KEY }), "trimmed, and nothing else");
    match &answer {
        ActionAnswer::NeedsConfirmation { kind, since, url } => {
            assert_eq!(*kind, ActionKind::AuthenticationRequired);
            assert_eq!(since.as_str(), "2026-12-09T00:00:00Z");
            assert_eq!(url.expose(), PAGE);
        }
        other => panic!("the plan waits for its payer: {other:?}"),
    }
    assert!(answer.needs_payer());
    let shown = format!("{answer:?}");
    assert!(!shown.contains("secretsecret") && !shown.contains("stripe.com"), "{shown}");
}

#[test]
fn nothing_waiting_and_an_ended_plan_are_answers_without_a_page() {
    for (reply, expected) in [
        (r#"{"status": "none"}"#, ActionAnswer::Nothing),
        (r#"{"status": "plan_ended"}"#, ActionAnswer::PlanEnded),
        (r#"{"status": "something_newer"}"#, ActionAnswer::Unknown),
    ] {
        let fake = Fake::new(move |_, _| Ok(json(200, reply)));
        let transport = Shared(fake);
        let server = TokenServer::new(TOKEN, &transport).unwrap();
        let answer = server.plan_action("ck_1", ISSUE_KEY).unwrap();
        assert_eq!(answer, expected, "{reply}");
        assert!(!answer.needs_payer(), "{reply}");
    }
}

#[test]
fn a_refusal_keeps_its_word_and_a_provider_that_did_not_answer_is_asked_again() {
    for (status, word, refusal) in [
        (400, "issue_key_required", ActionRefusal::IssueKeyRequired),
        (403, "issue_key_wrong", ActionRefusal::IssueKeyWrong),
        (404, "no_such_checkout", ActionRefusal::NoSuchCheckout),
        (409, "not_recurring", ActionRefusal::NotRecurring),
    ] {
        let reply = format!(r#"{{"error": "{word}", "message": "no"}}"#);
        let fake = Fake::new(move |_, _| Ok(json(status, &reply)));
        let transport = Shared(fake.clone());
        let server = TokenServer::new(TOKEN, &transport).unwrap();
        match server.plan_action("ck_1", ISSUE_KEY) {
            Err(TokenError::Refused { status: s, code, .. }) => {
                assert_eq!((s, code.as_str()), (status, word));
                assert_eq!(ActionRefusal::parse(&code), Some(refusal));
                assert_eq!(refusal.status(), status);
            }
            other => panic!("{word}: not a refusal: {other:?}"),
        }
        assert_eq!(fake.calls().len(), 1, "{word}: asking again does not change it");
    }
    let fake = Fake::new(|_, n| {
        Ok(if n == 0 {
            json(502, r#"{"error": "provider_unavailable", "message": "the provider did not answer"}"#)
        } else {
            json(200, r#"{"status": "none"}"#)
        })
    });
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap().with_retry_pause(Duration::ZERO);
    assert_eq!(server.plan_action("ck_1", ISSUE_KEY).unwrap(), ActionAnswer::Nothing);
    assert_eq!(fake.calls().len(), 2, "it changed nothing: asked again");
    assert_eq!(fake.calls()[0].body, fake.calls()[1].body);
}

#[test]
fn an_id_or_a_key_that_cannot_be_one_is_never_sent() {
    let fake = Fake::new(|_, _| Ok(json(200, r#"{"status": "none"}"#)));
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let too_long = "k".repeat(MAX_ISSUE_KEY + 1);
    for (id, key) in [
        ("ck_1", ""),
        ("ck_1", "   "),
        ("ck_1", too_long.as_str()),
        ("../drives/d_1", ISSUE_KEY),
        ("ck_1/cancel", ISSUE_KEY),
        ("", ISSUE_KEY),
    ] {
        assert!(
            matches!(server.plan_action(id, key), Err(TokenError::Config(_))),
            "{id:?} {} characters",
            key.len()
        );
    }
    assert!(fake.calls().is_empty(), "nothing reached the token server");
    // the longest key is taken
    let longest = "k".repeat(MAX_ISSUE_KEY);
    assert!(server.plan_action("ck_1", &longest).is_ok());
}

#[test]
fn an_answer_that_is_not_one_is_a_protocol_error_not_a_success() {
    for reply in [r#"{"status": 5}"#, r#"[]"#, r#"{"status": "needs_confirmation"}"#] {
        let fake = Fake::new(move |_, _| Ok(json(200, reply)));
        let transport = Shared(fake);
        let server = TokenServer::new(TOKEN, &transport).unwrap();
        assert!(
            matches!(server.plan_action("ck_1", ISSUE_KEY), Err(TokenError::Protocol(_))),
            "{reply}"
        );
    }
}

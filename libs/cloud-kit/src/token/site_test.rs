//! Which function of the site answers which question, and what it is told. The site is a closure here.

use super::*;
use crate::tests::{header as said_header, json as reply, Fake};

const HOST: &str = "pay.example.com";

/// A site that answers every question with `status` and `answer`.
fn answers(status: u16, answer: &Value, paper: Option<&str>) -> Arc<Fake> {
    let mut whole = json!({ "status": status, "answer": answer.to_string() });
    if let Some(paper) = paper {
        whole["paper"] = json!(paper);
    }
    let whole = whole.to_string();
    Fake::new(move |_, _| Ok(reply(200, &whole)))
}

/// Asks `question`, and returns the function that heard it first and what it got.
fn heard(question: impl FnOnce(&TokenServer<'_>)) -> (String, Value) {
    let fake = answers(400, &json!({ "error": "bad_request" }), None);
    let site = Site::new(HOST, fake.as_ref()).unwrap();
    let server = TokenServer::of_site(&site).with_retry_pause(std::time::Duration::ZERO);
    question(&server);
    let calls = fake.calls();
    let call = calls.first().expect("the site is asked");
    assert_eq!(call.method, Method::Post);
    assert_eq!(said_header(call, "origin"), Some("https://pay.example.com"));
    let function = call.url.strip_prefix("https://pay.example.com/_azl/fn/");
    let input = serde_json::from_slice(&call.body).unwrap();
    (function.unwrap().to_string(), input)
}

/// RED when a question about an order reaches another function, or its words change on the way.
#[test]
fn a_question_about_an_order_goes_to_its_function() {
    let (function, input) = heard(|server| {
        assert!(server.checkout_surface("ck_7", "page").is_err());
    });
    assert_eq!(function, "pay.change");
    assert_eq!(
        (&input["order"], &input["act"]),
        (&json!("ck_7"), &json!("surface"))
    );
    assert_eq!(input["say"], json!({ "kind": "page" }).to_string());

    let (function, input) = heard(|server| {
        assert!(server.abandon_checkout("ck_7").is_err());
    });
    assert_eq!(
        (function.as_str(), &input["act"]),
        ("pay.change", &json!("abandon"))
    );

    let (function, input) = heard(|server| {
        assert!(server.cancel_plan("ck_7", "a key").is_err());
    });
    assert_eq!(
        (function.as_str(), &input["act"]),
        ("pay.change", &json!("cancel"))
    );
    assert_eq!(input["say"], json!({ "issue_key": "a key" }).to_string());

    let (function, input) = heard(|server| {
        assert!(server.issuer_keys().is_err());
    });
    assert_eq!((function.as_str(), input.get("say")), ("pay.tokens", None));

    let query = OptionsQuery {
        tier: "1TB",
        months: 12,
        country: "de",
        currency: "EUR",
        surfaces: &["page", "browser"],
    };
    let (function, input) = heard(|server| {
        assert!(server.unchecked_options(&query).is_err());
    });
    assert_eq!(function, "pay.offers");
    let say = input["say"].as_str().unwrap();
    assert!(say.starts_with("tier=1TB&months=12&country=DE"), "{say}");
}

/// A token server has more routes than the site has functions. RED when such a question goes anywhere.
#[test]
fn a_question_without_a_function_is_not_sent() {
    let fake = answers(200, &json!({}), None);
    let site = Site::new(HOST, fake.as_ref()).unwrap();
    let server = TokenServer::of_site(&site);
    assert!(matches!(
        server.create_dev_drive("a", "1TB"),
        Err(TokenError::Connect(_))
    ));
    assert_eq!(fake.calls().len(), 0);
}

/// RED when an answer or the paper for the storage gets lost between the two forms.
#[test]
fn an_account_has_what_the_site_says() {
    let answer = json!({ "period_until": "2026-11-09T00:00:00Z", "tier": "1TB" });
    let fake = answers(200, &answer, Some("{\"a\":1}"));
    let site = Site::new(HOST, fake.as_ref()).unwrap();
    let has = TokenServer::of_site(&site).account_has("ab").unwrap();
    let has = has.unwrap();
    assert_eq!(has.until, 1_794_182_400);
    assert_eq!(has.tier.as_deref(), Some("1TB"));
    assert_eq!(has.paper.as_deref(), Some("{\"a\":1}"));

    let nobody = answers(404, &json!({ "error": "no_such_account" }), None);
    let site = Site::new(HOST, nobody.as_ref()).unwrap();
    let has = TokenServer::of_site(&site).account_has("ab").unwrap();
    assert_eq!(has, None);
}

/// The site has two ways to say no: the payments behind it, and the site itself when it gets too many questions. RED when a program takes one
/// of them for an answer.
#[test]
fn both_ways_to_say_no_are_heard() {
    let fake = answers(409, &json!({ "error": "checkout_paid" }), None);
    let site = Site::new(HOST, fake.as_ref()).unwrap();
    let paid = TokenServer::of_site(&site).abandon_checkout("ck_7");
    assert!(paid.unwrap_err().is_checkout_paid());

    let busy = json!({ "error": "not_now", "message": "The payments do not answer." });
    let busy = busy.to_string();
    let fake = Fake::new(move |_, _| Ok(reply(503, &busy)));
    let site = Site::new(HOST, fake.as_ref()).unwrap();
    let server = TokenServer::of_site(&site).with_retry_pause(std::time::Duration::ZERO);
    assert!(server.account_has("ab").is_err());
}

/// RED when the money could go somewhere else than to the host in the map.
#[test]
fn a_site_is_the_plain_name_of_a_host() {
    let fake = answers(200, &json!({}), None);
    for bad in [
        "",
        "pay.example.com:8443",
        "pay.example.com/other",
        "anna@pay.example.com",
        "pay.example.com?a",
        " pay.example.com",
        "https://pay.example.com",
    ] {
        assert!(Site::new(bad, fake.as_ref()).is_err(), "{bad:?}");
    }
    assert!(Site::new(HOST, fake.as_ref()).is_ok());
}

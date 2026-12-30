use std::future::Future;
use std::pin::Pin;

use azlin_proto::hrana::Client;
use azlin_regbase::{RegionId, RegionSet};
use azlin_token::pay_asks::For;
use azlin_token::Config;

use super::*;
use crate::web::at_once;

/// What a refused call says to the visitor.
fn refused(done: Result<Request, Wrong>) -> String {
    match done {
        Err(Refused(why)) => why,
        Err(Failed(why)) => panic!("the visitor hears nothing of it: {why}"),
        Ok(request) => panic!("it asks for {}", request.path),
    }
}

fn body(request: &Request) -> Value {
    serde_json::from_slice(&request.body).unwrap()
}

/// Months for an account are what this site sells. An app cannot ask for something else by a field of its own.
#[test]
fn an_order_is_always_one_for_tokens() {
    for say in [r#"{"tier": "1TB"}"#, r#"{"tier": "1TB", "grant": "drive"}"#] {
        let request = begin(&json!({"say": say, "once": "k1", "client": "drive/1"})).unwrap();
        assert_eq!(
            (request.method.as_str(), request.path.as_str()),
            ("POST", "/v1/checkout")
        );
        assert_eq!(
            body(&request),
            json!({"tier": "1TB", "grant": "period_tokens"})
        );
        assert_eq!(
            request.header(azlin_contract::IDEMPOTENCY_HEADER),
            Some("k1")
        );
        assert_eq!(
            request.header(azlin_contract::CLIENT_HEADER),
            Some("drive/1")
        );
    }
    for say in ["", "[]", "\"1TB\"", "{"] {
        assert!(!refused(begin(&json!({ "say": say }))).is_empty());
    }
}

/// The text of the input stands in a path of the payments. With `ck_1/cancel` in place of a number, whoever may only look
/// at an order would end it.
#[test]
fn the_number_of_an_order_leads_to_that_order_only() {
    let request = see(&json!({"order": "ck_1-A"})).unwrap();
    assert_eq!(
        (request.method.as_str(), request.path.as_str()),
        ("GET", "/v1/checkout/ck_1-A")
    );
    for order in [
        "",
        "options/",
        "ck_1/cancel",
        "../tokens/keys",
        "ck_1?a=b",
        "ck_1%2f",
        "ck\n1",
    ] {
        refused(see(&json!({ "order": order })));
        refused(change(&json!({ "order": order, "act": "cancel" })));
    }
    let request = change(&json!({"order": "ck_1", "act": "cancel"})).unwrap();
    assert_eq!(
        (request.method.as_str(), request.path.as_str()),
        ("POST", "/v1/checkout/ck_1/cancel")
    );
    assert_eq!(body(&request), json!({}));
    assert!(matches!(
        change(&json!({"order": "ck_1", "act": "claim"})),
        Err(Failed(_))
    ));
}

#[test]
fn a_question_about_credits_stays_among_the_credits() {
    let way = "/v1/credits/status?account=a";
    let signed = json!({"act": "get", "way": way, "device": "d", "time": "7", "signed": "s"});
    let request = credits(&signed).unwrap();
    assert_eq!(request.path, "/v1/credits/status");
    assert_eq!(request.query.as_deref(), Some("account=a"));
    for (header, value) in [
        (azlin_contract::credits::DEVICE_HEADER, "d"),
        (azlin_contract::credits::TIME_HEADER, "7"),
        (azlin_contract::credits::SIGNATURE_HEADER, "s"),
    ] {
        assert_eq!(request.header(header), Some(value));
    }
    for way in [
        "/v1/checkout/options",
        "/v1/credits/../webhook/stripe",
        "v1/credits/status",
        "",
    ] {
        for act in ["get", "post"] {
            refused(credits(&json!({"act": act, "way": way, "say": "{}"})));
        }
    }
}

#[test]
fn the_keys_are_read_and_the_tokens_are_asked_for() {
    let keys = tokens(&json!({}));
    assert_eq!(
        (keys.method.as_str(), keys.path.as_str()),
        ("GET", "/v1/tokens/keys")
    );
    let some = tokens(&json!({"say": "{\"order\":\"ck_1\"}"}));
    assert_eq!(
        (some.method.as_str(), some.path.as_str()),
        ("POST", "/v1/tokens/issue")
    );
    assert_eq!(body(&some), json!({"order": "ck_1"}));
}

#[test]
fn an_answer_that_is_too_long_is_none() {
    let mut answer = Response {
        status: 200,
        ..Response::error(500, "internal", "")
    };
    answer.body = vec![b'a'; MOST_ANSWER];
    let out = said(&answer).unwrap();
    assert_eq!(out["status"], 200);
    assert_eq!(out["answer"].as_str().map(str::len), Some(MOST_ANSWER));
    answer.body.push(b'a');
    assert!(matches!(said(&answer), Err(Failed(_))));
}

/// A database that is not there.
#[derive(Clone)]
struct Nobody;

impl HttpPost for Nobody {
    fn post_json<'a>(
        &'a self,
        _: &'a str,
        _: Option<&'a str>,
        _: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        Box::pin(async { Err("it does not answer".to_string()) })
    }
}

/// The app reads the refusal of the payments and tries again. It gets no paper that nobody paid for.
#[test]
fn without_the_books_there_is_no_paper() {
    let key = azlin_proto::b64(&[7; 32]);
    let settings = |name: &str| match name {
        "TOKEN_MASTER" => Some(format!("g1:{key}")),
        "DRIVE_MAC_REQUIRED" => Some("1".to_string()),
        _ => None,
    };
    let books = Client::new(Nobody, "https://books.pay.example", None);
    let till = Till {
        svc: &Service::new(books, Config::from_settings(&settings).unwrap()),
        plans: &Plans {
            regions: RegionSet::new(vec![RegionId::new(1)]).unwrap(),
        },
        owed: &SharedKey::parse(&key, For::Owed).unwrap(),
        now: UnixSecs::new(1_767_100_000),
    };
    let account = "0a".repeat(16);
    for (gives, say, status) in [
        (Gives::Look, json!({ "account": account }).to_string(), 503),
        (Gives::Look, "{}".to_string(), 400),
        (Gives::Token, "?".to_string(), 400),
        (Gives::Voucher, json!({ "code": "A" }).to_string(), 400),
    ] {
        let out = at_once(till.take(gives, &say)).unwrap().unwrap();
        assert_eq!(
            (&out["status"], out.get("paper")),
            (&json!(status), None),
            "{gives:?}"
        );
        assert!(out["answer"].as_str().unwrap().contains("error"), "{out}");
    }
}

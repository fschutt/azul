//! The router's refusals, as a real database answers them (REVIEW28 T1-TS6): the no-panic test of
//! `control_tests` (`the_router_answers_every_request_with_a_status_and_a_body_and_never_panics`)
//! accepts any status from 200 to 599 and any JSON, on a server without a database - it cannot
//! fail for a wrong refusal or a wrong write. Here the same grid of malformed requests meets a
//! server with a database that runs: a request that sends garbage is a client error with a code, never a success and never a server error, and it writes
//! nothing.
//!
//! A child of `repeats_sqlite_tests`.

use super::*;

/// The route that answers 2xx whatever it is sent: a read with no caller.
fn answers_everyone(method: &str, path: &str) -> bool {
    matches!((method, path), ("GET", "/v1/tokens/keys"))
}

#[test]
fn t1_ts6_a_malformed_request_is_a_client_error_with_a_code_and_writes_nothing() {
    let long = "x".repeat(70_000);
    let paths = [
        "/",
        "//",
        "/v1",
        // a route of the drives, which this server had once
        "/v1/drives",
        "/v1/drives/../etc",
        "/v1/checkout",
        "/v1/checkout/",
        "/v1/checkout/ck",
        "/v1/checkout/ck/pay",
        "/v1/pay/<script>",
        "/v1/webhook/provider",
        "/v1/tokens/issue",
        "/v1/tokens/keys",
        "/v1/checkout/ck/cancel",
        "/v1/checkout/ck/abandon",
        "/v1/dev/tick",
        "/v1/checkout/\u{0}/pay",
        "/v1/checkout/ck_\u{1F600}/surface",
        long.as_str(),
    ];
    let bodies = [
        "",
        "{",
        "null",
        "[]",
        "1e999",
        "\"x\"",
        r#"{"tier": 5}"#,
        r#"{"months": -1}"#,
        r#"{"blinded": ["a"], "checkout_id": "", "issue_key": "k", "key_id": "x"}"#,
        r#"{"signature": "", "nonce": ""}"#,
        r#"{"method": "card", "country": "XX", "claim_key": "AAAA"}"#,
    ];
    let (svc, db) = crate::sqlite_db::sqlite_service();
    let before = db.changes();
    let mut checked = 0;
    for method in ["GET", "POST", "DELETE", "PUT", "get", ""] {
        for path in paths {
            for body in bodies {
                let mut req = crate::tests::post(path, body);
                req.method = method.to_string();
                req.headers = vec![("authorization".into(), "Bearer dt_f.0.x".into())];
                // an address of its own for every request: from one address the limiter would answer after twenty, and the grid
                // tests the routes
                req.client_ip = Some(format!(
                    "10.{}.{}.{}",
                    (checked >> 16) & 255,
                    (checked >> 8) & 255,
                    checked & 255
                ));
                let r = ready(svc.handle(req, T));
                let shown = format!("{method} {} {body}", &path[..path.len().min(60)]);
                // a 429 is a client error with a code, so the checks below would take it for a
                // refusal of the request: it is the limiter, and it means the grid shares an address
                assert_ne!(r.status, 429, "{shown}: the limiter answered");
                if answers_everyone(method, path) {
                    assert_eq!(r.status / 100, 2, "{shown}: {}", r.status);
                } else {
                    assert!(
                        (400..500).contains(&r.status),
                        "{shown}: a malformed request is a client error, not {} {}",
                        r.status,
                        String::from_utf8_lossy(&r.body)
                    );
                    let answer: serde_json::Value =
                        serde_json::from_slice(&r.body).unwrap_or_default();
                    assert!(
                        answer["error"]
                            .as_str()
                            .is_some_and(|code| !code.is_empty()),
                        "{shown}: the refusal names its code: {answer}"
                    );
                }
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 6 * paths.len() * bodies.len());
    assert_eq!(
        db.changes(),
        before,
        "garbage wrote something to the database"
    );
}

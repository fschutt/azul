//! The router's refusals, as a real database answers them (REVIEW28 T1-TS6): the no-panic test of
//! `control_tests` (`the_router_answers_every_request_with_a_status_and_a_body_and_never_panics`)
//! accepts any status from 200 to 599 and any JSON, on a server without a database - it cannot
//! fail for a wrong refusal or a wrong write. Here the same grid of malformed requests meets a
//! server with a drive and a database that runs: a request that names no valid token and sends
//! garbage is a client error with a code, never a success and never a server error, and it writes
//! nothing.
//!
//! A child of `repeats_sqlite_tests`, whose worlds it uses.

use super::*;

/// The routes that answer 2xx whatever they are sent: a read with no caller, a challenge made of
/// nothing but a clock and a MAC.
fn answers_everyone(method: &str, path: &str) -> bool {
    matches!(
        (method, path),
        ("GET", "/v1/tokens/keys") | ("POST", "/v1/recovery/challenge")
    )
}

#[test]
fn t1_ts6_a_malformed_request_is_a_client_error_with_a_code_and_writes_nothing() {
    let long = "x".repeat(70_000);
    let paths = [
        "/",
        "//",
        "/v1",
        "/v1/drives",
        "/v1/drives/",
        "/v1/drives/d_x",
        "/v1/drives/../etc",
        "/v1/drives/d_x/credentials",
        "/v1/drives/d_x/keys/AZK",
        "/v1/drives/d_x/restore/r",
        "/v1/drives/d_x/recovery_keys/rk",
        "/v1/drives/d_x/shares",
        "/v1/drives/d_x/device_keys",
        "/v1/drives/d_x/archive/proof",
        "/v1/checkout/ck",
        "/v1/checkout/ck/pay",
        "/v1/pay/<script>",
        "/v1/webhook/provider",
        "/v1/tokens/issue",
        "/v1/tokens/keys",
        "/v1/recovery/lookup",
        "/v1/recovery/challenge",
        "/v1/vouchers/redeem",
        "/v1/dev/tick",
        "/v1/drives/\u{0}/claim",
        "/v1/drives/d_\u{1F600}/lockdown",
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
        r#"{"as_of": "not a time", "prefix": null}"#,
        r#"{"signature": "", "nonce": ""}"#,
        r#"{"recovery_pubkey": "AAAA", "challenge": "rc1.9.x.g0:00"}"#,
    ];
    let (svc, db) = paid_drive();
    let before = db.changes();
    let mut checked = 0;
    for method in ["GET", "POST", "DELETE", "PUT", "get", ""] {
        for path in paths {
            for body in bodies {
                let mut req = crate::tests::post(path, body);
                req.method = method.to_string();
                req.headers = vec![("authorization".into(), "Bearer dt_f.0.x".into())];
                // an address of its own for every request (REVIEW28-delta MONEY-APPS-15): from one
                // address the 24 requests of the recovery scope (lookup and challenge count
                // together, 20 a window) ran into the limiter, and the challenge's last four
                // were 429 where `answers_everyone` demands 2xx - the grid tests the routes, not
                // the limiter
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

/// MONEY-APPS-15, the reason the grid above gives each request an address of its own: the recovery
/// lookup and the recovery challenge are ONE scope (`recovery`, class Strict: 20 requests a window
/// per client), so from one address the 21st recovery request - whichever of the two - is refused
/// by the limiter with the contract's 429, and the challenge, which answers everyone, answers 429.
#[test]
fn x_delta_money_apps_15_lookup_and_challenge_share_one_limit_per_client() {
    let (svc, _db) = paid_drive();
    let send = |path: &str| {
        let mut req = crate::tests::post(path, "{}");
        req.client_ip = Some("192.0.2.1".into());
        ready(svc.handle(req, T))
    };
    for i in 0..20 {
        let path = if i % 2 == 0 {
            "/v1/recovery/lookup"
        } else {
            "/v1/recovery/challenge"
        };
        let r = send(path);
        assert_ne!(r.status, 429, "request {i} is inside the limit");
    }
    let r = send("/v1/recovery/challenge");
    assert_eq!(r.status, 429, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], azlin_contract::RATE_LIMITED);
    // another address has a window of its own
    let mut other = crate::tests::post("/v1/recovery/challenge", "{}");
    other.client_ip = Some("192.0.2.2".into());
    assert_eq!(ready(svc.handle(other, T)).status / 100, 2);
}

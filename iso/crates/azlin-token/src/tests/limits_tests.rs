//! M03: every route that spends or grants is limited per client and scope, in memory and across
//! the Worker's isolates; an IPv6 client counts by its /64; a limiter that fails lets the request
//! through (the memory layer still counts); a development server does not limit the local stack.

use super::*;
use std::sync::{Arc, Mutex};

use crate::tests::{post, ready, scripted, service};
use crate::Request;

const T: i64 = 1_791_255_600;

fn from(ip: &str, path: &str) -> Request {
    Request {
        client_ip: Some(ip.to_string()),
        ..post(path, "{}")
    }
}

#[test]
fn an_ipv6_client_counts_by_its_64_and_a_mapped_ipv4_as_itself() {
    let a = client_key("2001:db8:1:2:aaaa::1");
    assert_eq!(a, client_key("2001:db8:1:2:ffff:ffff:ffff:9"));
    assert_ne!(a, client_key("2001:db8:1:3::1"));
    assert_eq!(client_key("::ffff:192.0.2.1"), "192.0.2.1");
    assert_eq!(client_key("192.0.2.1"), "192.0.2.1");
    assert_ne!(client_key("192.0.2.1"), client_key("192.0.2.2"));
    assert_eq!(
        client_key(&"x".repeat(200)).len(),
        64,
        "a garbled address is cut short"
    );
}

#[test]
fn the_routes_that_spend_or_grant_are_limited_and_reads_and_webhooks_are_not() {
    let seg = |p: &'static str| -> Vec<&'static str> { p.trim_matches('/').split('/').collect() };
    let limited = [
        ("/v1/checkout", Class::Strict),
        ("/v1/checkout/ck_1/pay", Class::Strict),
        ("/v1/checkout/ck_1/surface", Class::Strict),
        ("/v1/vouchers/redeem", Class::Strict),
        ("/v1/drives", Class::Strict),
        ("/v1/recovery/lookup", Class::Strict),
        ("/v1/drives/d_x/claim", Class::Strict),
        ("/v1/drives/d_x/lockdown", Class::Strict),
        ("/v1/drives/d_x/close", Class::Strict),
        ("/v1/drives/d_x/close/cancel", Class::Strict),
        ("/v1/drives/d_x/archive/proof", Class::Strict),
        ("/v1/drives/d_x/credentials", Class::Grant),
        ("/v1/drives/d_x/shares/s_1/credentials", Class::Grant),
        ("/v1/tokens/issue", Class::Grant),
        ("/v1/drives/d_x/redeem", Class::Grant),
        ("/v1/drives/d_x/diagnostics", Class::Grant),
    ];
    for (path, class) in limited {
        assert_eq!(
            of("POST", &seg(path)).map(|(_, c)| c),
            Some(class),
            "{path}"
        );
    }
    for path in [
        "/v1/webhook/stripe",
        "/v1/webhook/provider",
        "/v1/drives/d_x/members",
    ] {
        assert_eq!(of("POST", &seg(path)), None, "{path}");
    }
    assert_eq!(of("GET", &seg("/v1/checkout/ck_1")), None, "the app's poll");
    assert_eq!(of("GET", &seg("/v1/tiers")), None);
    // the one read that costs the database work for anyone who asks (REVIEW28 T1-2)
    assert_eq!(
        of("GET", &seg("/v1/tokens/keys")),
        Some(("keys", Class::Grant))
    );
}

#[test]
fn the_checkouts_of_one_address_are_limited_and_another_address_is_not() {
    let (svc, _) = scripted(vec![]);
    for _ in 0..Class::Strict.per_window() {
        let r = ready(svc.handle(from("203.0.113.9", "/v1/checkout"), T));
        assert_ne!(r.status, 429, "{}", String::from_utf8_lossy(&r.body));
    }
    let r = ready(svc.handle(from("203.0.113.9", "/v1/checkout"), T));
    assert_eq!(r.status, 429);
    let body: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
    assert_eq!(body["error"], azlin_contract::RATE_LIMITED, "{body}");
    assert_eq!(azlin_contract::RATE_LIMITED, "rate_limited");
    assert_eq!(body["spent"], false, "refused before the route ran: {body}");
    assert!(
        r.headers
            .iter()
            .any(|(k, v)| k == "retry-after" && v == "60"),
        "{:?}",
        r.headers
    );
    // its own window: the vouchers of the same address still pass
    let r = ready(svc.handle(from("203.0.113.9", "/v1/vouchers/redeem"), T));
    assert_ne!(r.status, 429);
    let r = ready(svc.handle(from("198.51.100.4", "/v1/checkout"), T));
    assert_ne!(r.status, 429, "another address");
    // ten minutes later the window is over
    let r = ready(svc.handle(
        from("203.0.113.9", "/v1/checkout"),
        T + WINDOW_SECS.to_i64() + 1,
    ));
    assert_ne!(r.status, 429);
}

/// TESTREVIEW27 limits_tests.rs:73: a request that names no address (the Worker without its
/// `cf-connecting-ip`) was never limited, so a flood without one passed every window. They share
/// one window now: the strict limit's worth passes, the next is refused, and a client with its
/// own address is not limited by them.
#[test]
fn requests_without_an_address_are_limited_together() {
    let (svc, _) = scripted(vec![]);
    let bare = || {
        let mut r = from("203.0.113.9", "/v1/checkout");
        r.client_ip = None;
        r
    };
    for _ in 0..Class::Strict.per_window() {
        let r = ready(svc.handle(bare(), T));
        assert_ne!(r.status, 429, "{}", String::from_utf8_lossy(&r.body));
    }
    let r = ready(svc.handle(bare(), T));
    assert_eq!(r.status, 429, "{}", String::from_utf8_lossy(&r.body));
    let r = ready(svc.handle(from("198.51.100.4", "/v1/checkout"), T));
    assert_ne!(r.status, 429, "an address of its own");
}

#[test]
fn a_client_stepping_through_its_ipv6_64_is_one_client() {
    let (svc, _) = scripted(vec![]);
    let n = Class::Strict.per_window();
    for i in 0..n {
        let ip = format!("2001:db8:7:7::{:x}", i + 1);
        let r = ready(svc.handle(from(&ip, "/v1/vouchers/redeem"), T));
        assert_ne!(r.status, 429, "{ip}");
    }
    let r = ready(svc.handle(from("2001:db8:7:7:abcd::1", "/v1/vouchers/redeem"), T));
    assert_eq!(r.status, 429, "the same /64");
}

/// REVIEW28 T1-2: the issuer-key list is open to anyone and reads and writes the control
/// database, so it is limited per client like the other grants: the grant window's worth passes,
/// the next is refused with the 60 s retry, and another address is not limited by it.
#[test]
fn t1_2_the_keys_route_is_limited_per_client() {
    let (svc, _) = scripted(vec![]);
    let keys = |ip: &str| Request {
        method: "GET".into(),
        ..from(ip, "/v1/tokens/keys")
    };
    for _ in 0..Class::Grant.per_window() {
        let r = ready(svc.handle(keys("203.0.113.9"), T));
        assert_ne!(r.status, 429, "{}", String::from_utf8_lossy(&r.body));
    }
    let r = ready(svc.handle(keys("203.0.113.9"), T));
    assert_eq!(r.status, 429);
    let body: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
    assert_eq!(body["error"], azlin_contract::RATE_LIMITED, "{body}");
    assert!(
        r.headers
            .iter()
            .any(|(k, v)| k == "retry-after" && v == "60"),
        "{:?}",
        r.headers
    );
    let r = ready(svc.handle(keys("198.51.100.4"), T));
    assert_ne!(r.status, 429, "another address");
}

#[test]
fn the_credentials_have_a_wider_window_of_their_own() {
    let (svc, _) = scripted(vec![]);
    for _ in 0..Class::Grant.per_window() {
        let r = ready(svc.handle(from("203.0.113.5", "/v1/drives/d_x/credentials"), T));
        assert_ne!(r.status, 429);
    }
    let r = ready(svc.handle(from("203.0.113.5", "/v1/drives/d_x/credentials"), T));
    assert_eq!(r.status, 429);
}

/// A limiter across isolates that refuses `refuse` and fails for `fail`, and what it was asked.
struct Across {
    refuse: &'static str,
    fail: &'static str,
    asked: Arc<Mutex<Vec<(Class, String)>>>,
}

impl Limiter for Across {
    fn allow<'a>(
        &'a self,
        class: Class,
        key: &'a str,
    ) -> azlin_proto::acme::BoxFut<'a, Result<bool, String>> {
        self.asked.lock().unwrap().push((class, key.to_string()));
        let answer = if key == self.fail {
            Err("the binding did not answer".to_string())
        } else {
            Ok(key != self.refuse)
        };
        Box::pin(async move { answer })
    }
}

#[test]
fn the_limit_across_isolates_refuses_and_a_limiter_that_fails_lets_the_request_through() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let across = Across {
        refuse: "checkout:2001:db8:1:2::/64",
        fail: "checkout:192.0.2.8",
        asked: asked.clone(),
    };
    let (svc, _) = scripted(vec![]);
    let svc = svc.with_limiter(Some(Box::new(across)));
    let r = ready(svc.handle(from("2001:db8:1:2::77", "/v1/checkout"), T));
    assert_eq!(
        r.status, 429,
        "refused across the isolates on the first request"
    );
    let r = ready(svc.handle(from("192.0.2.8", "/v1/checkout"), T));
    assert_ne!(r.status, 429, "a failed limiter lets it through");
    let r = ready(svc.handle(from("192.0.2.9", "/v1/drives/d_x/credentials"), T));
    assert_ne!(r.status, 429);
    let seen = asked.lock().unwrap().clone();
    assert_eq!(
        seen,
        vec![
            (Class::Strict, "checkout:2001:db8:1:2::/64".to_string()),
            (Class::Strict, "checkout:192.0.2.8".to_string()),
            (Class::Grant, "credentials:192.0.2.9".to_string()),
        ]
    );
    // a route without a limit asks nobody
    let r = ready(svc.handle(
        Request {
            method: "GET".into(),
            ..from("192.0.2.9", "/v1/tiers")
        },
        T,
    ));
    assert_ne!(r.status, 429);
    assert_eq!(asked.lock().unwrap().len(), 3, "a read asks no limiter");
}

#[test]
fn a_development_server_does_not_limit_the_local_stack_but_a_public_one_does() {
    let dev = service(true);
    for _ in 0..=Class::Strict.per_window() {
        let r = ready(dev.handle(from("127.0.0.1", "/v1/checkout"), T));
        assert_ne!(r.status, 429);
    }
    let public = service(false);
    let limited = (0..=Class::Strict.per_window())
        .map(|_| ready(public.handle(from("127.0.0.1", "/v1/checkout"), T)).status)
        .any(|s| s == 429);
    assert!(
        limited,
        "a server that is no dev server limits every address"
    );
}

/// TESTREVIEW27 (limits_tests.rs:73): the rate map keeps at most RATE_MAP_MAX windows and drops
/// one for a new address. The oldest was dropped, and the oldest is the client being limited: a
/// flood of other addresses freed it. The least counted is dropped now.
#[test]
fn a_limited_address_stays_limited_while_other_addresses_fill_the_map() {
    let (svc, _) = scripted(vec![]);
    let max = 3;
    for _ in 0..=max {
        svc.counted("checkout", max, "abuser", T);
    }
    assert!(svc.counted("checkout", max, "abuser", T), "limited");
    for i in 0..crate::RATE_MAP_MAX {
        assert!(!svc.counted("checkout", max, &format!("client-{i}"), T + 1));
    }
    assert!(
        svc.counted("checkout", max, "abuser", T + 2),
        "still limited once the map is full of other addresses"
    );
}

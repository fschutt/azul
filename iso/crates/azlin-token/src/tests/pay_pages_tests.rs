//! The pay site's pages (`pay.azlin.io`, served by this server): Stripe's card fields page for the
//! app's popover, its script, the bridge's answer to a browser, and the Worker's routes for them.

use azul_pay::bridge::{parse_bridge, BridgeMessage, Outcome};
use azul_pay::url::WebUrl;
use serde_json::Value;

use super::routes::{pay_page, pay_site_serves};
use super::stripe;
use crate::tests::{post, ready, service};
use crate::Request;

fn get(path: &str, query: Option<&str>) -> Request {
    Request {
        method: "GET".into(),
        query: query.map(String::from),
        ..post(path, "")
    }
}

fn header<'a>(r: &'a crate::Response, name: &str) -> &'a str {
    r.headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
        .unwrap_or("")
}

#[test]
fn the_card_page_pays_this_server_whatever_the_link_says() {
    let body = |account| {
        let r = pay_page("/fields/stripe/v1", account).expect("the page");
        (r.status, String::from_utf8_lossy(&r.body).into_owned())
    };
    let (status, html) = body(Some("pk_live_ours1"));
    assert_eq!(status, 200);
    assert!(html.contains("data-account=\"pk_live_ours1\""), "{html}");
    // no account, a secret key by mistake, and text that would change the page
    for account in [
        None,
        Some(""),
        Some("sk_live_secret"),
        Some("pk_live_x\"><script>"),
    ] {
        let (status, html) = body(account);
        assert_eq!(status, 404, "{account:?}: {html}");
        assert!(!html.contains("sk_live"), "{html}");
    }
    // a server without Stripe has no such page
    let r = ready(service(false).handle(get("/fields/stripe/v1", None), 0));
    assert_eq!(r.status, 404);
    // the script asks the page for the account and never the link
    let r = pay_page("/fields/stripe/v1.js", None).expect("the script");
    let js = String::from_utf8_lossy(&r.body).into_owned();
    assert!(js.contains("dataset.account"), "{js}");
    assert!(!js.contains("'pk'") && !js.contains("\"pk\""), "{js}");
}

#[test]
fn the_stripe_fields_page_loads_stripe_js_and_its_own_script_only() {
    let r = pay_page("/fields/stripe/v1", Some("pk_test_x")).expect("the page");
    assert_eq!(r.status, 200);
    assert_eq!(header(&r, "cross-origin-opener-policy"), "same-origin");
    assert!(
        header(&r, "content-type").starts_with("text/html"),
        "{:?}",
        r.headers
    );
    let csp = header(&r, "content-security-policy");
    for part in [
        "default-src 'none'",
        "script-src 'self' https://js.stripe.com https://*.js.stripe.com",
        "frame-src https://js.stripe.com https://*.js.stripe.com https://hooks.stripe.com",
        "connect-src https://api.stripe.com",
        "base-uri 'none'",
        "form-action 'none'",
        "frame-ancestors 'none'",
    ] {
        assert!(csp.split(';').any(|p| p.trim() == part), "{part} in {csp}");
    }
    assert!(
        !csp.contains("unsafe-eval") && !csp.contains("script-src 'unsafe-inline'"),
        "{csp}"
    );
    assert_eq!(header(&r, "referrer-policy"), "no-referrer");
    let html = String::from_utf8_lossy(&r.body).into_owned();
    // the Stripe.js of the API version the server pins (`2026-09-30.endive` -> `/endive/`)
    let release = stripe::VERSION.rsplit('.').next().unwrap_or("");
    let stripe_js = format!("<script src=\"https://js.stripe.com/{release}/stripe.js\"></script>");
    assert!(html.contains(&stripe_js), "{html}");
    assert!(
        html.contains("<script src=\"/fields/stripe/v1.js\" defer></script>"),
        "{html}"
    );
    assert_eq!(
        html.matches("<script").count(),
        2,
        "no other script, none inline: {html}"
    );
    assert!(html.contains("id=\"fields\""), "{html}");
}

#[test]
fn the_fields_script_speaks_the_bridge_over_stripes_checkout_elements() {
    let r = ready(service(false).handle(get("/fields/stripe/v1.js", None), 0));
    assert_eq!(r.status, 200);
    assert!(
        header(&r, "content-type").starts_with("text/javascript"),
        "{:?}",
        r.headers
    );
    let js = String::from_utf8_lossy(&r.body).into_owned();
    for needle in [
        "/_bridge/",
        "initCheckoutElementsSdk",
        "loadActions",
        "'if_required'",
        "hashchange",
    ] {
        assert!(js.contains(needle), "{needle}");
    }
}

#[test]
fn a_bridge_message_reaching_a_browser_gets_an_empty_answer() {
    let svc = service(false);
    let r = ready(svc.handle(get("/_bridge/ready", None), 0));
    assert_eq!((r.status, r.body.len()), (204, 0));
    let r = ready(svc.handle(get("/_bridge/result", Some("v=succeeded")), 0));
    assert_eq!(r.status, 204);
    assert_eq!(
        ready(svc.handle(get("/fields/other/v1", None), 0)).status,
        404
    );
}

#[test]
fn the_pay_site_serves_its_pages_and_nothing_of_the_api() {
    for path in [
        "/fields/stripe/v1",
        "/fields/stripe/v1.js",
        "/_bridge/ready",
        "/return/ok",
        "/return/pending",
    ] {
        assert!(pay_site_serves(path), "{path}");
    }
    for path in [
        "/v1/checkout",
        "/v1/drives",
        "/health",
        "/fields/stripe/v2",
        "/v1/pay/ck_1",
        "/",
    ] {
        assert!(!pay_site_serves(path), "{path}");
    }
}

/// The message sequences both card pages (the sandbox's and Stripe's) must send, as the app's
/// own parser reads them: what `pages/bridge_conformance.mjs` checks the pages against.
#[test]
fn the_conformance_sequences_are_messages_the_app_reads() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../pages/bridge_conformance.json")).expect("json");
    let read = |scenario: &str| -> Vec<BridgeMessage> {
        let list = fixture[scenario]
            .as_array()
            .unwrap_or_else(|| panic!("{scenario}"));
        list.iter()
            .map(|u| {
                let u = u.as_str().expect("a path");
                let url = WebUrl::parse(&format!("https://pay.azlin.io{u}")).expect("a URL");
                parse_bridge(&url).unwrap_or_else(|e| panic!("{u}: {e}"))
            })
            .collect()
    };
    let paid = vec![
        BridgeMessage::Ready,
        BridgeMessage::Complete(true),
        BridgeMessage::Result {
            outcome: Outcome::Succeeded,
            code: String::new(),
        },
    ];
    assert_eq!(read("success"), paid);
    assert_eq!(read("three_d_secure"), paid);
    assert_eq!(
        read("decline"),
        vec![
            BridgeMessage::Ready,
            BridgeMessage::Complete(true),
            BridgeMessage::Error {
                code: "card_declined".into(),
                message: String::new()
            },
            BridgeMessage::Result {
                outcome: Outcome::Failed,
                code: "card_declined".into()
            },
        ]
    );
}

#[test]
fn the_deployed_workers_point_the_popover_at_the_pay_site() {
    let toml = include_str!("../../../../azworker/token/wrangler.toml");
    // TESTREVIEW27 pay_pages_tests.rs:175: the `vars = ` line of the env's own section, cut at
    // the next table that is not one of its own (an env without one took its neighbour's)
    let env_line = |env: &str| {
        let header = format!("[env.{env}]");
        let at = toml.find(&header).unwrap_or_else(|| panic!("{env}"));
        let own = |l: &str| {
            l.starts_with(&format!("[env.{env}.")) || l.starts_with(&format!("[[env.{env}."))
        };
        toml[at + header.len()..]
            .lines()
            .take_while(|l| !l.starts_with('[') || own(l))
            .find(|l| l.starts_with("vars = "))
            .unwrap_or("")
            .to_string()
    };
    // the cut itself: a section without its own vars line reads none
    {
        let toml = "[env.a]\nname = 1\n\n[env.b]\nvars = { X = 1 }\n";
        let at = toml.find("[env.a]").unwrap() + "[env.a]".len();
        let line = toml[at..]
            .lines()
            .take_while(|l| !l.starts_with('['))
            .find(|l| l.starts_with("vars = "));
        assert_eq!(line, None);
    }
    for env in ["trial", "live"] {
        let vars = env_line(env);
        assert!(
            vars.contains("PAY_BASE_URL = \"https://pay.azlin.io\""),
            "{env}: {vars}"
        );
        assert!(
            vars.contains(
                "PROVIDER_STRIPE_FIELDS_PAGE = \"https://pay.azlin.io/fields/stripe/v1\""
            ),
            "{env}: {vars}"
        );
    }
    // one Worker answers on the pay site (two cannot share a custom domain); the pages are static
    let live = &toml[toml.find("[env.live]").unwrap_or(0)..];
    let live = &live[..live.find("\n[env.local]").unwrap_or(live.len())];
    assert!(
        live.contains("{ pattern = \"pay.azlin.io\", custom_domain = true }"),
        "{live}"
    );
    // the local stack keeps the sandbox's own fields page
    assert!(env_line("local").contains("PROVIDER_STRIPE_FIELDS_PAGE = \"\""));
}

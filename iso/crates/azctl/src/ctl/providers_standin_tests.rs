//! The stand-in server of a provider's API (`AZLIN_PROVIDER_API`) is sent the environment's
//! credentials only when it runs on this computer, and a body that is not JSON goes where the run's
//! transport says (REVIEW28 C2-11 b, c).

use super::super::stub_http::{Reply, StubServer};
use super::*;

/// A trial run whose provider API is `api` (a stand-in), with Cloudflare's token and account.
fn trial_run(api: &str) -> (std::sync::Arc<crate::ctx::Run>, crate::ctx::Entered) {
    crate::ctx::begin(
        crate::Io::new(std::io::sink(), std::io::sink())
            .with_var("AZLIN_PROVIDER_API", api)
            .with_var("AZLIN_SECRET_TRIAL_CLOUDFLARE_TOKEN", "cf-token")
            .with_var("AZLIN_SECRET_TRIAL_CLOUDFLARE_ACCOUNT_ID", "acc1"),
    )
}

fn answering() -> StubServer {
    StubServer::start(|_| Reply::json(200, json!({ "success": true, "result": [] })))
}

/// `localhost` and the loopback addresses are on this computer; a name or an address elsewhere,
/// and a base that is no URL, are not.
#[test]
fn c2_11_only_localhost_and_loopback_addresses_are_on_this_computer() {
    for here in [
        "http://127.0.0.1:8099",
        "http://127.1.2.3",
        "http://localhost:8099/",
        "http://LOCALHOST",
        "http://[::1]:8099",
    ] {
        assert!(loopback_base(here), "{here}");
    }
    for elsewhere in [
        "https://api.cloudflare.com",
        "http://203.0.113.9:8099",
        "http://mock.internal:8099",
        "http://127.0.0.1.nip.io",
        "http://localhost.example.com",
        "http://[2001:db8::1]:80",
        "not a url",
        "127.0.0.1:8099",
        "",
    ] {
        assert!(!loopback_base(elsewhere), "{elsewhere}");
    }
}

/// C2-11 (b): `AZLIN_PROVIDER_API` naming a server elsewhere sent a trial environment's real
/// provider credentials there, and the run succeeded against it. Now the call is refused before
/// anything is sent, and so is a probe.
#[tokio::test]
async fn c2_11_a_stand_in_elsewhere_is_sent_neither_a_call_nor_the_credentials() {
    let (_run, _entered) = trial_run("http://203.0.113.9:8099");
    let api = Api::new(CtlConfig::default(), "trial".into(), false);
    let e = api
        .call(&cloudflare(), "GET", "/zones", None)
        .await
        .expect_err("C2-11: the credentials went to a stand-in elsewhere");
    let said = format!("{e:#}");
    assert_eq!(out::kind_of(&e), out::USAGE, "{said}");
    assert!(
        said.contains("must be on this computer") && said.contains("203.0.113.9"),
        "{said}"
    );
    let probe = api.probe(&cloudflare(), "/zones").await;
    assert_eq!(probe.status, None);
    assert!(
        probe
            .error
            .as_deref()
            .is_some_and(|m| m.contains("must be on this computer")),
        "{probe:?}"
    );
}

/// A stand-in on this computer gets the credentials the environment has, on a call and a probe.
#[tokio::test]
async fn c2_11_a_stand_in_on_this_computer_gets_the_environments_credentials() {
    let server = answering();
    let (_run, _entered) = trial_run(&server.base);
    let api = Api::new(CtlConfig::default(), "trial".into(), false);
    api.call(&cloudflare(), "GET", "/zones", None)
        .await
        .expect("a call");
    let probe = api.probe(&cloudflare(), "/zones").await;
    assert_eq!(probe.status, Some(200), "{probe:?}");
    let seen = server.seen();
    assert_eq!(seen.len(), 2, "{seen:?}");
    for r in &seen {
        assert_eq!(r.path, "/cloudflare/zones");
        assert_eq!(r.header("authorization"), Some("Bearer cf-token"));
    }
}

/// C2-11 (c): a body that is not JSON is a call like the rest: it goes to the stand-in with its
/// content type and the credentials; it is recorded as a change a failure later can list.
#[tokio::test]
async fn c2_11_a_raw_body_goes_to_the_stand_in_with_its_content_type_and_is_a_recorded_change() {
    let server = answering();
    let (_run, _entered) = trial_run(&server.base);
    let api = Api::new(CtlConfig::default(), "trial".into(), false);
    let path = "/accounts/acc1/workers/scripts/azlin-token-trial";
    api.call_raw(
        &cloudflare(),
        "PUT",
        path,
        "multipart/form-data; boundary=azctl-b1",
        b"--azctl-b1--".to_vec(),
    )
    .await
    .expect("the upload");
    let seen = server.seen();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(seen[0].method, "PUT");
    assert_eq!(seen[0].path, format!("/cloudflare{path}"));
    assert_eq!(
        seen[0].header("content-type"),
        Some("multipart/form-data; boundary=azctl-b1")
    );
    assert_eq!(seen[0].header("authorization"), Some("Bearer cf-token"));
    assert_eq!(seen[0].body, b"--azctl-b1--");
    assert_eq!(api.applied().len(), 1, "{:?}", api.applied());
    assert!(api.applied()[0].contains(path), "{:?}", api.applied());
}

/// C2-11 (c): the recordings and a dry run answer a raw body too, whatever stand-in or API the
/// shell names: the upload of a Worker went to the real Cloudflare while the schedule and domain
/// calls of the same deploy were answered from the recordings.
#[tokio::test]
async fn c2_11_a_raw_body_is_answered_by_the_recordings_or_the_plan_never_sent() {
    let server = answering();
    let recordings = tempfile::tempdir().unwrap();
    let path = "/accounts/acc1/workers/scripts/azlin-token-trial";
    let (_run, _entered) = crate::ctx::begin(
        crate::Io::new(std::io::sink(), std::io::sink())
            .with_var("AZLIN_PROVIDER_API", &server.base)
            .with_var("AZLIN_PROVIDER_FIXTURES", recordings.path())
            .with_var("AZLIN_SECRET_TRIAL_CLOUDFLARE_TOKEN", "cf-token"),
    );
    let api = Api::new(CtlConfig::default(), "trial".into(), false);
    let e = api
        .call_raw(&cloudflare(), "PUT", path, "multipart/form-data", vec![1])
        .await
        .expect_err("no recording of this upload");
    assert!(format!("{e:#}").contains("no fixture for PUT"), "{e:#}");
    let plan = Api::new(CtlConfig::default(), "trial".into(), true);
    plan.call_raw(&cloudflare(), "PUT", path, "multipart/form-data", vec![1])
        .await
        .expect_err("a plan under recordings answers from them as well");
    assert!(server.seen().is_empty(), "{:?}", server.seen());
}

/// A plan with no recordings says the upload and sends nothing.
#[tokio::test]
async fn c2_11_a_planned_raw_body_is_said_not_sent() {
    let server = answering();
    let (_run, _entered) = trial_run(&server.base);
    let plan = Api::new(CtlConfig::default(), "trial".into(), true);
    plan.call_raw(
        &cloudflare(),
        "PUT",
        "/accounts/acc1/workers/scripts/azlin-token-trial",
        "multipart/form-data; boundary=b",
        vec![0; 12],
    )
    .await
    .expect("a plan");
    assert!(server.seen().is_empty(), "{:?}", server.seen());
    assert!(plan.applied().is_empty(), "a plan changes nothing");
    assert_eq!(plan.calls().len(), 1);
}

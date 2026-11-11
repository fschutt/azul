//! A create of a billed virtual server that may have been done though it failed is said, and listed
//! among what a run that stops did (REVIEW28 C2-10).

use super::super::stub_http::{Reply, StubServer};
use super::*;

/// A provider named `vms` of the type that creates virtual servers, in a trial environment.
fn creating() -> (CtlConfig, Configured) {
    let kind = providers::schema::types()
        .into_iter()
        .find(|t| t.can(Capability::Create))
        .expect("a provider type that creates virtual servers");
    let mut cfg = CtlConfig::default();
    cfg.envs
        .entry("trial".into())
        .or_default()
        .providers
        .insert(
            "vms".into(),
            providers::ProviderConfig {
                kind: kind.id.to_string(),
                fields: Default::default(),
            },
        );
    let p = providers::configured::named(&cfg, "trial", "vms").expect("the provider");
    (cfg, p)
}

/// The error of `resolve_server --create` when the provider's API answers every call with `status`
/// (a stand-in on this computer).
async fn create_answered(status: u16) -> anyhow::Error {
    let server =
        StubServer::start(move |_| Reply::json(status, json!({ "error": { "message": "no" } })));
    let (_run, _entered) = crate::ctx::begin(
        crate::Io::new(std::io::sink(), std::io::sink())
            .with_var("AZLIN_PROVIDER_API", &server.base),
    );
    let (cfg, p) = creating();
    let api = Api::new(cfg, "trial".into(), false);
    let ctl = Ctl::with_token("libsql://127.0.0.1:1?tls=0", None, "trial");
    resolve_server(
        &api,
        &ctl,
        &p,
        "vm-1",
        Some("small"),
        Some("loc-a"),
        None,
        Intent {
            name: "vm-1",
            allowed: None,
        },
    )
    .await
    .expect_err("the provider failed the create")
}

/// The provider answered 500: the POST was sent and nothing says whether the server was made. The
/// error says it may exist (and where to look), keeping the cause.
#[tokio::test]
async fn c2_10_a_create_the_provider_answered_with_a_server_error_may_have_been_done() {
    let e = create_answered(500).await;
    let said = format!("{e:#}");
    let unknown = e
        .downcast_ref::<CreateUnknown>()
        .expect("said to be unknown");
    assert_eq!(unknown.name, "vm-1");
    assert_eq!(unknown.provider, "vms");
    assert!(said.contains("may have been done"), "{said}");
    assert!(said.contains("azctl providers status"), "{said}");
    assert!(said.contains("500"), "the cause is kept: {said}");
}

/// A 4xx is the provider judging the request: nothing was made, and the error is as it came.
#[tokio::test]
async fn c2_10_a_create_the_provider_refused_was_not_done() {
    let e = create_answered(422).await;
    let said = format!("{e:#}");
    assert!(e.downcast_ref::<CreateUnknown>().is_none(), "{said}");
    assert!(said.contains("422"), "{said}");
    assert!(!said.contains("may have been done"), "{said}");
}

/// A run that stops after a create that may have been done lists it with its steps (`done` was
/// where a timed-out POST was absent): the error's record carries it.
#[tokio::test]
async fn c2_10_a_run_that_stops_lists_the_create_that_may_have_been_done() {
    let e = create_answered(502).await;
    let mut p = Progress::new();
    let e = note_create_unknown(&mut p, e);
    assert_eq!(p.completed().len(), 1, "{:?}", p.completed());
    assert!(p.completed()[0].starts_with("MAY HAVE BEEN DONE: the create of virtual server vm-1"));
    let said = format!("{:#}", p.fail(e));
    assert!(said.contains("stopped halfway"), "{said}");
    assert!(said.contains("MAY HAVE BEEN DONE"), "{said}");
    // an error that is no unknown create adds nothing
    let mut quiet = Progress::new();
    let plain = note_create_unknown(&mut quiet, anyhow::anyhow!("no IP"));
    assert!(quiet.completed().is_empty());
    assert_eq!(format!("{plain}"), "no IP");
}

/// No answer at all (a timeout, a dropped connection) is unknown too; so is any error that is not
/// a provider's refusal.
#[test]
fn c2_10_an_error_without_an_answer_is_an_unknown_create() {
    let (_cfg, p) = creating();
    let e = after_create(&p, "vm-2", anyhow::anyhow!("operation timed out"));
    assert!(e.downcast_ref::<CreateUnknown>().is_some());
    let refused = after_create(
        &p,
        "vm-2",
        super::super::out::err(super::super::out::DENIED, "POST /servers: 403 no"),
    );
    assert!(refused.downcast_ref::<CreateUnknown>().is_none());
}

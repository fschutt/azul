//! The ureq agents of a client: the strict agent refuses a host that has no hybrid group and names
//! the host and the groups; a host the caller named is reached by the second agent; the other hosts
//! stay with the strict one.

use azul_core::tls_testing::{serve_tls_classical_only, serve_tls_hybrid, TestCa};

use super::*;
use crate::unix_now;

fn roots_of(ca: &TestCa) -> ureq::tls::RootCerts {
    let cert = ureq::tls::Certificate::from_pem(ca.cert_pem.as_bytes()).expect("the root parses");
    ureq::tls::RootCerts::Specific(Arc::new(vec![cert]))
}

/// An agent around `provider` that trusts `ca`, as the callers build theirs.
fn make(ca: &TestCa) -> impl Fn(Arc<CryptoProvider>) -> ureq::Agent + Send + Sync + 'static {
    let roots = roots_of(ca);
    move |provider| {
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .unversioned_rustls_crypto_provider(provider)
            .root_certs(roots.clone())
            .build();
        let config = ureq::Agent::config_builder().tls_config(tls).http_status_as_error(false).build();
        ureq::Agent::with_parts(
            config,
            rustls_rustcrypto::ureq_connector::connector(8),
            ureq::unversioned::resolver::DefaultResolver::default(),
        )
    }
}

#[test]
fn a_strict_agent_refuses_a_host_with_no_hybrid_group_and_says_which_host_and_which_groups() {
    let ca = TestCa::new("azul test root agents classical");
    let (port, seen) = serve_tls_classical_only(ca.server_for_loopback());
    let agents = Agents::strict(make(&ca));
    let url = format!("https://127.0.0.1:{port}/x");
    let error = agents.for_url(&url).get(&url).call().expect_err("a host with no hybrid group is refused");
    let refusal = agents.refusal(&url, &error).expect("the refusal");
    assert_eq!(refusal.peer, "127.0.0.1");
    let words = agents.describe(&url, &error);
    for needed in ["tls-no-post-quantum-group", "127.0.0.1", "SecP384r1MLKEM1024", "X25519MLKEM768"] {
        assert!(words.contains(needed), "{needed}: {words}");
    }
    assert!(seen.recv().expect("seen").is_err(), "no request was read");
}

#[test]
fn a_host_the_caller_named_is_reached_by_the_second_agent_and_another_host_is_not() {
    let ca = TestCa::new("azul test root agents allowed");
    let (port, seen) = serve_tls_classical_only(ca.server_for_loopback());
    let tls = ClientTls::strict().allowing("127.0.0.1", "a test server that has no hybrid group", "the test", unix_now()).unwrap();
    let agents = Agents::new(tls, make(&ca));
    let url = format!("https://127.0.0.1:{port}/x");
    let mut reply = agents.for_url(&url).get(&url).call().expect("an allowed host is reached");
    assert_eq!(reply.status().as_u16(), 200);
    assert_eq!(reply.body_mut().read_to_string().expect("a body"), "ok");
    assert!(seen.recv().expect("seen").is_ok());
    // A name the caller did not name goes to the strict agent, whatever machine it is.
    assert!(agents.policy().is_strict_for("localhost", unix_now()));
}

#[test]
fn a_host_that_has_hybrid_groups_is_reached_by_the_strict_agent_and_a_bad_root_is_no_refusal() {
    let ca = TestCa::new("azul test root agents hybrid");
    let (port, _seen, groups) = serve_tls_hybrid(ca.server_for_loopback());
    let agents = Agents::strict(make(&ca));
    let url = format!("https://127.0.0.1:{port}/x");
    assert_eq!(agents.for_url(&url).get(&url).call().expect("hybrid is reached").status().as_u16(), 200);
    assert!(matches!(groups.recv().expect("group"), 0x11ED | 0x11EC));
    let other = TestCa::new("azul test root agents other");
    let (port, _seen, _groups) = serve_tls_hybrid(other.server_for_loopback());
    let url = format!("https://127.0.0.1:{port}/x");
    let error = agents.for_url(&url).get(&url).call().expect_err("a root that signed nothing here");
    assert!(agents.refusal(&url, &error).is_none(), "{error}");
}

#[test]
fn the_host_of_a_url_is_read_as_ureq_reads_it() {
    assert_eq!(host_of("https://Api.Example:8443/a?b=c").as_deref(), Some("api.example"));
    assert_eq!(host_of("https://[::1]:8443/").as_deref(), Some("::1"));
    assert_eq!(host_of("/just/a/path"), None);
    assert_eq!(host_of("not a url"), None);
}

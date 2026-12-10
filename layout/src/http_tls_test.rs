//! What the engine adds to the TLS connector of the provider crate: the limit of hosts and the
//! diagnostic of a full memory. The memory and the connector are tested in `rustls-rustcrypto-azul`
//! (`tests/kx_memory.rs`, `tests/ureq_connector.rs`); what a client does with them is in
//! `http_tls_hrr_test.rs`.

use std::time::Instant;

use rustls::pki_types::ServerName;
use rustls::NamedGroup;

use super::*;
use crate::http::{HttpClientConfig, DEFAULT_TLS_MEMORY_HOSTS};

fn host(name: &'static str) -> ServerName<'static> {
    ServerName::try_from(name).expect("a valid name")
}

fn said(text: &str) -> bool {
    azul_core::diagnostics::any_contains(text)
}

#[test]
fn a_full_memory_says_so_once_through_the_diagnostics() {
    let connector = memory_connector(3);
    let memory = connector.sessions().memory();
    let now = Instant::now();
    for name in [
        "h0.kx-full.example",
        "h1.kx-full.example",
        "h2.kx-full.example",
    ] {
        memory.remember(host(name), NamedGroup::X25519, now);
    }
    assert_eq!(memory.hosts(), 3);
    assert!(!said("h0.kx-full.example"));

    memory.remember(host("h3.kx-full.example"), NamedGroup::X25519, now);
    assert_eq!(memory.evicted(), 1);
    assert!(said("h0.kx-full.example is forgotten to make room"));

    // The next one is forgotten too, and not said again.
    memory.remember(host("h4.kx-full.example"), NamedGroup::X25519, now);
    assert_eq!(memory.evicted(), 2);
    assert!(!said("h1.kx-full.example is forgotten to make room"));
}

#[test]
fn the_setting_is_capped_at_its_limit_and_a_larger_one_is_said() {
    assert_eq!(capped_hosts(0), 0);
    assert_eq!(capped_hosts(1024), 1024);
    assert_eq!(
        capped_hosts(MAX_TLS_MEMORY_HOSTS),
        MAX_TLS_MEMORY_HOSTS as usize
    );
    assert!(!said("tls_memory_hosts is 70001"));
    assert_eq!(capped_hosts(70_001), MAX_TLS_MEMORY_HOSTS as usize);
    assert!(said("tls_memory_hosts is 70001, above the limit 65536"));
    assert_eq!(DEFAULT_TLS_MEMORY_HOSTS, 1024);
    assert_eq!(HttpClientConfig::default().tls_memory_hosts, 1024);
}

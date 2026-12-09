//! The memory of the key exchange group of each host, and the one configuration of the TLS
//! connector. The time is passed in, so the 24 hours of a hint take no time here.

use super::*;
use crate::http::{HttpClientConfig, DEFAULT_TLS_MEMORY_HOSTS};

fn host(name: &'static str) -> ServerName<'static> {
    ServerName::try_from(name).expect("a valid name")
}

fn said(text: &str) -> bool {
    azul_core::diagnostics::any_contains(text)
}

#[test]
fn a_group_is_given_back_for_the_host_that_took_it() {
    let memory = KxMemory::new(4, KX_HINT_LIFETIME);
    let now = Instant::now();
    memory.remember(host("a.kx-test.example"), NamedGroup::X25519MLKEM768, now);
    assert_eq!(
        memory.recall(&host("a.kx-test.example"), now),
        Some(NamedGroup::X25519MLKEM768)
    );
    assert_eq!(memory.recall(&host("b.kx-test.example"), now), None);
    // The last group set is the one given back.
    memory.remember(host("a.kx-test.example"), NamedGroup::X25519, now);
    assert_eq!(
        memory.recall(&host("a.kx-test.example"), now),
        Some(NamedGroup::X25519)
    );
    assert_eq!(memory.hosts(), 1);
}

#[test]
fn a_group_is_forgotten_after_the_lifetime_and_the_strongest_is_offered_again() {
    let memory = KxMemory::new(4, KX_HINT_LIFETIME);
    let set = Instant::now();
    memory.remember(host("a.kx-test.example"), NamedGroup::X25519, set);
    let just_before = set + KX_HINT_LIFETIME - Duration::from_secs(1);
    assert_eq!(
        memory.recall(&host("a.kx-test.example"), just_before),
        Some(NamedGroup::X25519)
    );
    assert_eq!(
        memory.recall(&host("a.kx-test.example"), set + KX_HINT_LIFETIME),
        None
    );
    assert_eq!(memory.hosts(), 0, "the entry is dropped, not kept");
    assert_eq!(KX_HINT_LIFETIME.as_secs(), 86_400, "24 hours");
}

#[test]
fn a_full_memory_forgets_the_host_set_longest_ago_and_says_so_once() {
    let memory = KxMemory::new(3, KX_HINT_LIFETIME);
    let now = Instant::now();
    for name in [
        "h0.kx-full.example",
        "h1.kx-full.example",
        "h2.kx-full.example",
    ] {
        memory.remember(host(name), NamedGroup::X25519, now);
    }
    assert_eq!(memory.hosts(), 3);
    assert_eq!(memory.evicted(), 0);
    assert!(!said("h0.kx-full.example"));

    memory.remember(host("h3.kx-full.example"), NamedGroup::X25519, now);
    assert_eq!(memory.hosts(), 3, "the memory does not grow past its size");
    assert_eq!(memory.evicted(), 1);
    assert_eq!(
        memory.recall(&host("h0.kx-full.example"), now),
        None,
        "the oldest is the one forgotten"
    );
    assert_eq!(
        memory.recall(&host("h1.kx-full.example"), now),
        Some(NamedGroup::X25519)
    );
    assert!(said("h0.kx-full.example is forgotten to make room"));

    // The next one is forgotten too, and not said again.
    memory.remember(host("h4.kx-full.example"), NamedGroup::X25519, now);
    assert_eq!(memory.evicted(), 2);
    assert_eq!(memory.recall(&host("h1.kx-full.example"), now), None);
    assert!(!said("h1.kx-full.example is forgotten to make room"));
}

#[test]
fn a_host_set_again_is_the_newest_and_does_not_push_another_out() {
    let memory = KxMemory::new(2, KX_HINT_LIFETIME);
    let now = Instant::now();
    memory.remember(host("a.kx-again.example"), NamedGroup::X25519, now);
    memory.remember(host("b.kx-again.example"), NamedGroup::X25519, now);
    memory.remember(host("a.kx-again.example"), NamedGroup::X25519MLKEM768, now);
    assert_eq!(memory.evicted(), 0, "a known host takes no new place");
    memory.remember(host("c.kx-again.example"), NamedGroup::X25519, now);
    assert_eq!(
        memory.recall(&host("b.kx-again.example"), now),
        None,
        "b was set longest ago"
    );
    assert_eq!(
        memory.recall(&host("a.kx-again.example"), now),
        Some(NamedGroup::X25519MLKEM768)
    );
}

#[test]
fn a_full_memory_drops_what_is_out_of_date_before_it_forgets_a_live_host() {
    let memory = KxMemory::new(2, KX_HINT_LIFETIME);
    let begin = Instant::now();
    memory.remember(host("old.kx-stale.example"), NamedGroup::X25519, begin);
    memory.remember(
        host("new.kx-stale.example"),
        NamedGroup::X25519,
        begin + KX_HINT_LIFETIME / 2,
    );
    let later = begin + KX_HINT_LIFETIME;
    memory.remember(host("third.kx-stale.example"), NamedGroup::X25519, later);
    assert_eq!(memory.evicted(), 0, "the out-of-date one made the room");
    assert_eq!(
        memory.recall(&host("new.kx-stale.example"), later),
        Some(NamedGroup::X25519)
    );
    assert_eq!(
        memory.recall(&host("third.kx-stale.example"), later),
        Some(NamedGroup::X25519)
    );
    assert_eq!(memory.recall(&host("old.kx-stale.example"), later), None);
}

#[test]
fn a_memory_of_no_hosts_remembers_nothing() {
    let memory = KxMemory::new(0, KX_HINT_LIFETIME);
    let now = Instant::now();
    memory.remember(host("a.kx-none.example"), NamedGroup::X25519, now);
    assert_eq!(memory.recall(&host("a.kx-none.example"), now), None);
    assert_eq!(memory.hosts(), 0);
}

#[test]
fn the_session_store_keeps_what_rustls_tells_it_until_the_lifetime_is_over() {
    let store = RememberingSessions::new(4, KX_HINT_LIFETIME);
    assert_eq!(store.kx_hint(&host("a.kx-store.example")), None);
    store.set_kx_hint(host("a.kx-store.example"), NamedGroup::X25519MLKEM768);
    assert_eq!(
        store.kx_hint(&host("a.kx-store.example")),
        Some(NamedGroup::X25519MLKEM768)
    );
    assert_eq!(store.memory().hosts(), 1);

    let forgetting = RememberingSessions::new(4, Duration::ZERO);
    forgetting.set_kx_hint(host("a.kx-store.example"), NamedGroup::X25519MLKEM768);
    assert_eq!(
        forgetting.kx_hint(&host("a.kx-store.example")),
        None,
        "a lifetime that is over"
    );

    let none = RememberingSessions::new(0, KX_HINT_LIFETIME);
    none.set_kx_hint(host("a.kx-store.example"), NamedGroup::X25519MLKEM768);
    assert_eq!(none.kx_hint(&host("a.kx-store.example")), None);
}

#[test]
fn the_store_does_not_print_its_tickets() {
    let text = format!("{:?}", RememberingSessions::new(4, KX_HINT_LIFETIME));
    assert!(text.starts_with("RememberingSessions"), "{text}");
    assert!(!text.contains("tickets"), "{text}");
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

fn listed(provider: &Arc<rustls::crypto::CryptoProvider>) -> ureq::tls::TlsConfigBuilder {
    TlsConfig::builder()
        .unversioned_rustls_crypto_provider(provider.clone())
        .root_certs(RootCerts::Specific(Arc::new(Vec::new())))
}

#[test]
fn one_configuration_serves_every_request_with_the_same_settings() {
    let connector = MemoryTlsConnector::new(8);
    let provider = Arc::new(rustls_rustcrypto::provider_hybrid());
    let tls = listed(&provider).build();
    let first = connector.config_for(&tls).expect("built").expect("served");
    // A request clones the agent's settings: the same configuration comes back, not a new one.
    let second = connector
        .config_for(&tls.clone())
        .expect("built")
        .expect("served");
    assert!(Arc::ptr_eq(&first, &second));
    assert!(first.enable_sni);
    // Nothing is remembered until a handshake ends: building the configuration sets no hint.
    assert_eq!(connector.sessions().memory().hosts(), 0);
}

#[test]
fn settings_that_differ_from_the_first_ones_go_to_the_connector_of_ureq() {
    let connector = MemoryTlsConnector::new(8);
    let provider = Arc::new(rustls_rustcrypto::provider_hybrid());
    assert!(connector
        .config_for(&listed(&provider).build())
        .expect("built")
        .is_some());
    assert!(connector
        .config_for(&listed(&provider).use_sni(false).build())
        .expect("checked")
        .is_none());
}

#[test]
fn settings_it_does_not_model_go_to_the_connector_of_ureq() {
    let connector = MemoryTlsConnector::new(8);
    let provider = Arc::new(rustls_rustcrypto::provider_hybrid());
    // Verification off, and the Mozilla roots: not served here.
    assert!(connector
        .config_for(&listed(&provider).disable_verification(true).build())
        .expect("checked")
        .is_none());
    let mozilla = TlsConfig::builder()
        .unversioned_rustls_crypto_provider(provider.clone())
        .root_certs(RootCerts::WebPki)
        .build();
    assert!(connector.config_for(&mozilla).expect("checked").is_none());
    // Nothing was built for them: the first served settings are still free.
    assert!(connector
        .config_for(&listed(&provider).build())
        .expect("built")
        .is_some());
}

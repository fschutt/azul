//! Tests for system Bonjour discovery (wire codec in `dns_wire_test.rs`). The lookup against a Mac's own
//! Bonjour needs a network that carries multicast and the Local Network permission, and is not tested.

use azul_css::AzString;

use super::*;
use crate::desktop::extra::iroh::{
    engine::Engine,
    types::{IrohConfig, IrohRelayMode},
};

fn config() -> IrohConfig {
    // Local discovery is off by default since 2e3f7fe856 (the Local Network prompt comes with a user gesture): this
    // test is about what the lookup does once it is asked for.
    IrohConfig::create(AzString::from_const_str("azul/iroh-bonjour-test/1"))
        .with_relay_mode(IrohRelayMode::Disabled)
        .with_local_discovery(true)
}

#[test]
fn an_iphone_looks_for_the_mac_and_announces_nothing() {
    assert!(!BonjourDiscovery.can_announce());
    let engine = Engine::bind_with(&config(), &BonjourDiscovery).expect("the endpoint binds");
    let status = engine.local_discovery_status();
    assert!(status.starts_with("on, looking only"), "{status}");
}

/// macOS test, off by default (`real-network-tests`): verifies Bonjour resolves an mDNS-announced endpoint ID to its bound addresses.
///
/// Requires a multicast network; the first run triggers the terminal's Local Network permission prompt.
///
/// Run with `cargo test -p azul-dll --lib --features iroh,real-network-tests -- bonjour_finds_what_the_mdns`.
#[cfg(target_os = "macos")]
#[test]
#[cfg_attr(not(feature = "real-network-tests"), ignore = "needs a Mac on a network that carries multicast, and the Local Network permission")]
fn bonjour_finds_what_the_mdns_lookup_announces() {
    use n0_future::StreamExt;

    let host = Engine::bind(&config()).expect("the host binds");
    eprintln!("host local discovery: {}", host.local_discovery_status());
    assert!(host.local_discovery_status().starts_with("on"));
    let host_id = host.endpoint_id();
    let id: EndpointId = host_id.parse().expect("an endpoint id");

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("a runtime");
    let started = Instant::now();
    let item = runtime
        .block_on(async {
            let mut stream = BonjourLookup.resolve(id).expect("a worker thread starts");
            tokio::time::timeout(Duration::from_secs(40), stream.next()).await
        })
        .expect("Bonjour answered within 40 s")
        .expect("the stream gave an item")
        .expect("the item is not an error");
    eprintln!(
        "found in {:?}: {:?}",
        started.elapsed(),
        item.ip_addrs().collect::<Vec<_>>()
    );
    assert_eq!(item.endpoint_id(), id);
    let ports: Vec<u16> = host.bound_sockets().iter().map(|s| s.port()).collect();
    assert!(
        item.ip_addrs().any(|addr| ports.contains(&addr.port())),
        "no found address has one of the host's ports {ports:?}: {:?}",
        item.ip_addrs().collect::<Vec<_>>()
    );
}

/// macOS test, off by default (`real-network-tests`): verifies the read-only Bonjour watch lists mDNS-announced endpoints, TXT updates, and departures.
///
/// The first run triggers the terminal's Local Network permission prompt.
///
/// Run with `cargo test -p azul-dll --lib --features iroh,real-network-tests -- bonjour_lists_what_the_mdns`.
#[cfg(target_os = "macos")]
#[test]
#[cfg_attr(not(feature = "real-network-tests"), ignore = "needs a Mac on a network that carries multicast, and the Local Network permission")]
fn bonjour_lists_what_the_mdns_lookup_announces_with_its_text() {
    let host = Engine::bind(
        &config().with_advertised(AzString::from_const_str("azreview/1;p=ab12;n=Studio Mac")),
    )
    .expect("the host binds");
    let phone = Engine::bind_with(&config(), &BonjourDiscovery).expect("the phone binds");
    let host_id = host.endpoint_id();

    let wait_for = |what: &str, limit: Duration, done: &dyn Fn() -> bool| {
        let started = Instant::now();
        while !done() {
            assert!(
                started.elapsed() < limit,
                "{what}: {}",
                phone.local_discovery_status()
            );
            std::thread::sleep(Duration::from_millis(200));
        }
    };
    let lists = |text: &str| {
        phone
            .nearby_peers()
            .iter()
            .any(|peer| peer.id.to_string() == host_id && peer.advertised == text)
    };

    wait_for("the watch lists the host", Duration::from_secs(60), &|| {
        lists("azreview/1;p=ab12;n=Studio Mac")
    });
    let peer = phone
        .nearby_peers()
        .into_iter()
        .find(|peer| peer.id.to_string() == host_id)
        .expect("listed");
    eprintln!("listed: {} {:?}", peer.advertised, peer.addresses);
    assert!(
        !peer.addresses.is_empty(),
        "a listed endpoint has an address a dial can use"
    );
    assert_eq!(phone.peer_count(), 0, "listing is not dialling");

    host.set_advertised("azreview/1;p=ab12;n=Studio Mac (renamed)");
    wait_for(
        "the watch hears the rename",
        Duration::from_secs(60),
        &|| lists("azreview/1;p=ab12;n=Studio Mac (renamed)"),
    );

    drop(host);
    wait_for(
        "the watch hears the host go",
        Duration::from_secs(200),
        &|| {
            phone
                .nearby_peers()
                .iter()
                .all(|peer| peer.id.to_string() != host_id)
        },
    );
}

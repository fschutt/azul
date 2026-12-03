//! Tests for system Bonjour discovery and manual macOS mDNS interop (wire codec in `dns_wire_test.rs`).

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

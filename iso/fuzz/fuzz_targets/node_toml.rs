#![no_main]
//! `node.toml`: parsing arbitrary text never panics; a parsed file survives a round trip.
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(s) = std::str::from_utf8(data) else { return };
    if let Ok(n) = azlin_proto::node_toml::NodeToml::parse(s) {
        let again = azlin_proto::node_toml::NodeToml::parse(&n.to_toml()).expect("round trip");
        assert_eq!(again.to_toml(), n.to_toml());
    }
});

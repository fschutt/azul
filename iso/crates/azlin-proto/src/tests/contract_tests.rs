//! The services and the apps are built from one tree: the shared contract is azul's `libs/contract`,
//! and iso/Cargo.toml names it and the payment crates by path.

use std::path::PathBuf;

#[test]
fn the_proto_codes_are_the_contracts() {
    // azlin-proto re-exports the contract's enum: one set of codes for the nodes, the token
    // server and the apps.
    let code: crate::AzlinError = azlin_contract::AzlinError::QuotaExceeded;
    assert_eq!(code.as_str(), "quota_exceeded");
    assert_eq!(
        crate::errors::AzlinError::parse("map_stale"),
        Some(crate::AzlinError::MapStale)
    );
}

#[test]
fn the_payment_crates_are_the_ones_the_apps_use() {
    // The methods registry and the payment sandbox are azul's crates: a copy under iso/crates
    // would drift from what the apps are built with.
    let iso = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manifest = std::fs::read_to_string(iso.join("Cargo.toml")).expect("iso/Cargo.toml");
    for (name, package, dir) in [
        ("azul-pay-methods", "azlin-pay-methods", "libs/pay-methods"),
        ("azul-pay-sandbox", "azlin-pay-sandbox", "apps/pay-sandbox"),
    ] {
        assert!(
            !iso.join("crates").join(name).exists(),
            "iso/crates/{name} is a copy of azul's crate"
        );
        let dep = format!("{name} = {{ package = \"{package}\", path = \"../{dir}\" }}");
        assert!(manifest.contains(&dep), "iso/Cargo.toml: want `{dep}`");
    }
}

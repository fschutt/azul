//! The services are built against one revision of the shared contract (azul's
//! `examples/azlin-contract`, a sibling checkout): `iso/AZUL_CONTRACT` names its contract version
//! and the digest of its golden fixtures, so a sibling checkout at another revision fails here
//! instead of in a client's hands.

use std::path::PathBuf;

fn expected() -> (u32, String) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../AZUL_CONTRACT");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{} cannot be read: {e}", path.display()));
    let mut contract = None;
    let mut fixtures = None;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .unwrap_or_else(|| panic!("AZUL_CONTRACT: {line:?} is not `key = value`"));
        match key.trim() {
            "contract" => contract = value.trim().parse::<u32>().ok(),
            "fixtures" => fixtures = Some(value.trim().to_string()),
            other => panic!("AZUL_CONTRACT: unknown key {other:?}"),
        }
    }
    (
        contract.expect("AZUL_CONTRACT names `contract = <n>`"),
        fixtures.expect("AZUL_CONTRACT names `fixtures = <digest>`"),
    )
}

#[test]
fn contract_rev_matches() {
    let (contract, fixtures) = expected();
    assert_eq!(
        azlin_contract::CONTRACT_VERSION,
        contract,
        "the sibling azul checkout speaks another contract than iso/AZUL_CONTRACT: check out the \
         azul revision this was built for, or update AZUL_CONTRACT with the change"
    );
    assert_eq!(
        azlin_contract::fixtures_digest(),
        fixtures,
        "the sibling azul checkout's golden fixtures are not the ones iso/AZUL_CONTRACT names"
    );
}

#[test]
fn the_proto_codes_are_the_contracts() {
    // azlin-proto re-exports the contract's enum: one set of codes for the nodes, the token
    // server and the apps.
    let code: crate::AzlinError = azlin_contract::AzlinError::QuotaExceeded;
    assert_eq!(code.as_str(), "quota_exceeded");
    assert_eq!(crate::errors::AzlinError::parse("map_stale"), Some(crate::AzlinError::MapStale));
}

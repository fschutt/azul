use azul_crypto::rng::testing::SeqRng;

use super::*;

fn rng() -> SeqRng {
    SeqRng::counting(1, 256)
}

#[test]
fn owner_keys_round_trip_through_their_text() {
    let keys = OwnerKeys::generate(Suite::V1, &mut rng()).unwrap();
    let text = keys.to_text();
    assert!(text.starts_with("azproxy-owner-key 1\nsuite 1\nroot "));
    let again = OwnerKeys::from_text(&text).unwrap();
    assert_eq!(*again.root, *keys.root);
    assert_eq!(*again.slot_secret, *keys.slot_secret);
    assert_eq!(*again.signing_seed, *keys.signing_seed);
    assert_eq!(again.slot_public(), keys.slot_public());
    assert_eq!(again.signer_public(), keys.signer_public());
}

#[test]
fn the_three_secrets_differ() {
    let keys = OwnerKeys::generate(Suite::V1, &mut rng()).unwrap();
    assert_ne!(*keys.root, *keys.slot_secret);
    assert_ne!(*keys.slot_secret, *keys.signing_seed);
}

#[test]
fn a_bridge_key_round_trips() {
    let key = BridgeKey::generate(Suite::V1, &mut rng()).unwrap();
    let again = BridgeKey::from_text(&key.to_text()).unwrap();
    assert_eq!(*again.slot_secret, *key.slot_secret);
    assert_eq!(public_from_text(&public_text(&key.slot_public())).unwrap(), key.slot_public());
}

#[test]
fn debug_prints_no_key() {
    let keys = OwnerKeys::generate(Suite::V1, &mut rng()).unwrap();
    assert_eq!(format!("{keys:?}"), "OwnerKeys(..)");
    let key = BridgeKey::generate(Suite::V1, &mut rng()).unwrap();
    assert_eq!(format!("{key:?}"), "BridgeKey(..)");
}

#[test]
fn the_reader_is_strict() {
    let keys = OwnerKeys::generate(Suite::V1, &mut rng()).unwrap();
    let good = keys.to_text().to_string();
    let code = |text: &str| OwnerKeys::from_text(text).unwrap_err().code;
    assert_eq!(code(&format!("{good}extra deadbeef\n")), "sdt-key-file");
    assert_eq!(code(&good.replace("azproxy-owner-key 1", "azproxy-owner-key 2")), "sdt-key-file-version");
    assert_eq!(code(&good.replace("suite 1", "suite 9")), "sdt-reject-suite");
    assert_eq!(code(&good.replace("suite 1", "suite one")), "sdt-key-file");
    assert_eq!(code(&good.replace("root ", "toor ")), "sdt-key-file");
    assert_eq!(code("azproxy-bridge-key 1\nsuite 1\nslot 00\n"), "sdt-key-file");
    assert_eq!(code(""), "sdt-key-file");
    let upper = good.replace(&hex(&*keys.root), &hex(&*keys.root).to_uppercase());
    assert_eq!(code(&upper), "sdt-key-file");
    assert_eq!(code(&format!("{good}{}", "x".repeat(2000))), "sdt-key-file");
    let short: String = good.lines().take(3).collect::<Vec<_>>().join("\n");
    assert_eq!(code(&short), "sdt-key-file");
}

#[test]
fn an_owner_file_is_not_a_bridge_file() {
    let owner = OwnerKeys::generate(Suite::V1, &mut rng()).unwrap();
    assert_eq!(BridgeKey::from_text(&owner.to_text()).unwrap_err().code, "sdt-key-file");
}

#[test]
fn a_public_key_needs_exactly_64_digits() {
    assert!(public_from_text("00").is_err());
    assert!(public_from_text(&"ab".repeat(32)).is_ok());
    assert!(public_from_text(&format!("{}\n", "ab".repeat(32))).is_ok());
}

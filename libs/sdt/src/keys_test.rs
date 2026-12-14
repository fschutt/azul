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
    assert_eq!(again.publisher(), keys.publisher());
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
fn a_public_key_needs_the_digits_of_a_suite() {
    assert!(public_from_text("00").is_err());
    assert!(public_from_text("").is_err());
    assert!(public_from_text(&"ab".repeat(32)).is_ok());
    assert!(public_from_text(&format!("{}\n", "ab".repeat(32))).is_ok());
    assert!(public_from_text(&"ab".repeat(33)).is_err());
    assert!(public_from_text(&"AB".repeat(32)).is_err());
    assert!(public_from_text(&"ab".repeat(Suite::V3.slot_public_bytes())).is_ok());
    assert!(public_from_text(&"ab".repeat(Suite::V3.slot_public_bytes() - 1)).is_err());
    assert!(public_from_text(&format!("{}a", "ab".repeat(32))).is_err());
}

#[test]
fn the_secrets_of_suite_three_are_32_bytes_like_those_of_suite_one_and_only_the_public_keys_are_large() {
    let v1 = OwnerKeys::generate(Suite::V1, &mut rng()).unwrap();
    let v3 = OwnerKeys::generate(Suite::V3, &mut rng()).unwrap();
    assert_eq!(*v3.root, *v1.root);
    assert_eq!(*v3.slot_secret, *v1.slot_secret);
    assert_eq!(*v3.signing_seed, *v1.signing_seed);
    assert_eq!(v3.to_text().replace("suite 3", "suite 1"), *v1.to_text());
    assert!(v3.to_text().len() < MAX_KEY_FILE_BYTES);
    assert_eq!(v1.slot_public().len(), 32);
    assert_eq!(v3.slot_public().len(), Suite::V3.slot_public_bytes());
    assert!(v3.slot_public().len() > 1000);
    assert_ne!(v3.publisher(), v1.publisher());
    // another computer that reads the same file makes the same public keys
    let again = OwnerKeys::from_text(&v3.to_text()).unwrap();
    assert_eq!(again.suite, Suite::V3);
    assert_eq!(again.slot_public(), v3.slot_public());
    assert_eq!(again.publisher(), v3.publisher());
    let key = BridgeKey::generate(Suite::V3, &mut rng()).unwrap();
    let text = public_text(&key.slot_public());
    assert_eq!(text.len(), 2 * Suite::V3.slot_public_bytes());
    assert_eq!(public_from_text(&text).unwrap(), key.slot_public());
    assert_eq!(BridgeKey::from_text(&key.to_text()).unwrap().slot_public(), key.slot_public());
    assert!(key.to_text().starts_with("azproxy-bridge-key 1\nsuite 3\nslot "));
}

#[test]
fn a_suite_that_this_build_does_not_know_is_refused_in_a_key_file() {
    let good = OwnerKeys::generate(Suite::V3, &mut rng()).unwrap().to_text().to_string();
    assert_eq!(OwnerKeys::from_text(&good.replace("suite 3", "suite 2")).unwrap_err().code, "sdt-reject-suite");
    assert_eq!(OwnerKeys::from_text(&good.replace("suite 3", "suite 4")).unwrap_err().code, "sdt-reject-suite");
    assert!(OwnerKeys::from_text(&good).is_ok());
}

#[test]
fn a_proxy_announces_its_key_under_the_newest_suite_whatever_suite_its_file_names() {
    let old = BridgeKey::generate(Suite::V1, &mut rng()).unwrap();
    let new = BridgeKey::generate(Suite::V3, &mut rng()).unwrap();
    assert_eq!(*old.slot_secret, *new.slot_secret);
    assert_eq!(old.slot_public().len(), 32);
    assert_eq!(old.announced_public().unwrap(), new.slot_public(), "the same secret, announced under suite 3");
    assert_eq!(new.announced_public().unwrap(), new.slot_public());
    assert_eq!(Suite::of_public_len(old.announced_public().unwrap().len()), Some(Suite::DEFAULT));
    // the file of suite 1 is read as it was, and keeps its suite
    assert_eq!(BridgeKey::from_text(&old.to_text()).unwrap().suite, Suite::V1);
}

#[test]
fn the_most_digits_of_a_public_key_are_those_of_the_largest_suite() {
    assert_eq!(public_digits_max(), 2 * Suite::V3.slot_public_bytes());
    assert!(public_digits_max() > 300, "more than the 300 characters that a value of a script is cut at");
}

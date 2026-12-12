//! Key ids: the hex form, the bundle id, the component id.

use super::*;

#[test]
fn key_id_hex_round_trips_and_rejects_bad_text() {
    let id = KeyId::of_bundle(SuiteId(5), b"bundle");
    let hex = id.to_hex();
    assert_eq!(hex.len(), 32);
    assert_eq!(KeyId::from_hex(&hex), Some(id));
    assert_eq!(KeyId::from_hex(&hex.to_uppercase()), Some(id));
    assert_eq!(KeyId::from_hex("zz"), None);
    assert_eq!(KeyId::from_hex(&hex[..30]), None);
    assert_eq!(KeyId::NONE.to_hex(), "00000000000000000000000000000000");
}

#[test]
fn the_bundle_id_is_sha384_of_the_suite_and_the_bundle() {
    let id = KeyId::of_bundle(SuiteId(5), b"bundle");
    let mut input = vec![0u8, 5];
    input.extend_from_slice(b"bundle");
    assert_eq!(&sha384(&input)[..16], &id.0);
    assert_ne!(id, KeyId::of_bundle(SuiteId(3), b"bundle"));
}

#[test]
fn a_component_id_depends_on_the_algorithm_the_version_and_the_key() {
    let a = component_key_id(Component::new(ED25519, 1), b"key");
    assert_ne!(a, component_key_id(Component::new(ML_DSA_87, 1), b"key"));
    assert_ne!(a, component_key_id(Component::new(ED25519, 2), b"key"));
    assert_ne!(a, component_key_id(Component::new(ED25519, 1), b"other"));
}

#[test]
fn the_number_space_is_the_audits() {
    assert_eq!((ED25519.0, ML_DSA_65.0, ML_DSA_87.0, SLH_DSA_SHAKE_256S.0), (1, 2, 3, 4));
    assert_eq!((X25519.0, P384_ECDH.0, ML_KEM_768.0, ML_KEM_1024.0, FRODO_KEM_1344_SHAKE.0), (16, 17, 18, 19, 20));
    assert_eq!((CLASSIC_MCELIECE_8192128.0, HQC_256.0), (21, 22));
    assert_eq!((SHA256.0, SHA384.0, SHA512.0, SHA3_512.0, BLAKE3_256.0), (32, 33, 34, 35, 36));
    assert_eq!((XCHACHA20_POLY1305.0, AES_256_GCM.0, ARGON2ID.0), (48, 49, 64));
}

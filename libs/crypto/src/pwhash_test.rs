//! Password hashing: the RFC 9106 vector, the caps, and the choice of a cost.

use super::*;

const LIGHT: KdfCost = KdfCost { memory_kib: 64, passes: 1, lanes: 1 };

#[test]
fn argon2id_matches_rfc_9106_section_5_3() {
    // RFC 9106 section 5.3: password 32 x 0x01, salt 16 x 0x02, secret 8 x 0x03, data 12 x 0x04,
    // 32 KiB, 3 passes, 4 lanes, 32 bytes of tag. Also checked with the Python `cryptography` package.
    let cost = KdfCost { memory_kib: 32, passes: 3, lanes: 4 };
    let tag = argon2id(&[1u8; 32], &[2u8; 16], &[3u8; 8], &[4u8; 12], &cost).unwrap();
    assert_eq!(crate::vectors::encode_hex(&*tag), "0d640df58d78766c08c037a34a8b53c9d01ef0452d75b65eb52520e96b01e659");
}

#[test]
fn the_password_hash_is_deterministic_and_depends_on_every_input() {
    let policy = Policy::strongest();
    let base = password_hash(&policy, b"correct horse", b"0123456789abcdef", &LIGHT).unwrap();
    assert_eq!(base, password_hash(&policy, b"correct horse", b"0123456789abcdef", &LIGHT).unwrap());
    assert_ne!(base, password_hash(&policy, b"correct horsf", b"0123456789abcdef", &LIGHT).unwrap());
    assert_ne!(base, password_hash(&policy, b"correct horse", b"0123456789abcdeg", &LIGHT).unwrap());
    let more = KdfCost { passes: 2, ..LIGHT };
    assert_ne!(base, password_hash(&policy, b"correct horse", b"0123456789abcdef", &more).unwrap());
}

#[test]
fn the_inputs_are_capped_with_a_diagnostic() {
    let policy = Policy::strongest();
    assert_eq!(password_hash(&policy, b"pw", b"short", &LIGHT).unwrap_err(), CryptoError::Malformed("kdf-salt"));
    assert_eq!(password_hash(&policy, b"pw", &[0u8; 1025], &LIGHT).unwrap_err(), CryptoError::Malformed("kdf-salt"));
    let long = vec![b'x'; 4097];
    assert_eq!(password_hash(&policy, &long, b"0123456789abcdef", &LIGHT).unwrap_err(), CryptoError::TooLarge { what: "password", len: 4097, max: 4096 });
    // An empty password is a valid input (the caller decides whether to allow it).
    assert!(password_hash(&policy, b"", b"0123456789abcdef", &LIGHT).is_ok());
}

#[test]
fn a_hostile_slot_cannot_ask_for_the_moon() {
    let policy = Policy::strongest();
    let ask = |cost: KdfCost| password_hash(&policy, b"pw", b"0123456789abcdef", &cost).unwrap_err();
    assert!(matches!(ask(KdfCost { memory_kib: u32::MAX, ..LIGHT }), CryptoError::CostOutOfRange { what: "kdf-memory-kib", .. }));
    assert!(matches!(ask(KdfCost { passes: 0, ..LIGHT }), CryptoError::CostOutOfRange { what: "kdf-passes", .. }));
    assert!(matches!(ask(KdfCost { passes: 65, ..LIGHT }), CryptoError::CostOutOfRange { what: "kdf-passes", .. }));
    assert!(matches!(ask(KdfCost { lanes: 0, ..LIGHT }), CryptoError::CostOutOfRange { what: "kdf-lanes", .. }));
    assert!(matches!(ask(KdfCost { lanes: 17, ..LIGHT }), CryptoError::CostOutOfRange { what: "kdf-lanes", .. }));
    assert!(matches!(ask(KdfCost { memory_kib: 7, ..LIGHT }), CryptoError::CostOutOfRange { what: "kdf-memory-kib", .. }));
}

#[test]
fn an_old_slot_below_the_floor_still_opens_and_is_flagged() {
    let policy = Policy::strongest();
    assert!(LIGHT.below_floor(&policy.limits));
    assert!(password_hash(&policy, b"pw", b"0123456789abcdef", &LIGHT).is_ok());
    assert!(!COST_PHONE.below_floor(&policy.limits));
    assert!(!COST_DESKTOP.below_floor(&policy.limits));
}

#[test]
fn the_cost_for_a_new_slot_is_the_most_the_weakest_device_affords() {
    let policy = Policy::strongest();
    let mib = |n: u64| DeviceMemory { max_kib: n * 1024 };
    assert_eq!(password_cost_for(&policy, mib(512)).unwrap(), COST_PHONE);
    assert_eq!(password_cost_for(&policy, mib(1024)).unwrap(), COST_DESKTOP);
    assert_eq!(password_cost_for(&policy, mib(16 * 1024)).unwrap(), COST_DESKTOP, "never above 1 GiB");
    assert_eq!(password_cost_for(&policy, mib(700)).unwrap(), KdfCost { memory_kib: 700 * 1024, passes: 3, lanes: 4 });
    assert_eq!(password_cost_for(&policy, mib(512)).unwrap().memory_kib, 512 * 1024, "exactly the floor");
    // Odd sizes are rounded down to a multiple of 8 * lanes KiB.
    assert_eq!(password_cost_for(&policy, DeviceMemory { max_kib: 700_001 }).unwrap().memory_kib, 700_000);
}

#[test]
fn a_device_below_the_floor_cannot_enrol_a_password_slot() {
    let policy = Policy::strongest();
    let error = password_cost_for(&policy, DeviceMemory { max_kib: 100 * 1024 }).unwrap_err();
    assert_eq!(error, CryptoError::CostOutOfRange { what: "kdf-memory-kib", value: 100 * 1024, min: 512 * 1024, max: 1024 * 1024 });
    assert_eq!(error.code(), "crypto-cost-out-of-range");
}

#[test]
fn the_floor_of_a_new_slot_is_the_memory_of_the_phone_cost() {
    let policy = Policy::strongest();
    assert_eq!(policy.limits.min_new_kdf_memory_kib, COST_PHONE.memory_kib);
    let weaker = KdfCost { memory_kib: 256 * 1024, ..COST_PHONE };
    assert!(weaker.below_floor(&policy.limits), "the 256 MiB cost of before is flagged for rotation");
    let error = password_cost_for(&policy, DeviceMemory { max_kib: 300 * 1024 }).unwrap_err();
    assert!(matches!(error, CryptoError::CostOutOfRange { what: "kdf-memory-kib", .. }), "{error:?}");
}

//! The working memory of Argon2id in the caller's hands: the same bytes as the one-shot call, a
//! memory that is wiped and taken again, and the checks that run before any memory is touched.

use super::*;

const LIGHT: KdfCost = KdfCost { memory_kib: 64, passes: 1, lanes: 1 };

#[test]
fn a_call_with_its_own_memory_gives_the_bytes_of_the_one_shot_call() {
    let policy = Policy::strongest();
    let one_shot = password_hash(&policy, b"correct horse", b"0123456789abcdef", &LIGHT).unwrap();
    let mut memory = KdfMemory::try_new(&LIGHT).unwrap();
    let own = password_hash_in(&policy, b"correct horse", b"0123456789abcdef", &LIGHT, &mut memory).unwrap();
    assert_eq!(one_shot, own);
}

#[test]
fn the_memory_serves_a_second_run_and_a_run_after_it_was_wiped() {
    let policy = Policy::strongest();
    let fresh = password_hash(&policy, b"battery staple", b"fedcba9876543210", &LIGHT).unwrap();
    let mut memory = KdfMemory::try_new(&LIGHT).unwrap();
    let first = password_hash_in(&policy, b"another password", b"fedcba9876543210", &LIGHT, &mut memory).unwrap();
    assert_ne!(first, fresh);
    // The second run starts with the memory the first one left: the result is the fresh one.
    let second = password_hash_in(&policy, b"battery staple", b"fedcba9876543210", &LIGHT, &mut memory).unwrap();
    assert_eq!(second, fresh);
    memory.zeroize();
    let third = password_hash_in(&policy, b"battery staple", b"fedcba9876543210", &LIGHT, &mut memory).unwrap();
    assert_eq!(third, fresh);
}

#[test]
fn the_memory_grows_for_a_larger_cost_and_is_taken_by_the_cost() {
    let policy = Policy::strongest();
    let larger = KdfCost { memory_kib: 256, passes: 2, lanes: 2 };
    let mut memory = KdfMemory::try_new(&LIGHT).unwrap();
    let grown = password_hash_in(&policy, b"pw", b"0123456789abcdef", &larger, &mut memory).unwrap();
    assert_eq!(grown, password_hash(&policy, b"pw", b"0123456789abcdef", &larger).unwrap());
}

#[test]
fn a_cost_over_the_caps_is_refused_before_any_memory_is_touched() {
    let policy = Policy::strongest();
    let mut memory = KdfMemory::try_new(&LIGHT).unwrap();
    let huge = KdfCost { memory_kib: policy.limits.max_kdf_memory_kib + 8, passes: 1, lanes: 1 };
    let error = password_hash_in(&policy, b"pw", b"0123456789abcdef", &huge, &mut memory).unwrap_err();
    assert!(matches!(error, CryptoError::CostOutOfRange { what: "kdf-memory-kib", .. }));
    let lanes = KdfCost { memory_kib: 64, passes: 1, lanes: policy.limits.max_kdf_lanes + 1 };
    assert!(matches!(
        password_hash_in(&policy, b"pw", b"0123456789abcdef", &lanes, &mut memory).unwrap_err(),
        CryptoError::CostOutOfRange { what: "kdf-lanes", .. }
    ));
    assert_eq!(
        password_hash_in(&policy, b"pw", b"short", &LIGHT, &mut memory).unwrap_err(),
        CryptoError::Malformed("kdf-salt")
    );
}

#[test]
fn a_cost_argon2_refuses_is_an_error_and_not_a_panic() {
    // Below 8 blocks per lane.
    let tiny = KdfCost { memory_kib: 4, passes: 1, lanes: 4 };
    assert_eq!(KdfMemory::try_new(&tiny).err(), Some(CryptoError::Malformed("kdf-cost")));
}

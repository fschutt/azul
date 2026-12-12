//! The ids of the crypto audit (the number space is `azlin-crypto`'s) and the content id. The
//! signature registry, the suites and the verifiers moved to `azlin-crypto`; its tests hold them.

use super::*;

#[test]
fn the_numbers_are_the_ones_of_the_crypto_audit() {
    assert_eq!(
        [ED25519.0, ML_DSA_65.0, ML_DSA_87.0, SLH_DSA_SHAKE_256S.0],
        [1, 2, 3, 4]
    );
    assert_eq!(
        [SHA256.0, SHA384.0, SHA512.0, SHA3_512.0, BLAKE3_256.0],
        [32, 33, 34, 35, 36]
    );
}

#[test]
fn the_hash_ids_are_in_the_hash_range_and_each_has_an_algorithm() {
    for id in [SHA256, SHA384, SHA512, SHA3_512, BLAKE3_256] {
        assert!((32..48).contains(&id.0));
        assert_eq!(HashAlg::from_id(id).map(HashAlg::id), Ok(id));
    }
    for id in [
        ED25519,
        ML_DSA_65,
        ML_DSA_87,
        SLH_DSA_SHAKE_256S,
        AlgId(9999),
    ] {
        assert!(HashAlg::from_id(id).is_err(), "{id:?} is no hash");
    }
}

#[test]
fn the_default_hash_is_sha384() {
    let hash = default_hash();
    assert_eq!(hash.id(), SHA384);
    assert_eq!(hash.digest_len(), 48);
    assert!(hash.for_ids());
}

#[test]
fn old_and_keyed_hashes_stay_readable_but_are_not_for_new_ids() {
    for id in [SHA256, BLAKE3_256] {
        let known = HashAlg::from_id(id).expect("registered");
        assert_eq!(known.digest_len(), 32);
        assert!(!known.for_ids());
    }
    assert!(!HashId {
        alg: SHA256,
        digest: vec![0; 32]
    }
    .is_for_new_ids());
    assert!(HashId {
        alg: SHA384,
        digest: vec![0; 48]
    }
    .is_for_new_ids());
    assert!(HashId {
        alg: SHA3_512,
        digest: vec![0; 64]
    }
    .is_for_new_ids());
    // An unknown algorithm is not for new ids.
    assert!(!HashId {
        alg: AlgId(77),
        digest: vec![0; 5]
    }
    .is_for_new_ids());
}

#[test]
fn a_hash_id_knows_its_length_and_carries_an_unknown_one() {
    let id = |alg, len| HashId {
        alg,
        digest: vec![0; len],
    };
    assert!(id(SHA256, 32).well_formed());
    assert!(!id(SHA256, 31).well_formed());
    assert!(id(SHA384, 48).well_formed());
    assert!(!id(SHA384, 32).well_formed());
    // An algorithm this build does not know is carried, not judged; only the cap applies.
    assert!(id(AlgId(77), 5).well_formed());
    assert!(!id(AlgId(77), MAX_DIGEST_BYTES + 1).well_formed());
}

#[test]
fn a_hash_id_is_the_same_json_as_before_the_switch() {
    let id = HashId {
        alg: SHA384,
        digest: vec![1, 2, 3],
    };
    let json = serde_json::to_string(&id).unwrap_or_default();
    assert_eq!(json, "{\"alg\":33,\"digest\":[1,2,3]}");
    let back: Result<HashId, _> = serde_json::from_str(&json);
    assert_eq!(back.ok(), Some(id));
}

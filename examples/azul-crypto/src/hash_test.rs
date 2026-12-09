//! Hashes: the vectors, the roles, the id table.

use super::*;
use crate::vectors::{decode_hex, with_prefix};

fn alg_of(name: &str) -> HashAlg {
    match name {
        "sha256" => HashAlg::Sha256,
        "sha384" => HashAlg::Sha384,
        "sha512" => HashAlg::Sha512,
        _ => HashAlg::Sha3_512,
    }
}

#[test]
fn the_fips_vectors_match() {
    let mut count = 0;
    for kat in with_prefix("sha") {
        let name = kat.name.split('-').next().unwrap_or("");
        let name = if kat.name.starts_with("sha3-512") { "sha3" } else { name };
        let message = kat.bytes("message").unwrap();
        let digest = kat.bytes("digest").unwrap();
        assert_eq!(hash(alg_of(name), &message).bytes, digest, "{}", kat.name);
        count += 1;
    }
    assert_eq!(count, 8);
}

#[test]
fn roles_pick_sha384_except_keyed() {
    for role in [HashRole::Content, HashRole::Id, HashRole::Transcript] {
        assert_eq!(hash_role(role, b"x").alg, SHA384);
        assert_eq!(hash_role(role, b"x").bytes.len(), 48);
    }
    assert_eq!(hash_role(HashRole::Keyed, b"x").alg, BLAKE3_256);
    assert_eq!(hash_role(HashRole::Keyed, b"x").bytes.len(), 32);
}

#[test]
fn parts_equal_the_concatenation() {
    let whole = hash(HashAlg::Sha512, b"abcdef");
    assert_eq!(hash_parts(HashAlg::Sha512, &[b"abc", b"", b"def"]), whole);
}

#[test]
fn ids_round_trip_and_unknown_ids_are_errors() {
    for alg in [HashAlg::Sha256, HashAlg::Sha384, HashAlg::Sha512, HashAlg::Sha3_512, HashAlg::Blake3] {
        assert_eq!(HashAlg::from_id(alg.id()), Ok(alg));
        assert_eq!(hash(alg, b"").bytes.len(), alg.digest_len());
    }
    assert_eq!(HashAlg::from_id(AlgId(99)), Err(CryptoError::UnknownAlg(99)));
}

#[test]
fn only_the_strong_hashes_are_for_new_ids() {
    assert!(!HashAlg::Sha256.for_ids());
    assert!(!HashAlg::Blake3.for_ids());
    assert!(HashAlg::Sha384.for_ids());
    assert!(hash(HashAlg::Sha384, b"").is_for_new_ids());
    assert!(!hash(HashAlg::Sha256, b"").is_for_new_ids());
}

#[test]
fn a_digest_is_well_formed_when_its_length_matches() {
    let good = hash(HashAlg::Sha384, b"x");
    assert!(good.well_formed());
    assert!(!Digest { alg: SHA384, bytes: vec![0; 32] }.well_formed());
    assert!(Digest { alg: AlgId(77), bytes: vec![0; 20] }.well_formed());
    assert!(!Digest { alg: AlgId(77), bytes: vec![0; 65] }.well_formed());
    let _ = decode_hex("00");
}

#[test]
fn a_hasher_in_pieces_equals_the_one_shot_hash() {
    let data: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
    for alg in [HashAlg::Sha256, HashAlg::Sha384, HashAlg::Sha512, HashAlg::Sha3_512, HashAlg::Blake3] {
        let mut hasher = Hasher::new(alg);
        for piece in data.chunks(777) {
            hasher.update(piece);
        }
        assert_eq!(hasher.finalize(), hash(alg, &data), "{}", alg.name());
        assert_eq!(Hasher::new(alg).finalize(), hash(alg, b""), "{} of nothing", alg.name());
    }
}

#[test]
fn a_hasher_in_pieces_equals_the_hash_of_the_whole_for_every_algorithm_and_role() {
    let data: Vec<u8> = (0..70_000u32).map(|i| (i * 7 + 3) as u8).collect();
    for alg in [HashAlg::Sha256, HashAlg::Sha384, HashAlg::Sha512, HashAlg::Sha3_512, HashAlg::Blake3] {
        let mut odd = Hasher::new(alg);
        for piece in data.chunks(997) {
            odd.update(piece);
        }
        assert_eq!(odd.finalize(), hash(alg, &data), "{alg:?} in odd pieces");
    }
    let mut by_role = Hasher::for_role(HashRole::Content);
    by_role.update(b"abc");
    let digest = by_role.finalize();
    assert_eq!(digest.alg, HashAlg::Sha384.id());
    assert_eq!(digest, hash_role(HashRole::Content, b"abc"));
}

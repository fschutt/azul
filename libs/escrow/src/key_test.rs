//! The escrow key: the pair a master seed names, the known answer of the seed derivation, the
//! public record and its damage, and the suites that are refused.

use super::*;
use crate::testkit::{escrow_of, seed_of, BrokenRng, TestRng};
use azul_crypto::kem::kem_keygen;
use azul_crypto::registry::{SUITE_CLASSIC, SUITE_HYBRID_768, SUITE_STRONG_1024};
use azul_crypto::CryptoError;

/// The 32-byte KEM seed of the master seed `00 01 02 ... 3f`, computed by an independent
/// implementation (Python: HKDF-SHA-512 with the salt `azul-crypto/1 kdf`, the info
/// `azlin-escrow/v1 kem seed` and the input framed as an 8-byte big endian length and the seed).
const KEM_SEED_OF_COUNTING_SEED: &str = "dbe9189e735ad9ed3a165ee69568ff4026002257e33b108594f7ab86dfa715a0";

/// The same for the master seed of 64 bytes `ff`.
const KEM_SEED_OF_FF_SEED: &str = "12d20e11bca54168578b60c9b553c49ea9d2ed06691028e1e4dff323cfa132b8";

fn unhex32(text: &str) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).unwrap();
    }
    out
}

fn counting_seed() -> MasterSeed {
    let bytes: Vec<u8> = (0..64).collect();
    MasterSeed::from_bytes(&bytes).unwrap()
}

#[test]
fn the_kem_seed_is_the_kdf_of_the_master_seed_and_matches_an_independent_computation() {
    assert_eq!(*kem_seed(&counting_seed()).unwrap(), unhex32(KEM_SEED_OF_COUNTING_SEED));
    assert_eq!(*kem_seed(&seed_of(0xFF)).unwrap(), unhex32(KEM_SEED_OF_FF_SEED));
}

#[test]
fn the_pair_is_the_suite_4_pair_of_that_kem_seed() {
    // Known answer: the pair of the seed is the pair kem_keygen_from_seed makes of the independently computed seed.
    let (escrow, secret) = derive_escrow_key(&counting_seed()).unwrap();
    let (public, expected_secret) = kem_keygen_from_seed(SUITE_ROOT_1024, &unhex32(KEM_SEED_OF_COUNTING_SEED)).unwrap();
    assert_eq!(escrow.public(), &public);
    assert_eq!(secret.to_bytes().as_slice(), expected_secret.to_bytes().as_slice());
    assert_eq!(escrow.public().suite, ESCROW_SUITE);
    assert_eq!(secret.suite(), ESCROW_SUITE);
}

#[test]
fn a_seed_names_one_pair_and_another_seed_another() {
    let (_, a, a_secret) = escrow_of(1);
    let (_, again, again_secret) = escrow_of(1);
    let (_, other, other_secret) = escrow_of(2);
    assert_eq!(a, again);
    assert_eq!(a.id(), again.id());
    assert_eq!(a_secret.to_bytes().as_slice(), again_secret.to_bytes().as_slice());
    assert_ne!(a, other);
    assert_ne!(a.id(), other.id());
    assert_ne!(a_secret.to_bytes().as_slice(), other_secret.to_bytes().as_slice());
    assert_eq!(a_secret.public().unwrap(), *a.public(), "the secret rebuilds the public half");
}

#[test]
fn the_key_has_the_sizes_the_suite_table_gives() {
    let (_, escrow, secret) = escrow_of(3);
    assert_eq!(escrow.public().bytes.len(), kem_public_len(ESCROW_SUITE).unwrap());
    assert_eq!(secret.to_bytes().len(), azul_crypto::kem::kem_secret_len(ESCROW_SUITE).unwrap());
}

#[test]
fn the_seed_is_no_part_of_the_secret() {
    let seed = counting_seed();
    let (_, secret) = derive_escrow_key(&seed).unwrap();
    let bytes = secret.to_bytes();
    assert!(!bytes.windows(SEED_BYTES).any(|window| window == seed.expose().as_slice()));
    let needle = unhex32(KEM_SEED_OF_COUNTING_SEED);
    assert!(!bytes.windows(32).any(|window| window == needle));
}

#[test]
fn the_seed_has_exactly_64_bytes_and_is_wiped_on_demand() {
    assert_eq!(MasterSeed::from_bytes(&[1u8; 63]).err(), Some(EscrowError::Malformed("escrow-seed-length")));
    assert_eq!(MasterSeed::from_bytes(&[1u8; 65]).err(), Some(EscrowError::Malformed("escrow-seed-length")));
    assert_eq!(MasterSeed::from_bytes(&[]).err(), Some(EscrowError::Malformed("escrow-seed-length")));
    let mut seed = counting_seed();
    assert_eq!(seed.duplicate(), seed);
    assert_eq!(format!("{seed:?}"), "MasterSeed(..)");
    assert!(seed.wipe(), "every byte is zero after the wipe");
    assert!(seed.expose().iter().all(|byte| *byte == 0));
    assert_ne!(seed, counting_seed());
}

#[test]
fn a_generated_seed_comes_from_the_random_source_and_a_failing_source_makes_none() {
    let a = MasterSeed::generate(&mut TestRng::new(1)).unwrap();
    let b = MasterSeed::generate(&mut TestRng::new(2)).unwrap();
    assert_ne!(a, b);
    assert_eq!(MasterSeed::generate(&mut BrokenRng).err(), Some(EscrowError::from(CryptoError::Rng)));
}

#[test]
fn the_record_is_an_azx_key_record_of_suite_4_and_reads_back() {
    let (_, escrow, _) = escrow_of(4);
    let record = escrow.to_record();
    assert_eq!(record.len(), HEADER_BYTES + kem_public_len(ESCROW_SUITE).unwrap());
    let header = Header::from_bytes(&record).unwrap();
    assert_eq!(header.kind, Kind::KeyRecord);
    assert_eq!(header.fmt_ver, RECORD_FMT_VER);
    assert_eq!(header.suite, ESCROW_SUITE);
    assert_eq!(header.key_id, escrow.id());
    assert_eq!(&record[..3], b"AZX");
    assert_eq!(record[3], 7);
    assert_eq!(EscrowKey::from_record(&record, &Limits::default()).unwrap(), escrow);
}

#[test]
fn damage_in_the_header_is_refused_at_every_offset() {
    let (_, escrow, _) = escrow_of(4);
    let record = escrow.to_record();
    for offset in 0..HEADER_BYTES {
        let mut damaged = record.clone();
        damaged[offset] ^= 0x01;
        assert!(EscrowKey::from_record(&damaged, &Limits::default()).is_err(), "header offset {offset}");
    }
}

#[test]
fn damage_in_the_body_changes_the_key_id_and_is_refused() {
    let (_, escrow, _) = escrow_of(4);
    let record = escrow.to_record();
    for offset in (HEADER_BYTES..record.len()).step_by(61) {
        let mut damaged = record.clone();
        damaged[offset] ^= 0x80;
        assert_eq!(EscrowKey::from_record(&damaged, &Limits::default()).err(), Some(EscrowError::Malformed("escrow-record-key-id")), "body offset {offset}");
    }
    let last = record.len() - 1;
    let mut damaged = record.clone();
    damaged[last] ^= 0x01;
    assert!(EscrowKey::from_record(&damaged, &Limits::default()).is_err());
}

#[test]
fn a_record_of_the_wrong_length_or_kind_is_refused() {
    let (_, escrow, _) = escrow_of(4);
    let record = escrow.to_record();
    let limits = Limits::default();
    assert_eq!(EscrowKey::from_record(&record[..record.len() - 1], &limits).err(), Some(EscrowError::Malformed("escrow-record-length")));
    let mut longer = record.clone();
    longer.push(0);
    assert_eq!(EscrowKey::from_record(&longer, &limits).err(), Some(EscrowError::Malformed("escrow-record-length")));
    assert_eq!(EscrowKey::from_record(&record[..10], &limits).err(), Some(EscrowError::Malformed("escrow-record-header")));
    assert_eq!(EscrowKey::from_record(&[], &limits).err(), Some(EscrowError::Malformed("escrow-record-header")));
    // Another kind (a sealed envelope) with the same bytes.
    let mut as_envelope = record.clone();
    as_envelope[3] = Kind::Envelope as u8;
    assert_eq!(EscrowKey::from_record(&as_envelope, &limits).err(), Some(EscrowError::Malformed("escrow-record-kind")));
    // A layout version this build does not know.
    let mut newer = record.clone();
    newer[4] = RECORD_FMT_VER + 1;
    assert_eq!(EscrowKey::from_record(&newer, &limits).err(), Some(EscrowError::Malformed("escrow-record-version")));
}

#[test]
fn a_record_over_the_bundle_cap_is_refused_with_the_cap() {
    let (_, escrow, _) = escrow_of(4);
    let record = escrow.to_record();
    let limits = Limits { max_key_bundle: 1000, ..Limits::default() };
    assert_eq!(
        EscrowKey::from_record(&record, &limits).err(),
        Some(EscrowError::from(CryptoError::TooLarge { what: "escrow-record", len: record.len(), max: 1000 + HEADER_BYTES }))
    );
}

#[test]
fn a_weaker_or_unknown_suite_is_refused_in_a_record_and_in_a_key() {
    let (_, escrow, _) = escrow_of(4);
    let record = escrow.to_record();
    let limits = Limits::default();
    for weaker in [SUITE_CLASSIC, SUITE_HYBRID_768, SUITE_STRONG_1024] {
        let mut changed = record.clone();
        changed[5..7].copy_from_slice(&weaker.0.to_be_bytes());
        assert_eq!(EscrowKey::from_record(&changed, &limits).err(), Some(EscrowError::SuiteTooWeak { suite: weaker.0, needed: 4 }), "record of suite {weaker}");
        let (public, _) = kem_keygen(weaker, &mut TestRng::new(9)).unwrap();
        assert_eq!(EscrowKey::from_public(public).err(), Some(EscrowError::SuiteTooWeak { suite: weaker.0, needed: 4 }), "key of suite {weaker}");
    }
    let mut unknown = record.clone();
    unknown[5..7].copy_from_slice(&999u16.to_be_bytes());
    assert_eq!(EscrowKey::from_record(&unknown, &limits).err(), Some(EscrowError::from(CryptoError::UnknownSuite(999))));
    let public = KemPublic { suite: SuiteId(999), bytes: vec![0; 8] };
    assert_eq!(EscrowKey::from_public(public).err(), Some(EscrowError::from(CryptoError::UnknownSuite(999))));
}

#[test]
fn a_bundle_that_is_no_valid_key_is_refused() {
    let (_, escrow, _) = escrow_of(4);
    let mut bytes = escrow.public().bytes.clone();
    // The P-384 part comes first: an all-zero point is not on the curve.
    bytes[..97].fill(0);
    let public = KemPublic { suite: ESCROW_SUITE, bytes };
    assert!(EscrowKey::from_public(public).is_err());
    let short = KemPublic { suite: ESCROW_SUITE, bytes: escrow.public().bytes[..100].to_vec() };
    assert!(EscrowKey::from_public(short).is_err());
}

#[test]
fn the_debug_form_names_the_id_and_nothing_else() {
    let (_, escrow, _) = escrow_of(4);
    assert_eq!(format!("{escrow:?}"), format!("EscrowKey({})", escrow.id().to_hex()));
}

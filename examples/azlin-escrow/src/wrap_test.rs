//! Wraps: a member key sealed to the escrow public key at suite 4 opens only with the rebuilt secret,
//! damage fails at every header offset and across the body, and the contexts bind a wrap to its
//! member and its key.

use super::*;
use crate::custody::Custody;
use crate::shares::{join_and_check, split_seed};
use crate::testkit::{escrow_of, TestRng};
use azul_crypto::kem::kem_keygen;
use azul_crypto::registry::{SUITE_CLASSIC, SUITE_HYBRID_768, SUITE_ROOT_1024};
use azul_crypto::seal::sealed_len;
use azul_crypto::{CryptoError, SuiteId};

const MEMBER: &[u8] = b"member-4711";
const MEMBER_KEY: &[u8] = b"a member key of any bytes: 0123456789abcdef";

fn wrapped(escrow: &EscrowKey) -> Vec<u8> {
    wrap_member_key(&Policy::strongest(), MEMBER, MEMBER_KEY, escrow, &mut TestRng::new(3)).unwrap()
}

#[test]
fn a_wrap_is_a_suite_4_envelope_to_the_escrow_key_and_opens_with_its_secret() {
    let (_, escrow, secret) = escrow_of(1);
    let wrap = wrapped(&escrow);
    let header = seal::peek(&wrap).unwrap();
    assert_eq!(header.suite, SUITE_ROOT_1024);
    assert_eq!(header.key_id, escrow.id());
    assert_eq!(wrap.len(), sealed_len(SUITE_ROOT_1024, MEMBER_KEY.len()).unwrap());
    assert_eq!(wrap_key_id(&wrap).unwrap(), escrow.id());
    let opened = open_wrap(&Policy::strongest(), &secret, &escrow.id(), MEMBER, &wrap).unwrap();
    assert_eq!(opened.as_slice(), MEMBER_KEY);
}

#[test]
fn a_wrap_opens_with_the_secret_rebuilt_from_k_shares_and_with_no_other() {
    let policy = Policy::strongest();
    let (seed, escrow, _) = escrow_of(1);
    let wrap = wrapped(&escrow);
    let custody = Custody::member(2, 3).unwrap();
    let shares = split_seed(&seed, &custody, &mut TestRng::new(8)).unwrap();
    // k shares rebuild the secret and it opens the wrap.
    let (_, rebuilt) = join_and_check(&[shares[0].duplicate(), shares[2].duplicate()], &escrow).unwrap();
    assert_eq!(open_wrap(&policy, &rebuilt, &escrow.id(), MEMBER, &wrap).unwrap().as_slice(), MEMBER_KEY);
    // k - 1 shares give another seed, and its key pair does not open the wrap.
    let garbage = crate::shares::join_seed(&shares[..1]).unwrap();
    let (_, garbage_secret) = crate::key::derive_escrow_key(&garbage).unwrap();
    assert_eq!(open_wrap(&policy, &garbage_secret, &escrow.id(), MEMBER, &wrap).err(), Some(EscrowError::from(CryptoError::WrongKey)));
    // The key pair of another seed does not open it either.
    let (_, other, other_secret) = escrow_of(2);
    assert_eq!(open_wrap(&policy, &other_secret, &escrow.id(), MEMBER, &wrap).err(), Some(EscrowError::from(CryptoError::WrongKey)));
    // A caller that names the other key is told the wrap is of another escrow key.
    assert_eq!(open_wrap(&policy, &other_secret, &other.id(), MEMBER, &wrap).err(), Some(EscrowError::WrongEscrowKey));
}

#[test]
fn a_wrap_is_bound_to_its_member() {
    let policy = Policy::strongest();
    let (_, escrow, secret) = escrow_of(1);
    let wrap = wrapped(&escrow);
    assert_eq!(open_wrap(&policy, &secret, &escrow.id(), b"member-4712", &wrap).err(), Some(EscrowError::from(CryptoError::AuthFailed)));
    assert_eq!(open_wrap(&policy, &secret, &escrow.id(), b"member-471", &wrap).err(), Some(EscrowError::from(CryptoError::AuthFailed)));
}

#[test]
fn two_wraps_of_one_key_differ() {
    let (_, escrow, _) = escrow_of(1);
    let a = wrap_member_key(&Policy::strongest(), MEMBER, MEMBER_KEY, &escrow, &mut TestRng::new(1)).unwrap();
    let b = wrap_member_key(&Policy::strongest(), MEMBER, MEMBER_KEY, &escrow, &mut TestRng::new(2)).unwrap();
    assert_ne!(a, b);
}

#[test]
fn damage_fails_at_every_header_offset_and_across_the_body() {
    let policy = Policy::strongest();
    let (_, escrow, secret) = escrow_of(1);
    let wrap = wrapped(&escrow);
    let len = wrap.len();
    let mut offsets: Vec<usize> = (0..24).collect();
    // A stride through the key exchange part (P-384, ML-KEM-1024 and FrodoKEM-1344 values).
    offsets.extend((24..len).step_by(211));
    // The edges of the three KEM values, then the nonce, the length word, the body and the tag.
    let kem_len = len - 24 - 24 - 4 - MEMBER_KEY.len() - 16;
    offsets.extend([24 + 96, 24 + 97, 24 + 97 + 1567, 24 + 97 + 1568, 24 + kem_len - 1]);
    offsets.extend(24 + kem_len..len);
    for offset in offsets {
        // Both ends of a header byte, one bit elsewhere.
        let bits: &[u8] = if offset < 24 { &[0x01, 0x80] } else { &[0x04] };
        for bit in bits {
            let mut damaged = wrap.clone();
            damaged[offset] ^= *bit;
            assert!(open_wrap(&policy, &secret, &escrow.id(), MEMBER, &damaged).is_err(), "offset {offset} bit {bit:#04x}");
        }
    }
    // A cut and an extension fail too.
    assert!(open_wrap(&policy, &secret, &escrow.id(), MEMBER, &wrap[..len - 1]).is_err());
    let mut longer = wrap.clone();
    longer.push(0);
    assert!(open_wrap(&policy, &secret, &escrow.id(), MEMBER, &longer).is_err());
    assert!(open_wrap(&policy, &secret, &escrow.id(), MEMBER, &[]).is_err());
}

#[test]
fn a_wrap_of_a_weaker_suite_is_refused_and_an_unknown_suite_is_named() {
    let policy = Policy::strongest();
    let (_, escrow, secret) = escrow_of(1);
    let wrap = wrapped(&escrow);
    for weaker in [SUITE_CLASSIC, SUITE_HYBRID_768, SUITE_STRONG_1024] {
        let mut changed = wrap.clone();
        changed[5..7].copy_from_slice(&weaker.0.to_be_bytes());
        assert_eq!(
            open_wrap(&policy, &secret, &escrow.id(), MEMBER, &changed).err(),
            Some(EscrowError::SuiteTooWeak { suite: weaker.0, needed: 4 }),
            "wrap of suite {weaker}"
        );
    }
    let mut unknown = wrap.clone();
    unknown[5..7].copy_from_slice(&999u16.to_be_bytes());
    assert_eq!(open_wrap(&policy, &secret, &escrow.id(), MEMBER, &unknown).err(), Some(EscrowError::from(CryptoError::UnknownSuite(999))));
}

#[test]
fn a_real_suite_3_envelope_is_no_wrap() {
    let policy = Policy::strongest();
    let (_, escrow, secret) = escrow_of(1);
    let (public, _) = kem_keygen(SUITE_STRONG_1024, &mut TestRng::new(4)).unwrap();
    let envelope = seal_to(&policy, &public, &wrap_context(MEMBER, &escrow.id()), MEMBER_KEY, &mut TestRng::new(5)).unwrap();
    assert_eq!(open_wrap(&policy, &secret, &escrow.id(), MEMBER, &envelope).err(), Some(EscrowError::SuiteTooWeak { suite: 3, needed: 4 }));
}

#[test]
fn the_member_id_and_the_member_key_are_checked_and_capped() {
    let policy = Policy::strongest();
    let (_, escrow, secret) = escrow_of(1);
    let rng = &mut TestRng::new(6);
    assert_eq!(wrap_member_key(&policy, b"", MEMBER_KEY, &escrow, rng).err(), Some(EscrowError::Malformed("escrow-member-id")));
    let long_id = vec![b'm'; MAX_MEMBER_ID + 1];
    assert_eq!(
        wrap_member_key(&policy, &long_id, MEMBER_KEY, &escrow, rng).err(),
        Some(EscrowError::TooLarge { what: "escrow-member-id", len: MAX_MEMBER_ID + 1, max: MAX_MEMBER_ID })
    );
    assert_eq!(wrap_member_key(&policy, MEMBER, b"", &escrow, rng).err(), Some(EscrowError::Malformed("escrow-member-key")));
    let long_key = vec![7u8; MAX_MEMBER_KEY + 1];
    assert_eq!(
        wrap_member_key(&policy, MEMBER, &long_key, &escrow, rng).err(),
        Some(EscrowError::TooLarge { what: "escrow-member-key", len: MAX_MEMBER_KEY + 1, max: MAX_MEMBER_KEY })
    );
    // The longest ids and keys are fine.
    let longest_id = vec![b'm'; MAX_MEMBER_ID];
    let longest_key = vec![7u8; MAX_MEMBER_KEY];
    let wrap = wrap_member_key(&policy, &longest_id, &longest_key, &escrow, rng).unwrap();
    assert_eq!(open_wrap(&policy, &secret, &escrow.id(), &longest_id, &wrap).unwrap().as_slice(), &longest_key[..]);
    assert_eq!(open_wrap(&policy, &secret, &escrow.id(), b"", &wrap).err(), Some(EscrowError::Malformed("escrow-member-id")));
}

#[test]
fn a_recovered_key_is_sealed_to_the_members_new_key() {
    let policy = Policy::strongest();
    let (_, escrow, _) = escrow_of(1);
    for suite in [SUITE_STRONG_1024, SUITE_ROOT_1024] {
        let (new_public, new_secret) = kem_keygen(suite, &mut TestRng::new(30)).unwrap();
        let sealed = seal_recovered(&policy, MEMBER, &escrow.id(), MEMBER_KEY, &new_public, &mut TestRng::new(31)).unwrap();
        assert_eq!(seal::peek(&sealed).unwrap().suite, suite);
        assert_eq!(open_recovered(&policy, &new_secret, MEMBER, &escrow.id(), &sealed).unwrap().as_slice(), MEMBER_KEY);
        // The context of a recovery is not the context of a wrap, and it names member and key.
        assert_eq!(open_recovered(&policy, &new_secret, b"other", &escrow.id(), &sealed).err(), Some(EscrowError::from(CryptoError::AuthFailed)));
        assert_ne!(wrap_context(MEMBER, &escrow.id()), recovered_context(MEMBER, &escrow.id()));
    }
}

#[test]
fn a_new_key_weaker_than_suite_3_or_unknown_is_refused() {
    let policy = Policy::strongest();
    let (_, escrow, _) = escrow_of(1);
    for weak in [SUITE_CLASSIC, SUITE_HYBRID_768] {
        let (public, _) = kem_keygen(weak, &mut TestRng::new(32)).unwrap();
        assert_eq!(
            seal_recovered(&policy, MEMBER, &escrow.id(), MEMBER_KEY, &public, &mut TestRng::new(33)).err(),
            Some(EscrowError::SuiteTooWeak { suite: weak.0, needed: 3 }),
            "new key of suite {weak}"
        );
    }
    let unknown = KemPublic { suite: SuiteId(999), bytes: vec![0; 4] };
    assert_eq!(
        seal_recovered(&policy, MEMBER, &escrow.id(), MEMBER_KEY, &unknown, &mut TestRng::new(34)).err(),
        Some(EscrowError::from(CryptoError::UnknownSuite(999)))
    );
}

//! One key of a space: what is drawn, what is made from it, and what is refused.

use super::space::{next_key_without_older, NamedSpaceKey};
use super::space_key::{DedupChoice, SpaceKey};
use super::*;
use crate::ids::{Epoch, SpaceId};
use crate::seam::{FailingEntropy, SeededEntropy};

const PLANS: SpaceId = SpaceId::from_bytes([
    0x50, 0x51, 0x52, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x5b, 0x5c, 0x5d, 0x5e, 0x5f,
]);

fn epoch(number: u32) -> Epoch {
    Epoch::new(number).expect("a number from 1")
}

/// A source that gives the bytes one after the other: 10, 11, 12.
struct Counting(u8);

impl Entropy for Counting {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        for slot in out {
            *slot = self.0;
            self.0 = self.0.wrapping_add(1);
        }
        Ok(())
    }
}

/// A key with these seeds: 32 times `seal`, and 32 times `pieces`, drawn for key `drawn_for`.
fn key(space: &SpaceId, number: u32, seal: u8, pieces: u8, drawn_for: u32) -> SpaceKey {
    let bytes = [[seal; 32].as_slice(), &[pieces; 32], &drawn_for.to_be_bytes()].concat();
    SpaceKey::from_plaintext(space, epoch(number), &bytes).expect("a key")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Five keys of one space, with what is made from them. Were one of these values another, nobody would read the files
/// that were sealed before. Keys 2, 3 and 5 are made because somebody was taken out, key 4 because a person asked for it.
#[test]
fn what_is_made_from_a_key_never_changes() {
    const FIRST_PIECES: &str = "b39c42694fc9b324093f84c351e6dba4b126b0cb986c14e330d1085b4d88cf55";
    const LATER_PIECES: &str = "bd28f1f627ffaa24bce33ac0dad78fcd674eff1e484a2fc3aed2473a68259c02";
    // Why it is made, the first byte that the source gives, the key that seals, the key of the pieces, the id.
    static KEYS: [(DedupChoice, u8, &str, &str, &str); 5] = [
        (
            DedupChoice::Fresh,
            0x10,
            "c3f0d3b2b8588e1a4c5b4cc869ca1d0e31f0cc72a47673ac0d5151f5682c1bed",
            FIRST_PIECES,
            "4b6eb16b838e1e7f318fa6f0b227d22d532e73eab6b8a896596a288868a5c5ee",
        ),
        (
            DedupChoice::Carry,
            0x50,
            "53d585d56973432d726e8b56b38cd68cdae08d637b1f42fcae57edfc790788b0",
            FIRST_PIECES,
            "5530e72c043f927edf4c931a5cf80260b4f36b2227ce87eb98e39315abdf41ca",
        ),
        (
            DedupChoice::Carry,
            0x70,
            "653a8b3a0add54a03164e69c5890515bbd6c4be23e0cdbda25de6ed61539bbeb",
            FIRST_PIECES,
            "193455f9f03409e0595241de11191a653691056cb35a48a452a5aebe0cb50404",
        ),
        (
            DedupChoice::Fresh,
            0x90,
            "f238fc90e97135c709dbf86a924f1644b45204d8ff988e822390bed3121be442",
            LATER_PIECES,
            "47bcd08895819ecf63c5964007698341d77cb7c6875dc90273bb300bf531e0d8",
        ),
        (
            DedupChoice::Carry,
            0xd0,
            "55c9644c38892ff7b25d2428bb18054ba1f40c555c57581f473ea8c39ff7c5c6",
            LATER_PIECES,
            "d7eb421b7a05c3982b5bb9ad0513b7467631cfd7029b9967d411aa9a51143793",
        ),
    ];
    let mut before: Option<SpaceKey> = None;
    for (number, (why, first_byte, seals, pieces, id)) in (1..).zip(&KEYS) {
        let key = SpaceKey::generate(&PLANS, epoch(number), *why, before.as_ref(), &mut Counting(*first_byte)).expect("a key");
        assert_eq!(hex(key.k_seal().expose()), *seals, "key {number}");
        assert_eq!(hex(key.k_chunk().expose()), *pieces, "key {number}");
        assert_eq!(key.key_id().to_string(), *id, "key {number}");
        assert_eq!(key.dedup_epoch(), epoch(if number < 4 { 1 } else { 4 }));
        before = Some(key);
    }
}

#[test]
fn a_key_reads_back_and_a_copy_is_the_same_key() {
    let key = SpaceKey::generate(&PLANS, Epoch::FIRST, DedupChoice::Fresh, None, &mut Counting(0x10)).expect("a key");
    let bytes = key.to_plaintext();
    let drawn: Vec<u8> = (0x10..0x50).collect();
    assert_eq!(bytes.expose().as_slice(), [drawn.as_slice(), &[0, 0, 0, 1]].concat());
    let again = SpaceKey::from_plaintext(&PLANS, Epoch::FIRST, bytes.expose()).expect("68 bytes");
    for same in [again, key.duplicate()] {
        assert_eq!((same.epoch, same.space(), same.key_id()), (key.epoch, key.space(), key.key_id()));
        assert!(same.to_plaintext().ct_eq(&bytes));
    }
}

#[test]
fn bytes_that_are_no_key_are_refused() {
    let good = [[1u8; 32].as_slice(), &[2; 32], &3u32.to_be_bytes()].concat();
    let refused = |number: u32, bytes: &[u8]| SpaceKey::from_plaintext(&PLANS, epoch(number), bytes).err();
    assert_eq!(refused(3, &good), None);
    assert_eq!(refused(9, &good), None);
    for length in 0..good.len() {
        assert_eq!(refused(9, &good[..length]), Some(KeyError::BadPlaintext), "{length} bytes");
    }
    for more in [1, 4, 32, 100] {
        let longer = [good.as_slice(), &vec![0; more]].concat();
        assert_eq!(refused(9, &longer), Some(KeyError::BadPlaintext), "{more} bytes more");
    }
    // The seed of the pieces cannot be from a later key than this one, and there is no key 0.
    assert_eq!(refused(2, &good), Some(KeyError::BadPlaintext));
    let from_key_0 = [&good[..64], &[0; 4]].concat();
    assert_eq!(refused(3, &from_key_0), Some(KeyError::BadPlaintext));
}

/// The list names a key by its id. Whoever changes one thing in a key makes another id, and no device takes that key.
#[test]
fn the_id_fits_one_key_only() {
    let other_space = SpaceId::from_bytes([0x51; 16]);
    let keys = [
        key(&PLANS, 5, 0x11, 0x22, 3),
        key(&other_space, 5, 0x11, 0x22, 3),
        key(&PLANS, 6, 0x11, 0x22, 3),
        key(&PLANS, 5, 0x12, 0x22, 3),
        key(&PLANS, 5, 0x11, 0x23, 3),
        key(&PLANS, 5, 0x11, 0x22, 4),
    ];
    let ids: std::collections::BTreeSet<KeyId> = keys.iter().map(SpaceKey::key_id).collect();
    assert_eq!(ids.len(), keys.len());
    assert_eq!(key(&PLANS, 5, 0x11, 0x22, 3).key_id(), keys[0].key_id());
}

#[test]
fn each_key_that_is_made_comes_from_its_own_seed() {
    let base = key(&PLANS, 5, 0x11, 0x22, 3);
    let (other_seal, other_pieces) = (key(&PLANS, 5, 0x12, 0x22, 3), key(&PLANS, 5, 0x11, 0x23, 3));
    assert!(!base.k_seal().ct_eq(&other_seal.k_seal()) && base.k_chunk().ct_eq(&other_seal.k_chunk()));
    assert!(base.k_seal().ct_eq(&other_pieces.k_seal()) && !base.k_chunk().ct_eq(&other_pieces.k_chunk()));
    assert!(!base.k_seal().ct_eq(&base.k_chunk()));
}

/// Somebody has one of the two keys that are given to other programs, and not the seeds. The key of the link is neither
/// of them, so he opens no older key with it.
#[test]
fn the_key_of_the_link_is_not_made_from_the_keys_that_are_given_away() {
    let base = key(&PLANS, 5, 0x11, 0x22, 3);
    let link = |key: &SpaceKey| key.link_key().expect("a key pair").0;
    assert_eq!(link(&base), link(&key(&PLANS, 5, 0x11, 0x99, 4)), "it comes from the first seed alone");
    assert_ne!(link(&base), link(&key(&PLANS, 5, 0x12, 0x22, 3)));
    for given in [base.k_seal(), base.k_chunk()] {
        let bytes = [given.expose().as_slice(), &[0x22; 32], &3u32.to_be_bytes()].concat();
        let guessed = SpaceKey::from_plaintext(&PLANS, epoch(5), &bytes).expect("a key");
        assert_ne!(link(&guessed), link(&base));
        assert_ne!(kem_of(&[given.expose()]).expect("a key pair").0, link(&base));
    }
}

/// Bob is taken out and still has key 7. The new seed is what the source gave, whatever key 7 was, so he cannot make
/// key 8 from it.
#[test]
fn the_next_key_is_not_made_from_the_one_before() {
    let next = |before: &SpaceKey, first_byte: u8| {
        SpaceKey::generate(&PLANS, epoch(8), DedupChoice::Carry, Some(before), &mut Counting(first_byte)).expect("a key")
    };
    let (seven, other_seven) = (key(&PLANS, 7, 0x11, 0x22, 1), key(&PLANS, 7, 0x33, 0x44, 1));
    let drawn: Vec<u8> = (0xa0..0xc0).collect();
    for before in [&seven, &other_seven] {
        assert_eq!(&next(before, 0xa0).to_plaintext().expose()[..32], drawn.as_slice());
    }
    assert!(!next(&seven, 0xa0).k_seal().ct_eq(&next(&seven, 0xb0).k_seal()));
    // The pieces stay what they are, so no file is uploaded again.
    assert!(next(&seven, 0xa0).k_chunk().ct_eq(&seven.k_chunk()));
    let asked_for = SpaceKey::generate(&PLANS, epoch(8), DedupChoice::Fresh, Some(&seven), &mut Counting(0xa0)).expect("a key");
    assert!(!asked_for.k_chunk().ct_eq(&seven.k_chunk()));
    assert_eq!(asked_for.dedup_epoch(), epoch(8));
}

#[test]
fn a_key_in_the_wrong_order_is_refused_before_anything_is_drawn() {
    let (one, four, last) = (key(&PLANS, 1, 1, 2, 1), key(&PLANS, 4, 3, 4, 2), key(&PLANS, u32::MAX, 5, 6, 1));
    let of_another = key(&SpaceId::from_bytes([0x51; 16]), 1, 7, 8, 1);
    let mut ent = SeededEntropy::from_u64(1);
    let mut refused = |number: u32, pieces: DedupChoice, before: Option<&SpaceKey>| {
        SpaceKey::generate(&PLANS, epoch(number), pieces, before, &mut ent).err()
    };
    assert_eq!(refused(2, DedupChoice::Fresh, None), Some(KeyError::MissingPrevious));
    assert_eq!(refused(1, DedupChoice::Carry, None), Some(KeyError::MissingPrevious));
    assert_eq!(refused(2, DedupChoice::Carry, Some(&of_another)), Some(KeyError::WrongSpace));
    for number in [1, 3, 4, 6] {
        assert_eq!(refused(number, DedupChoice::Carry, Some(&four)), Some(KeyError::NotNextEpoch), "key {number} after key 4");
    }
    assert_eq!(refused(1, DedupChoice::Fresh, Some(&one)), Some(KeyError::NotNextEpoch));
    assert_eq!(refused(1, DedupChoice::Fresh, Some(&last)), Some(KeyError::NotNextEpoch));
    assert_eq!(ent.drawn(), 0);
}

/// Bob makes key 8 of "Plans" without key 7, so he has no seed of the pieces that could go over.
#[test]
fn a_key_without_the_one_before_it_is_all_new() {
    let seven = key(&PLANS, 7, 1, 2, 1);
    let fresh = next_key_without_older(&NamedSpaceKey::of(&seven), &mut Counting(0xa0)).expect("a key");
    let asked_for = SpaceKey::generate(&PLANS, epoch(8), DedupChoice::Fresh, Some(&seven), &mut Counting(0xa0)).expect("a key");
    assert_eq!((fresh.epoch, fresh.dedup_epoch(), fresh.key_id()), (epoch(8), epoch(8), asked_for.key_id()));
    assert!(!fresh.k_chunk().ct_eq(&seven.k_chunk()));

    let last = NamedSpaceKey::of(&key(&PLANS, u32::MAX, 5, 6, 1));
    let mut ent = SeededEntropy::from_u64(1);
    assert_eq!(next_key_without_older(&last, &mut ent).err(), Some(StrongError::Key(KeyError::NotNextEpoch)));
    assert_eq!(ent.drawn(), 0);
    let failed = next_key_without_older(&NamedSpaceKey::of(&seven), &mut FailingEntropy::after(63)).err();
    assert_eq!(failed, Some(StrongError::Key(KeyError::Entropy(EntropyError::Exhausted))));
}

#[test]
fn a_source_that_fails_gives_no_key() {
    let one = key(&PLANS, 1, 1, 2, 1);
    let made = |pieces: DedupChoice, bytes: usize| {
        SpaceKey::generate(&PLANS, epoch(2), pieces, Some(&one), &mut FailingEntropy::after(bytes)).map(|_| ())
    };
    let failed = Err(KeyError::Entropy(EntropyError::Exhausted));
    assert_eq!((made(DedupChoice::Carry, 31), made(DedupChoice::Carry, 32)), (failed, Ok(())));
    assert_eq!((made(DedupChoice::Fresh, 32), made(DedupChoice::Fresh, 63)), (failed, failed));
    assert_eq!(made(DedupChoice::Fresh, 64), Ok(()));
}

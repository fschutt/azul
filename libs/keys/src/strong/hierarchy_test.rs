//! The key hierarchy on the strong lane: the member key to a device, the group key to a member, the
//! space key to a member and to a group. The keys are made from fixed seeds and are throw-away
//! test keys.

use super::hierarchy::*;
use super::*;
use crate::ids::{Epoch, GroupId, MemberId, SpaceId};
use crate::seam::{FailingEntropy, SeededEntropy};
use crate::space::DedupChoice;

struct Party {
    keys: StrongKeys,
    device: DeviceId,
}

fn party(seed: u64, device: u8) -> Party {
    let bundle = KeyBundle::generate(&mut SeededEntropy::from_u64(seed)).expect("a bundle");
    let keys = StrongKeys::from_bundle(&bundle).expect("strong keys");
    Party { keys, device: DeviceId::from_bytes([device; 16]) }
}

fn directory(parties: &[&Party]) -> MapStrongDirectory {
    let mut dir = MapStrongDirectory::new();
    for party in parties {
        dir.insert_active(party.device, party.keys.public().expect("public keys").verify);
    }
    dir
}

fn signer(party: &Party) -> Signer<'_> {
    Signer { device: &party.device, keys: &party.keys }
}

fn kem_of_party(party: &Party) -> KemPublic {
    party.keys.public().expect("public keys").kem
}

#[test]
fn the_member_key_goes_to_a_device_and_only_the_registered_key_is_adopted() {
    let policy = Policy::strongest();
    let old_device = party(1, 1);
    let new_device = party(2, 2);
    let member = MemberId::from_bytes([7u8; 16]);
    let m = KeyBundle::generate(&mut SeededEntropy::from_u64(10)).expect("a member key");
    let dir = directory(&[&old_device]);

    let wrap = wrap_member_key_to_device(&policy, &m, &kem_of_party(&new_device), &member, &signer(&old_device), &mut SeededEntropy::from_u64(11))
        .expect("a wrap");
    assert_eq!(wrap.header().expect("a header").suite, STRONG_SUITE);
    let opened = open_member_key(&policy, &wrap, &new_device.keys, &member, &m.public(), &dir, VerifyAt::Now).expect("opens");
    assert_eq!(opened.public(), m.public());

    // A member key the registry does not name is not adopted.
    let other = KeyBundle::generate(&mut SeededEntropy::from_u64(12)).expect("another key");
    let outcome = open_member_key(&policy, &wrap, &new_device.keys, &member, &other.public(), &dir, VerifyAt::Now);
    assert_eq!(outcome.err(), Some(StrongError::Key(KeyError::BundleMismatch)));
    // Another member's context is refused before anything is decrypted.
    let outcome = open_member_key(&policy, &wrap, &new_device.keys, &MemberId::from_bytes([8u8; 16]), &m.public(), &dir, VerifyAt::Now);
    assert_eq!(outcome.err(), Some(StrongError::CtxMismatch));
}

#[test]
fn the_group_key_goes_to_a_member_for_its_own_group_and_epoch() {
    let policy = Policy::strongest();
    let manager = party(1, 1);
    let member = party(2, 2);
    let group = GroupId::from_bytes([5u8; 16]);
    let (named, key) = new_group_key(STRONG_SUITE, &mut SeededEntropy::from_u64(20)).expect("a group key");
    let me = member.keys.kem_secret();
    let first = Epoch::FIRST;

    let wrap = wrap_group_key(&policy, &key, &group, first, &kem_of_party(&member), &signer(&manager), &mut SeededEntropy::from_u64(21))
        .expect("a wrap");
    let opened = open_group_key(&policy, &wrap, &group, first, &named, me).expect("opens");
    assert_eq!(*opened.to_bytes(), *key.to_bytes());

    // Another number and another group.
    let later = first.next().expect("epoch 2");
    let elsewhere = GroupId::from_bytes([6u8; 16]);
    for (group, epoch) in [(group, later), (elsewhere, first)] {
        let outcome = open_group_key(&policy, &wrap, &group, epoch, &named, me);
        assert_eq!(outcome.err(), Some(StrongError::CtxMismatch));
    }
    // A member cannot give Anna another key than the one that the log names.
    let (other, _) = new_group_key(STRONG_SUITE, &mut SeededEntropy::from_u64(22)).expect("another key");
    let outcome = open_group_key(&policy, &wrap, &group, first, &other, me);
    assert_eq!(outcome.err(), Some(StrongError::Key(KeyError::BundleMismatch)));
    // Without randomness there is no key.
    let outcome = new_group_key(STRONG_SUITE, &mut FailingEntropy::after(0));
    assert!(matches!(outcome.err(), Some(StrongError::Entropy(_))));
}

#[test]
fn the_group_key_opens_when_the_device_that_wrapped_it_was_taken_out() {
    let policy = Policy::strongest();
    let ben = party(1, 1);
    let anna = party(2, 2);
    let group = GroupId::from_bytes([5u8; 16]);
    let (named, key) = new_group_key(STRONG_SUITE, &mut SeededEntropy::from_u64(20)).expect("a group key");
    let wrap = wrap_group_key(&policy, &key, &group, Epoch::FIRST, &kem_of_party(&anna), &signer(&ben), &mut SeededEntropy::from_u64(21))
        .expect("a wrap");
    // No directory is asked, so it does not matter that Ben's device is in none.
    let opened = open_group_key(&policy, &wrap, &group, Epoch::FIRST, &named, anna.keys.kem_secret());
    assert!(opened.is_ok());
    assert_eq!(*wrap.signer(), ben.device, "and the envelope says whose device made it");
}

#[test]
fn a_space_key_goes_to_a_member_and_to_a_group() {
    let policy = Policy::strongest();
    let manager = party(1, 1);
    let member = party(2, 2);
    let stranger = party(3, 3);
    let space = SpaceId::from_bytes([9u8; 16]);
    let dir = directory(&[&manager]);
    let k = SpaceKey::generate(&space, Epoch::FIRST, DedupChoice::Fresh, None, &mut SeededEntropy::from_u64(30)).expect("a space key");

    // To a member.
    let to_member = wrap_space_key(&policy, &k, &space, &kem_of_party(&member), &signer(&manager), &mut SeededEntropy::from_u64(31)).expect("a wrap");
    let opened = open_space_key(&policy, &to_member, &space, Epoch::FIRST, member.keys.kem_secret(), &dir, VerifyAt::Now).expect("opens");
    assert_eq!(opened.to_plaintext().expose(), k.to_plaintext().expose());
    let outcome = open_space_key(&policy, &to_member, &space, Epoch::FIRST, stranger.keys.kem_secret(), &dir, VerifyAt::Now);
    assert_eq!(outcome.err(), Some(StrongError::Crypto(CryptoError::WrongKey)));

    // To a group: whoever has the key of the group opens it.
    let (group_public, group_secret) = new_group_key(STRONG_SUITE, &mut SeededEntropy::from_u64(32)).expect("a group key");
    let to_group = wrap_space_key(&policy, &k, &space, &group_public, &signer(&manager), &mut SeededEntropy::from_u64(34)).expect("a wrap to the group");
    let via = open_space_key(&policy, &to_group, &space, Epoch::FIRST, &group_secret, &dir, VerifyAt::Now).expect("opens");
    assert_eq!(via.to_plaintext().expose(), k.to_plaintext().expose());
    // The space key does not open with the member's own key: it was wrapped to the group.
    let outcome = open_space_key(&policy, &to_group, &space, Epoch::FIRST, member.keys.kem_secret(), &dir, VerifyAt::Now);
    assert_eq!(outcome.err(), Some(StrongError::Crypto(CryptoError::WrongKey)));

    // Another space is refused before anything is drawn.
    let elsewhere = wrap_space_key(
        &policy,
        &k,
        &SpaceId::from_bytes([1u8; 16]),
        &kem_of_party(&member),
        &signer(&manager),
        &mut FailingEntropy::after(0),
    );
    assert_eq!(elsewhere.err(), Some(StrongError::Key(KeyError::WrongSpace)));
}

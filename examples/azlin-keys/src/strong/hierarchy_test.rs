//! The key hierarchy on the strong lane: the member key to a device, the group key to a member, the
//! space key to a member and through a group. The keys are made from fixed seeds and are throw-away
//! test keys.

use super::hierarchy::*;
use super::*;
use crate::group::GroupKey;
use crate::ids::{Epoch, GroupId, MemberId, SpaceId};
use crate::seam::{FailingEntropy, SeededEntropy};
use crate::space::DedupChoice;

struct Party {
    bundle: KeyBundle,
    keys: StrongKeys,
    device: DeviceId,
}

fn party(seed: u64, device: u8) -> Party {
    let bundle = KeyBundle::generate(&mut SeededEntropy::from_u64(seed)).expect("a bundle");
    let keys = StrongKeys::from_bundle(&bundle).expect("strong keys");
    Party { bundle, keys, device: DeviceId::from_bytes([device; 16]) }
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
    let g = GroupKey::generate(&group, Epoch::FIRST, &mut SeededEntropy::from_u64(20)).expect("a group key");
    let dir = directory(&[&manager]);

    let wrap = wrap_group_key_to_member(&policy, &g, &group, &kem_of_party(&member), &signer(&manager), &mut SeededEntropy::from_u64(21))
        .expect("a wrap");
    let opened = open_group_key(&policy, &wrap, &group, Epoch::FIRST, &member.keys, &dir, VerifyAt::Now).expect("opens");
    assert_eq!(opened.to_plaintext().expose(), g.to_plaintext().expose());

    let later = Epoch::FIRST.next().expect("epoch 2");
    let outcome = open_group_key(&policy, &wrap, &group, later, &member.keys, &dir, VerifyAt::Now);
    assert_eq!(outcome.err(), Some(StrongError::CtxMismatch));
    // Another group is refused before anything is drawn.
    let elsewhere = wrap_group_key_to_member(
        &policy,
        &g,
        &GroupId::from_bytes([6u8; 16]),
        &kem_of_party(&member),
        &signer(&manager),
        &mut FailingEntropy::after(0),
    );
    assert_eq!(elsewhere.err(), Some(StrongError::Key(KeyError::WrongGroup)));
}

#[test]
fn a_space_key_goes_to_a_member_and_through_a_group_to_its_members() {
    let policy = Policy::strongest();
    let manager = party(1, 1);
    let member = party(2, 2);
    let stranger = party(3, 3);
    let space = SpaceId::from_bytes([9u8; 16]);
    let group = GroupId::from_bytes([5u8; 16]);
    let dir = directory(&[&manager]);
    let k = SpaceKey::generate(&space, Epoch::FIRST, DedupChoice::Fresh, None, &mut SeededEntropy::from_u64(30)).expect("a space key");

    // To a member.
    let to_member = wrap_space_key(&policy, &k, &space, &kem_of_party(&member), &signer(&manager), &mut SeededEntropy::from_u64(31)).expect("a wrap");
    let opened = open_space_key(&policy, &to_member, &space, Epoch::FIRST, member.keys.kem_secret(), &dir, VerifyAt::Now).expect("opens");
    assert_eq!(opened.to_plaintext().expose(), k.to_plaintext().expose());
    let outcome = open_space_key(&policy, &to_member, &space, Epoch::FIRST, stranger.keys.kem_secret(), &dir, VerifyAt::Now);
    assert_eq!(outcome.err(), Some(StrongError::Crypto(CryptoError::WrongKey)));

    // Through a group: the member opens the group key, and the group key opens the space key.
    let g = GroupKey::generate(&group, Epoch::FIRST, &mut SeededEntropy::from_u64(32)).expect("a group key");
    let group_wrap = wrap_group_key_to_member(&policy, &g, &group, &kem_of_party(&member), &signer(&manager), &mut SeededEntropy::from_u64(33))
        .expect("the group wrap");
    let (group_public, _) = group_kem(&g).expect("the group's strong key");
    let to_group = wrap_space_key(&policy, &k, &space, &group_public, &signer(&manager), &mut SeededEntropy::from_u64(34)).expect("a wrap to the group");
    let route = GroupRoute { group: &group, group_epoch: Epoch::FIRST, group_wrap: &group_wrap };
    let via = open_space_key_via_group(&policy, &to_group, &space, Epoch::FIRST, &route, &member.keys, &dir, VerifyAt::Now).expect("opens");
    assert_eq!(via.to_plaintext().expose(), k.to_plaintext().expose());
    // A member who is not in the group cannot open the group key.
    let outcome = open_space_key_via_group(&policy, &to_group, &space, Epoch::FIRST, &route, &stranger.keys, &dir, VerifyAt::Now);
    assert_eq!(outcome.err(), Some(StrongError::Crypto(CryptoError::WrongKey)));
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

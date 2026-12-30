//! The key of a group: from one member to another. The keys are made from fixed seeds and are throw-away test keys.

use super::hierarchy::*;
use super::*;
use crate::ids::{Epoch, GroupId};
use crate::seam::{FailingEntropy, SeededEntropy};

struct Party {
    keys: StrongKeys,
    device: DeviceId,
}

fn party(seed: u64, device: u8) -> Party {
    let bundle = KeyBundle::generate(&mut SeededEntropy::from_u64(seed)).expect("a bundle");
    let keys = StrongKeys::from_bundle(&bundle).expect("strong keys");
    Party { keys, device: DeviceId::from_bytes([device; 16]) }
}

fn signer(party: &Party) -> Signer<'_> {
    Signer { device: &party.device, keys: &party.keys }
}

fn kem_of_party(party: &Party) -> KemPublic {
    party.keys.public().expect("public keys").kem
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
    // A member cannot give Anna another key than the one that the log names: neither under its own name, nor
    // under the name of the right one.
    let (other, planted) = new_group_key(STRONG_SUITE, &mut SeededEntropy::from_u64(22)).expect("another key");
    let outcome = open_group_key(&policy, &wrap, &group, first, &other, me);
    assert_eq!(outcome.err(), Some(StrongError::CtxMismatch));
    let (to, ctx) = (kem_of_party(&member), group_ctx(&group, first, &named));
    let lies = super::wrap(&policy, &Target { to: &to, ctx: &ctx }, &planted.to_bytes(), &signer(&manager), &mut SeededEntropy::from_u64(23)).expect("a wrap");
    let outcome = open_group_key(&policy, &lies, &group, first, &named, me);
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

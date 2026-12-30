//! Mallory's program seals rubbish to Anna in the place of a key. The servers check who has signed it, and they take it.

use azlin_keys::strong::{wrap, Ctx, Holds, KeyBundle, Signer, StrongKeys, Target};
use azlin_seams::{Epoch, GroupId, KeyId};
use azlin_wire::{
    body::Body,
    values::Envelope,
    verbs::{KeyOf, MissingWrap, WrapKind, WrappedKey},
};
use azul_crypto::policy::Policy;

use super::{
    space_test::{at, drawn, key_of, Anna, PLANS},
    Damaged,
};
use crate::enroll::OwnDevice;

/// The key that an envelope says it holds: the first one, with this id.
pub(super) enum Said {
    Plans(KeyId),
    Group(GroupId, KeyId),
}

/// An envelope for `person` with rubbish inside. Outside it is like every other one.
pub(super) fn rubbish(said: &Said, person: &KeyBundle, by: &OwnDevice) -> WrappedKey {
    let (holds, of, kind, key) = match *said {
        Said::Plans(key) => (
            Holds::Space(PLANS),
            KeyOf::Space { space: PLANS },
            WrapKind::SpaceKey,
            key,
        ),
        Said::Group(group, key) => (
            Holds::Group(group),
            KeyOf::Group { group },
            WrapKind::GroupKey,
            key,
        ),
    };
    let ctx = Ctx {
        of: holds,
        epoch: Epoch::FIRST,
        key,
    };
    let to = StrongKeys::from_bundle(person).unwrap().public().unwrap();
    let target = Target {
        to: &to.kem,
        ctx: &ctx,
    };
    let (device, keys) = (by.id(), by.strong().unwrap());
    let signer = Signer {
        device: &device,
        keys: &keys,
    };
    let policy = Policy::strongest();
    let envelope = wrap(&policy, &target, b"rubbish", &signer, &mut drawn(31)).unwrap();
    WrappedKey {
        kind,
        epoch: Epoch::FIRST,
        recipient: KeyId::of_kem(&to.kem),
        of,
        envelope: Envelope::new(envelope.to_bytes()).unwrap(),
    }
}

#[test]
fn rubbish_in_the_place_of_a_key_is_called_damaged_and_makes_room() {
    let mut anna = Anna::with_plans();
    let now = at(120);
    let good = anna.opens_all(now);
    assert!(good.damaged().is_empty());
    let mallory = OwnDevice::draw(&mut drawn(30)).unwrap();
    let named = good.newest().unwrap().key_id();
    let sealed = rubbish(&Said::Plans(named), &anna.person[0], &mallory);
    // It lies there alone: a place has one envelope.
    let place = |wrap: &WrappedKey| (wrap.of, wrap.kind, wrap.epoch, wrap.recipient);
    anna.wraps.retain(|wrap| place(wrap) != place(&sealed));
    anna.wraps.push(sealed);

    let keys = anna.opens_all(now);
    assert!(keys.newest().is_err());
    let recipient = key_of(&anna.person[0]);
    let damaged = Damaged {
        of: KeyOf::Space { space: PLANS },
        epoch: Epoch::FIRST,
        kind: WrapKind::SpaceKey,
        recipient,
        by: mallory.id(),
    };
    assert_eq!(keys.damaged(), [damaged]);

    // The servers take it away and name her. Whoever has the key seals it to her.
    anna.wraps.pop();
    let missing = MissingWrap {
        kind: WrapKind::SpaceKey,
        recipient,
    };
    let given = anna.reads(anna.phone(), now, |lists| {
        lists.space_keys_for_others(&good, &[missing], &mut drawn(32))
    });
    for part in given.unwrap().unwrap() {
        anna.wraps.extend(part.keys.into_vec());
    }
    let keys = anna.opens_all(now);
    assert_eq!(keys.newest().unwrap().key_id(), named);
    assert!(keys.damaged().is_empty());
}

#[test]
fn nobody_calls_the_envelope_of_somebody_else_damaged() {
    let mut anna = Anna::with_plans();
    let named = anna.opens_all(at(120)).newest().unwrap().key_id();
    let bob = KeyBundle::generate(&mut drawn(33)).unwrap();
    let mallory = OwnDevice::draw(&mut drawn(30)).unwrap();
    anna.wraps
        .push(rubbish(&Said::Plans(named), &bob, &mallory));
    let keys = anna.opens_all(at(120));
    assert!(keys.newest().is_ok());
    assert!(keys.damaged().is_empty());
}

//! Which keys a change has to bring, and what a sealed key says on its outside.

use azlin_keys::seam::SeededEntropy;
use azlin_keys::strong::{wrap, Signer, StrongKeys, Target};
use azlin_keys::KeyBundle;
use azlin_regbase::StrongColumns;
use azlin_space_log::UpTo;
use azlin_spaces::{GrantRole, HistoryMode};
use azlin_teamlog::{Op, PublicKeys};
use azlin_wire::values::Envelope;

use super::super::bed::*;
use super::super::Refused;
use super::*;

/// A new key goes to everybody who stays and to nobody else.
#[test]
fn a_new_key_comes_for_everybody_who_stays() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Editor);
    bed.lets_in(team_of(SALES), GrantRole::Viewer);
    bed.lets_in(person(DAVE), GrantRole::Viewer);
    bed.does(ALICE, revoke(person(DAVE)), Vec::new());
    let op = || rekey(2, UpTo::Nothing);
    let all = bed.keys_of(2);
    assert_eq!(all.len(), 4, "Alice, Bob, the group, and the old key");
    let whose = |bed: &Bed, id: KeyId| {
        let everybody = [person(ALICE), person(BOB), team_of(SALES)];
        let mut whose = everybody.into_iter();
        whose
            .find(|to| bed.key_of(to) == Some(id))
            .expect("one of them")
    };
    for left_out in 0..all.len() {
        let mut keys = all.clone();
        let key = keys.remove(left_out);
        let refused = bed.is_refused(ALICE, op(), keys);
        let expected = if key.kind == WrapKind::Older {
            KeyRefused::NoLink { of: epoch(1) }
        } else {
            KeyRefused::NoneFor {
                to: whose(&bed, key.recipient),
                epoch: epoch(2),
            }
        };
        assert_eq!(refused, Refused::Key(expected));
        // The same key a second time is one too many.
        let mut twice = all.clone();
        twice.push(key.clone());
        let refused = bed.is_refused(ALICE, op(), twice);
        let one_too_many = KeyRefused::NotNeeded { epoch: key.epoch };
        assert_eq!(refused, Refused::Key(one_too_many));
    }
    let mut and_dave = all.clone();
    and_dave.push(bed.key_for(&person(DAVE), 2));
    let refused = bed.is_refused(ALICE, op(), and_dave);
    let for_dave = KeyRefused::NotNeeded { epoch: epoch(2) };
    assert_eq!(refused, Refused::Key(for_dave));
    bed.does(ALICE, op(), all);
}

/// Bob left the team, and nobody has touched the list of the space since. The next key does not go to him.
#[test]
fn a_new_key_does_not_go_to_somebody_who_left_the_team() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Editor);
    let with_bob = bed.keys_of(2);
    bed.leaves(BOB);
    let refused = bed.is_refused(ALICE, rekey(2, UpTo::Nothing), with_bob);
    assert_eq!(refused, Refused::ReadOn(bed.places()));
    let without = bed.keys_of(2);
    bed.does(ALICE, rekey(2, UpTo::Nothing), without);
    assert_eq!(bed.numbers_for(&person(BOB)), [1]);
}

/// Bob's time in the group ends at midnight. The laptop made the key a minute before, and it comes a minute after. Bob still has the old key of the
/// group, so nothing new may be sealed to it. No entry says that his time is over: the laptop had read everything, and it has to try again.
#[test]
fn a_key_that_comes_after_a_right_has_ended_is_made_again() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(team_of(SALES), GrantRole::Editor);
    let midnight = bed.now + 3_600;
    bed.ends_in_group(BOB, SALES, midnight);
    bed.now = midnight - 60;
    let made_before = bed.keys_of(2);
    assert_eq!(made_before.len(), 3, "Alice, the group, and the old key");
    bed.now = midnight + 60;
    let refused = bed.is_refused(ALICE, rekey(2, UpTo::Nothing), made_before);
    assert_eq!(refused, Refused::ReadOn(bed.places()));
    let made_after = bed.keys_of(2);
    assert_eq!(made_after.len(), 2, "Alice, and the old key");
    bed.does(ALICE, rekey(2, UpTo::Nothing), made_after);
    assert_eq!(bed.numbers_for(&team_of(SALES)), [1]);
}

/// The key of a group comes with the log of the team, where it is checked by other rules.
#[test]
fn a_key_of_another_kind_does_not_come_with_a_space() {
    let mut bed = Bed::new(HistoryMode::Full);
    let recipient = bed.key_of(&person(BOB)).expect("his key");
    let kinds = WrapKind::ALL.iter();
    for kind in kinds.filter(|kind| **kind != WrapKind::SpaceKey) {
        let key = wrapped(*kind, recipient, 1);
        let refused = bed.is_refused(ALICE, grant(person(BOB), GrantRole::Viewer), vec![key]);
        let not_needed = KeyRefused::NotNeeded { epoch: epoch(1) };
        assert_eq!(refused, Refused::Key(not_needed), "{kind:?}");
    }
}

/// The key of another space under the name of this one would lie in its rows, and Bob could open nothing with it.
#[test]
fn a_key_that_names_another_space_is_refused() {
    let mut bed = Bed::new(HistoryMode::Full);
    let mut key = bed.key_for(&person(BOB), 1);
    key.of = KeyOf::Space { space: OTHER_SPACE };
    let refused = bed.is_refused(ALICE, grant(person(BOB), GrantRole::Viewer), vec![key]);
    let other = KeyRefused::OfSomethingElse { epoch: epoch(1) };
    assert_eq!(refused, Refused::Key(other));
}

/// A laptop with real keys. Its number is `n`.
struct Laptop {
    n: u8,
    keys: StrongKeys,
}

impl Laptop {
    fn new(n: u8) -> Laptop {
        let bundle = KeyBundle::generate(&mut SeededEntropy::from_u64(u64::from(n)));
        let keys = StrongKeys::from_bundle(&bundle.expect("a bundle"));
        Laptop {
            n,
            keys: keys.expect("strong keys"),
        }
    }

    /// Bob adds this laptop to his devices.
    fn is_bobs(&self, bed: &mut Bed) {
        let public = self.keys.public().expect("public halves").to_bytes();
        let columns = StrongColumns::from_bytes(&public).expect("both keys");
        let add = Op::DeviceAdd {
            member: member(BOB),
            device: device(self.n),
            keys: PublicKeys::from_columns(columns).expect("keys of a device"),
            note: None,
        };
        bed.team_adds(BOB, &[], add);
    }

    /// Seals key 1 of a space to somebody. `as_device` is the number that stands on the outside.
    fn seals(&self, about: &Ctx, to: &StrongKeys, as_device: u8) -> Vec<u8> {
        let public = to.public().expect("public halves");
        let target = Target {
            to: &public.kem,
            ctx: about,
        };
        let signer = Signer {
            device: &device(as_device),
            keys: &self.keys,
        };
        let draws = &mut SeededEntropy::from_u64(5);
        let sealed = wrap(&Policy::strongest(), &target, b"the key", &signer, draws);
        sealed.expect("sealed").to_bytes()
    }
}

/// The key of this space with this number and the byte `id` in all places of its id.
fn named(space: SpaceId, number: u32, id: u8) -> NamedSpaceKey {
    NamedSpaceKey {
        space,
        epoch: epoch(number),
        id: KeyId::from_bytes([id; KeyId::LEN]),
    }
}

/// Everything about the key that comes is right but one thing.
#[test]
fn a_key_is_what_it_says_on_its_outside() {
    // The first entry of the list names key 1, and its id has a 1 in all places.
    let mut bed = Bed::new(HistoryMode::Full);
    let (bobs, stranger, carol) = (Laptop::new(0x41), Laptop::new(0x42), Laptop::new(0x43));
    bobs.is_bobs(&mut bed);
    let (team, list) = (bed.team(), bed.list());
    let there = Named {
        list: &list,
        entry: None,
    };
    let kem = |of: &Laptop| KeyId::of_kem(&of.keys.public().expect("public halves").kem);
    let (key_for_carol, older_for_carol) = {
        let (epoch, to) = (epoch(1), kem(&carol));
        (WrapName::Key { epoch, to }, WrapName::Older { epoch, to })
    };
    let first = named(SPACE, 1, 1).ctx(&key_for_carol);
    let key = |kind, sealed: Vec<u8>| WrappedKey {
        envelope: Envelope::new(sealed).expect("a short envelope"),
        ..wrapped(kind, kem(&carol), 1)
    };
    let says = |key: WrappedKey| sound(&device(bobs.n), &[key], &there, &team);
    let wrong = |why| {
        Err(Unsound {
            epoch: epoch(1),
            why,
        })
    };

    let right = bobs.seals(&first, &carol.keys, bobs.n);
    assert_eq!(says(key(WrapKind::SpaceKey, right.clone())), Ok(()));
    let link = named(SPACE, 1, 1).ctx(&older_for_carol);
    let link = bobs.seals(&link, &carol.keys, bobs.n);
    assert_eq!(says(key(WrapKind::Older, link.clone())), Ok(()));

    let of = |named: NamedSpaceKey| {
        let sealed = bobs.seals(&named.ctx(&key_for_carol), &carol.keys, bobs.n);
        key(WrapKind::SpaceKey, sealed)
    };
    for (key, why, what) in [
        (
            of(named(OTHER_SPACE, 1, 1)),
            WhyUnsound::Context,
            "it is of another space",
        ),
        (
            of(named(SPACE, 2, 1)),
            WhyUnsound::Context,
            "it has another number",
        ),
        (
            of(named(SPACE, 1, 2)),
            WhyUnsound::Context,
            "the list names another key 1",
        ),
        (
            WrappedKey {
                epoch: epoch(2),
                ..of(named(SPACE, 2, 2))
            },
            WhyUnsound::Context,
            "no entry names a key 2",
        ),
        (
            key(WrapKind::SpaceKey, link),
            WhyUnsound::Context,
            "it is the key for whoever has the next one",
        ),
        (
            key(WrapKind::MemberKey, right.clone()),
            WhyUnsound::Context,
            "it is said to be the key of a person",
        ),
        (
            key(
                WrapKind::SpaceKey,
                bobs.seals(&first, &stranger.keys, bobs.n),
            ),
            WhyUnsound::Recipient,
            "only the stranger can open it",
        ),
        (
            key(
                WrapKind::SpaceKey,
                stranger.seals(&first, &carol.keys, stranger.n),
            ),
            WhyUnsound::Signer,
            "another device signed it",
        ),
        (
            key(
                WrapKind::SpaceKey,
                stranger.seals(&first, &carol.keys, bobs.n),
            ),
            WhyUnsound::Signature,
            "another device signed it in his name",
        ),
        (
            key(WrapKind::SpaceKey, vec![1, 2, 3]),
            WhyUnsound::Suite,
            "it is no sealed key",
        ),
    ] {
        let expected = Err(Unsound {
            epoch: key.epoch,
            why,
        });
        assert_eq!(says(key), expected, "{what}");
    }
    // The log of the team does not know the device that signed the change.
    let right = key(WrapKind::SpaceKey, right);
    let unknown = sound(&device(stranger.n), &[right], &there, &team);
    assert_eq!(unknown, wrong(WhyUnsound::Signer));
}

/// The list does not name a new key yet. The entry that comes with it does.
#[test]
fn a_new_key_is_the_one_that_its_entry_names() {
    let mut bed = Bed::new(HistoryMode::Full);
    let (bobs, carol) = (Laptop::new(0x41), Laptop::new(0x43));
    bobs.is_bobs(&mut bed);
    let (team, list) = (bed.team(), bed.list());
    let to = KeyId::of_kem(&carol.keys.public().expect("public halves").kem);
    let op = rekey(2, UpTo::Nothing);
    let SpaceOp::Rekey { key_id, .. } = &op else {
        panic!("no new key: {op:?}")
    };
    let sealed = |id: KeyId| {
        let new = NamedSpaceKey {
            space: SPACE,
            epoch: epoch(2),
            id,
        };
        let about = new.ctx(&WrapName::Key {
            epoch: epoch(2),
            to,
        });
        let sealed = bobs.seals(&about, &carol.keys, bobs.n);
        WrappedKey {
            envelope: Envelope::new(sealed).expect("a short envelope"),
            ..wrapped(WrapKind::SpaceKey, to, 2)
        }
    };
    let comes = |id| {
        let named = Named {
            list: &list,
            entry: Some(&op),
        };
        sound(&device(bobs.n), &[sealed(id)], &named, &team)
    };
    assert_eq!(comes(*key_id), Ok(()));
    let another = Unsound {
        epoch: epoch(2),
        why: WhyUnsound::Context,
    };
    assert_eq!(comes(KeyId::from_bytes([1; KeyId::LEN])), Err(another));
}

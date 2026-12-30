//! Is the key of a credential one the group uses ([`credential_key_standing`])? A good certificate alone
//! does not say so: whoever knows the identity key can certify a key of its own (planning/architecture.md
//! section 2.4 "each node also checks each connection against its replicated copy of the registry"). And the
//! registry alone does not say so either, when its database was set back.

use azlin_creds::{certify, verify_cert, SeedSigner};
use azlin_regbase::{KeyEpoch, LeaderTime, MetaGroupId, SignerId};

use super::support::*;
use crate::keys::{
    credential_key_standing, EpochPin, KeyCmd, KeyOutcome, KeyPins, KeyRows, KeyStanding, PinFault,
    Pinned, CREDENTIAL_TAIL,
};
use crate::rows::{KeyKind, RevokeReason};
use crate::store::RegistryRead;
use crate::testkit::{map_mark, signing_key, CountingRead};

/// The standing of a key in the group, as a server with the numbers of today sees it.
fn standing(world: &World, epoch: KeyEpoch, key: &SignerId, now: LeaderTime) -> KeyStanding {
    credential_key_standing(&world.reg, &world.pinned(), GROUP, epoch, key, now).unwrap()
}

/// Somebody stole this credential key.
fn stolen(epoch: u32) -> KeyCmd {
    KeyCmd::Revoke {
        kind: KeyKind::Credential,
        epoch: e(epoch),
        reason: RevokeReason::Compromised,
    }
}

/// The id of credential key `epoch`.
fn id_of(world: &World, epoch: u32) -> SignerId {
    world.row(KeyKind::Credential, epoch).public.id()
}

/// A key along its life: it counts from the moment it signs until its last credential has ended, to the
/// second, whether or not the tick has passed meanwhile.
#[test]
fn a_key_counts_while_its_credentials_live() {
    let mut world = World::founded(&[1, 2, 3]);
    let first = id_of(&world, 1);
    assert_eq!(standing(&world, e(1), &first, at(0, 0)), KeyStanding::Good);

    world.lead(at(23, 0));
    let second = id_of(&world, 2);
    let early = standing(&world, e(2), &second, at(23, 0));
    assert_eq!(early, KeyStanding::NotInUse, "nobody issues with it yet");
    assert!(
        early.another_server_may_know_more() && !early.is_alarm(),
        "a server that is a moment behind sees the same after the change"
    );

    world.lead(at(30, 0));
    let tail = CREDENTIAL_TAIL.as_secs();
    let last = standing(&world, e(1), &first, at(30, tail - 1));
    assert_eq!(last, KeyStanding::Good);
    let over = standing(&world, e(1), &first, at(30, tail));
    assert_eq!(over, KeyStanding::Ended, "before the tick");
    world.sweep(at(30, tail));
    let over = standing(&world, e(1), &first, at(30, tail));
    assert_eq!(over, KeyStanding::Ended, "after the tick");
    assert_eq!(
        standing(&world, e(2), &second, at(31, 0)),
        KeyStanding::Good
    );

    assert_eq!(world.apply(&stolen(2), at(31, 0)), KeyOutcome::Done);
    let revoked = standing(&world, e(2), &second, at(31, 0));
    assert_eq!(revoked, KeyStanding::Revoked);
}

/// The hostile act: voter 3 was removed and remembers the identity key. It certifies a key of its own,
/// first with the number of the key in use, then with the next one. Both certificates are good by every
/// signature, and neither key counts.
#[test]
fn a_certificate_made_outside_the_registry_opens_nothing() {
    let mut world = World::founded(&[1, 2, 3]);
    world.set_voters(&[1, 2]);
    let now = at(1, 0);
    let anchors = world.reg.anchors().unwrap();
    let mine = signing_key(66);
    for (number, expected) in [
        (1, KeyStanding::AnotherKey),
        (2, KeyStanding::Unknown),
        (u32::MAX, KeyStanding::Unknown),
    ] {
        let cert = certify(
            &SeedSigner::new(identity_key(1)),
            GROUP,
            e(number),
            mine.public().clone(),
            now,
            at(30, 0),
            &mut world.ent,
        )
        .unwrap();
        assert_eq!(verify_cert(&cert, &anchors), Ok(()), "the signatures hold");
        let stands = standing(&world, cert.epoch, &cert.cred_pub.id(), now);
        assert_eq!(stands, expected, "number {number}");
        assert_eq!(stands.is_alarm(), stands == KeyStanding::AnotherKey);
    }
}

/// What is no credential key of this group is none: number zero, another group's number, and the identity
/// key, which certifies and signs no credential.
#[test]
fn only_this_groups_credential_keys_count() {
    let world = World::founded(&[1, 2, 3]);
    let key = id_of(&world, 1);
    let now = at(0, 0);
    assert_eq!(standing(&world, e(0), &key, now), KeyStanding::Unknown);
    let other = MetaGroupId::new(1);
    let of_the_other = Pinned::Known(numbers_of_a_first_map(other));
    let there = credential_key_standing(&world.reg, &of_the_other, other, e(1), &key, now);
    assert_eq!(there, Ok(KeyStanding::Unknown));
    let identity = identity_key(1).public().id();
    assert_eq!(
        standing(&world, e(1), &identity, now),
        KeyStanding::AnotherKey
    );
}

/// A server whose numbers are gone, or are another group's, lets nobody in: not even the key that signs. It
/// does not take the registry's word, and the device asks another server.
#[test]
fn a_server_without_the_numbers_lets_nobody_in() {
    let world = World::founded(&[1, 2, 3]);
    let key = id_of(&world, 1);
    let foreign = Pinned::Known(numbers_of_a_first_map(MetaGroupId::new(1)));
    for (pinned, fault) in [
        (Pinned::Missing, PinFault::Missing),
        (foreign, PinFault::OtherGroup),
    ] {
        let answer =
            credential_key_standing(&world.reg, &pinned, GROUP, e(1), &key, at(0, 0)).unwrap();
        assert_eq!(answer, KeyStanding::NoNumbers(fault));
        assert!(answer.another_server_may_know_more());
    }
}

/// The hostile act: key 1 was stolen and revoked, then the registry is set back to a copy in which key 1 is
/// the active one. The thief comes with a credential that key 1 signed. No server lets it in, whether or not a
/// new key was made before the database was set back, also a server that never voted, and also while nobody
/// leads and makes a new key. When the leader has made one, the registry itself says that key 1 is over.
#[test]
fn after_a_set_back_no_node_accepts_what_an_ended_key_signs() {
    let mut world = World::founded(&[1, 2, 3]);
    let copy = world.clone();
    let key = id_of(&world, 1);
    let now = at(1, 0);
    assert_eq!(standing(&copy, e(1), &key, now), KeyStanding::Good);
    assert_eq!(world.apply(&stolen(1), now), KeyOutcome::Done);
    let mut replaced = world.clone();
    replaced.lead(now);
    assert_eq!(replaced.active(), Some(e(2)));

    for today in [&world, &replaced] {
        let mut back = restored(&copy, today);
        assert_eq!(back.active(), Some(e(1)), "so the old database says");
        let rows = KeyRows::read(&today.reg, GROUP).unwrap();
        let followed = Pinned::Known(numbers_of_a_first_map(GROUP).raised_by(&rows));
        for pinned in [back.pinned(), followed] {
            let answer = credential_key_standing(&back.reg, &pinned, GROUP, e(1), &key, now);
            assert_eq!(answer, Ok(KeyStanding::RowsBehind));
        }
        assert!(KeyStanding::RowsBehind.another_server_may_know_more());

        back.lead(now);
        assert_eq!(standing(&back, e(1), &key, now), KeyStanding::Ended);
        let next = back.active().unwrap();
        let answer = standing(&back, next, &id_of(&back, next.get()), now);
        assert_eq!(answer, KeyStanding::Good);
    }
}

/// The hostile act: key 1 is the one before the active key, and its last credentials still live. It is found
/// out that key 1 was stolen, and it is revoked. Then the registry is set back by an hour. Key 2 is the active
/// one in the copy as it is today, so nothing in the numbers of the active key says that the copy is old; the
/// server remembers that the credentials of key 1 do not count.
#[test]
fn the_key_before_the_active_one_does_not_count_again_once_it_was_revoked() {
    let mut world = World::founded(&[1, 2, 3]);
    world.lead(at(23, 0));
    world.lead(at(30, 0));
    let copy = world.clone();
    let (first, second) = (id_of(&world, 1), id_of(&world, 2));
    let now = at(30, 3_600);
    assert_eq!(standing(&copy, e(1), &first, now), KeyStanding::Good);
    assert_eq!(world.apply(&stolen(1), now), KeyOutcome::Done);

    let back = restored(&copy, &world);
    assert_eq!(standing(&back, e(1), &first, now), KeyStanding::RowsBehind);
    assert_eq!(standing(&back, e(2), &second, now), KeyStanding::Good);
}

/// After the loss of most servers the owner signs a map with numbers above everything that was ever given out.
/// A server that is left knows nothing of the time after its copy, and no key of the copy counts for it any
/// more: not the active one and not the one before it.
#[test]
fn a_map_with_higher_numbers_ends_every_key_below_them() {
    let mut world = World::founded(&[1, 2, 3]);
    world.lead(at(23, 0));
    world.lead(at(30, 0));
    let numbers = EpochPin::new(e(40), e(41));
    let named = KeyPins::of(GROUP, map_mark(2), EpochPin::NONE_YET, numbers);
    world.pins = world.pins.raised_to(&named);
    for epoch in [1, 2] {
        let answer = standing(&world, e(epoch), &id_of(&world, epoch), at(30, 60));
        assert_eq!(answer, KeyStanding::RowsBehind, "key {epoch}");
    }
}

/// A node asks this for each connection, so it is one read of one row, however many keys there are. For the
/// key before the active one it is one more read, of the group's few rows.
#[test]
fn the_question_costs_one_read() {
    let mut world = World::founded(&[1, 2, 3]);
    world.lead(at(23, 0));
    world.lead(at(30, 0));
    let counts = |epoch: u32| {
        let counted = CountingRead::new(&world.reg);
        let key = id_of(&world, epoch);
        let answer =
            credential_key_standing(&counted, &world.pinned(), GROUP, e(epoch), &key, at(30, 0));
        assert_eq!(answer, Ok(KeyStanding::Good), "key {epoch}");
        counted.counts().into_iter().collect::<Vec<_>>()
    };
    assert_eq!(counts(2), [("key_epochs_page", 1)]);
    assert_eq!(counts(1), [("key_epochs", 1), ("key_epochs_page", 1)]);
}

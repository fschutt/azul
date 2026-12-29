//! Is the key of a credential one the group uses ([`credential_key_standing`])? A good certificate alone
//! does not say so: whoever knows the identity key can certify a key of its own (planning/architecture.md
//! section 2.4 "each node also checks each connection against its replicated copy of the registry").

use azlin_creds::{certify, verify_cert, SeedSigner};
use azlin_regbase::{KeyEpoch, LeaderTime, MetaGroupId, SignerId};

use super::support::*;
use crate::keys::{credential_key_standing, KeyCmd, KeyOutcome, KeyStanding, CREDENTIAL_TAIL};
use crate::rows::{KeyKind, RevokeReason};
use crate::store::RegistryRead;
use crate::testkit::{signing_key, CountingRead};

/// The standing of a key in the group.
fn standing(world: &World, epoch: KeyEpoch, key: &SignerId, now: LeaderTime) -> KeyStanding {
    credential_key_standing(&world.reg, GROUP, epoch, key, now).unwrap()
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
    assert!(early.is_alarm());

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

    let revoke = KeyCmd::Revoke {
        kind: KeyKind::Credential,
        epoch: e(2),
        reason: RevokeReason::Compromised,
    };
    assert_eq!(world.apply(&revoke, at(31, 0)), KeyOutcome::Done);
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
        assert_ne!(stands, KeyStanding::Good);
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
    let there = credential_key_standing(&world.reg, other, e(1), &key, now);
    assert_eq!(there, Ok(KeyStanding::Unknown));
    let identity = identity_key(1).public().id();
    assert_eq!(
        standing(&world, e(1), &identity, now),
        KeyStanding::AnotherKey
    );
}

/// A node asks this for each connection, so it is one read of one row, however many keys there are.
#[test]
fn the_question_costs_one_read() {
    let mut world = World::founded(&[1, 2, 3]);
    world.lead(at(23, 0));
    world.lead(at(30, 0));
    let counted = CountingRead::new(&world.reg);
    let answer =
        credential_key_standing(&counted, GROUP, e(2), &id_of(&world, 2), at(30, 0)).unwrap();
    assert_eq!(answer, KeyStanding::Good);
    assert_eq!(
        counted.counts().into_iter().collect::<Vec<_>>(),
        [("key_epochs_page", 1)]
    );
}

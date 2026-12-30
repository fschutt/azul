//! A database that was set back brings old keys with it, and none of them signs again (the storage plan:
//! "counters never go back", "no pin is a refusal"; planning/architecture.md section 2.17).

use azlin_regbase::AnchorsFrom;

use super::support::*;
use crate::canon::{Canon, Reader, Writer};
use crate::keys::{
    key_status, open_identity, open_live, plan_rotation, try_waiting_key, AnchorsFault, EpochPin,
    ForceWhy, KeyCmd, KeyError, KeyOutcome, KeyPins, KeyRows, KeyTrouble, OperatorNeed, PinFault,
    Pinned, PlanError,
};
use crate::rows::{KeyKind, KeyState, RevokeReason};
use crate::store::{Change, RegistryRead, RegistryStore};
use crate::testkit::{another_map, from_map, map_mark, signing_key};

/// The group is on key 3. The database is restored from the copy of day 5, in which key 1 is active and
/// every voter's sealed copy of it is there. No voter opens it. The leader makes key 4, a number that was
/// never given out, and key 1 is over in the restored registry too.
#[test]
fn an_older_key_does_not_sign_again_after_a_restore() {
    let mut world = World::founded(&[1, 2, 3]);
    let copy = world.clone();
    for day in [23, 30, 53, 60] {
        world.lead(at(day, 0));
    }
    assert_eq!(world.active(), Some(e(3)));

    let now = at(61, 0);
    let mut world = restored(&copy, &world);
    assert_eq!(world.active(), Some(e(1)), "so the old database says");
    assert_eq!(world.row(KeyKind::Credential, 1).sealed.len(), 3);
    for voter in [1, 2, 3] {
        assert_eq!(
            world.open(voter).unwrap_err(),
            KeyError::OlderThanSeen {
                kind: KeyKind::Credential,
                offered: e(1),
                signs_from: e(3)
            }
        );
    }
    let status = key_status(&world.reg, GROUP, v(1), now, &world.pinned()).unwrap();
    assert!(status.faults.contains(&KeyTrouble::ActiveOlderThanSeen));
    let behind = KeyTrouble::RowsBehind(KeyKind::Credential);
    assert!(status.faults.contains(&behind));

    let plan = world.plan(now);
    assert_eq!(plan.force, Some(ForceWhy::OlderThanSeen));
    assert_eq!(plan.stage.map(|stage| stage.epoch), Some(e(4)));
    let cmd = world.new_key(now);
    assert_eq!(world.apply(&cmd, now), KeyOutcome::Done);
    let old = world.row(KeyKind::Credential, 1);
    assert_eq!(old.state, KeyState::Retired, "nobody finds it active");
    assert!(old.sealed.is_empty());
    let rows = KeyRows::read(&world.reg, GROUP).unwrap();
    assert_eq!(
        rows.pin_of(KeyKind::Credential),
        EpochPin::new(e(4), e(2)),
        "key 1 is over for a server too that has nothing but these rows"
    );
    world.lead(now);
    assert_eq!(world.open(2).unwrap().epoch(), e(4));
}

/// A key that was revoked after the copy was made has the SAME number in the copy, and it is active there.
/// The highest number alone would let it in; the voters remember that key 1 may not sign any more.
#[test]
fn a_revoked_key_does_not_come_back_with_the_restore_either() {
    let mut world = World::founded(&[1, 2, 3]);
    let copy = world.clone();
    let revoke = KeyCmd::Revoke {
        kind: KeyKind::Credential,
        epoch: e(1),
        reason: RevokeReason::Compromised,
    };
    assert_eq!(world.apply(&revoke, at(1, 0)), KeyOutcome::Done);

    let mut world = restored(&copy, &world);
    assert_eq!(world.active(), Some(e(1)));
    assert!(matches!(world.open(1), Err(KeyError::OlderThanSeen { .. })));
    world.lead(at(1, 60));
    assert_eq!(world.active(), Some(e(2)));
    assert_eq!(world.state(1), KeyState::Retired);
}

/// The copy was made while key 2 was waiting. Key 2 signed since, and key 3 took over: the waiting key of
/// the copy is an old one and is neither tried nor activated.
#[test]
fn an_old_waiting_key_is_not_taken_up_again() {
    let mut world = World::founded(&[1, 2, 3]);
    world.lead(at(23, 0));
    let copy = world.clone();
    for day in [30, 53, 60] {
        world.lead(at(day, 0));
    }
    let now = at(60, 60);
    let mut world = restored(&copy, &world);
    assert_eq!(world.state(2), KeyState::Probed);
    let plan = world.plan(now);
    assert_eq!((plan.probe, plan.activate), (None, None));
    assert_eq!(plan.stage.map(|stage| stage.epoch), Some(e(4)));
    let (holder, pinned) = (world.holder(), world.pinned());
    let mut ent = world.ent.clone();
    assert!(matches!(
        try_waiting_key(&world.reg, &holder, GROUP, &pinned, now, &mut ent),
        Err(KeyError::OlderThanSeen { .. })
    ));
    world.lead(now);
    assert_eq!(world.active(), Some(e(4)));
    assert_eq!(world.state(2), KeyState::Retired);
}

/// The copy was made while key 1 signed and nothing waited. Key 2 was made since, and it still waits: key 1 is
/// the active one today as well, so it signs on. But the registry has forgotten that number 2 was given out,
/// and the status line says so although no key is too old.
#[test]
fn a_registry_that_forgot_a_waiting_key_shows_in_the_status() {
    let mut world = World::founded(&[1, 2, 3]);
    let copy = world.clone();
    let now = at(23, 0);
    world.lead(now);
    let world = restored(&copy, &world);
    assert_eq!(world.open(1).unwrap().epoch(), e(1));
    let status = key_status(&world.reg, GROUP, v(1), now, &world.pinned()).unwrap();
    assert_eq!(status.faults, [KeyTrouble::RowsBehind(KeyKind::Credential)]);
    assert_eq!(world.plan(now).stage.map(|stage| stage.epoch), Some(e(3)));
}

/// The registry has the anchors of an older map than the newest one its servers have checked. The older map can
/// name an identity key that was dropped because it was stolen, so no key is opened, tried or made until the
/// leader has written the newest anchors.
#[test]
fn the_anchors_of_an_older_map_are_not_used() {
    let mut world = World::founded(&[1, 2, 3]);
    world.lead(at(23, 0));
    let copy = world.clone();
    world.name_identities(&[1, 2]);
    let newest = world.reg.anchors().unwrap();

    let mut world = restored(&copy, &world);
    let (now, holder, pinned) = (at(23, 60), world.holder(), world.pinned());
    let fault = AnchorsFault::Behind {
        stored: from_map(1),
        seen: map_mark(2),
    };
    let behind = KeyError::Anchors(fault);
    assert_eq!(
        open_live(&world.reg, &holder, GROUP, &pinned).unwrap_err(),
        behind
    );
    assert_eq!(
        open_identity(&world.reg, &holder, GROUP, &pinned).unwrap_err(),
        behind
    );
    let mut ent = world.ent.clone();
    assert_eq!(
        try_waiting_key(&world.reg, &holder, GROUP, &pinned, now, &mut ent),
        Err(behind)
    );
    assert_eq!(
        plan_rotation(&world.reg, GROUP, now, &world.rules, &pinned),
        Err(PlanError::Anchors(fault))
    );
    let status = key_status(&world.reg, GROUP, v(1), now, &pinned).unwrap();
    assert_eq!(status.faults, [KeyTrouble::Anchors(fault)]);

    world.reg.commit(&[Change::PutAnchors(newest)]).unwrap();
    assert_eq!(world.open(1).unwrap().epoch(), e(1));
    world.lead(at(30, 0));
    assert_eq!(world.active(), Some(e(2)));
}

/// The identity key is pinned as well. The map of today names key 2; the restored registry has key 1, and the
/// leader has written the newest anchors into it.
#[test]
fn an_older_identity_key_certifies_nothing_after_a_restore() {
    let mut world = World::founded(&[1, 2, 3]);
    let copy = world.clone();
    world.name_identities(&[1, 2]);
    let newest = world.reg.anchors().unwrap();
    assert_eq!(world.install(2, 2, at(1, 0)), KeyOutcome::Done);

    let mut world = restored(&copy, &world);
    world.reg.commit(&[Change::PutAnchors(newest)]).unwrap();
    let refused = open_identity(&world.reg, &world.holder(), GROUP, &world.pinned());
    assert_eq!(
        refused.unwrap_err(),
        KeyError::OlderThanSeen {
            kind: KeyKind::Identity,
            offered: e(1),
            signs_from: e(2)
        }
    );
    let plan = world.plan(at(23, 0));
    assert_eq!(plan.needs, [OperatorNeed::IdentityOlderThanSeen]);
    assert_eq!(plan.stage, None);
}

/// A voter without pins opens nothing, makes nothing and says so. It never takes the registry's word for
/// what is the newest key.
#[test]
fn a_voter_without_pins_opens_no_key() {
    let world = World::founded(&[1, 2, 3]);
    let holder = world.holder();
    let now = at(23, 0);
    let foreign = Pinned::Known(numbers_of_a_first_map(azlin_regbase::MetaGroupId::new(1)));
    for (pinned, fault) in [
        (Pinned::Missing, PinFault::Missing),
        (foreign, PinFault::OtherGroup),
    ] {
        assert_eq!(
            open_live(&world.reg, &holder, GROUP, &pinned).unwrap_err(),
            KeyError::Pin(fault)
        );
        assert_eq!(
            open_identity(&world.reg, &holder, GROUP, &pinned).unwrap_err(),
            KeyError::Pin(fault)
        );
        assert_eq!(
            plan_rotation(&world.reg, GROUP, now, &world.rules, &pinned),
            Err(PlanError::Pin(fault))
        );
        let status = key_status(&world.reg, GROUP, v(1), now, &pinned).unwrap();
        assert_eq!(status.faults, [KeyTrouble::Pins(fault)]);
        assert_eq!(status.active, Some(e(1)), "the rest of the line is there");
    }
}

/// Pins only grow, whatever registry they are shown, and they are what the rows say after each step.
#[test]
fn pins_never_go_back() {
    let numbers = |world: &World| {
        let pin = world.pins.pin(KeyKind::Credential);
        (pin.given_out().get(), pin.signs_from().get())
    };
    let mut world = World::founded(&[1, 2, 3]);
    let start = KeyRows::read(&world.reg, GROUP).unwrap();
    assert_eq!(numbers(&world), (1, 1));
    world.lead(at(23, 0));
    assert_eq!(numbers(&world), (2, 1), "key 2 is made, key 1 signs");
    world.lead(at(30, 0));
    assert_eq!(numbers(&world), (2, 2));
    let revoke = KeyCmd::Revoke {
        kind: KeyKind::Credential,
        epoch: e(2),
        reason: RevokeReason::Operator,
    };
    assert_eq!(world.apply(&revoke, at(31, 0)), KeyOutcome::Done);
    assert_eq!(numbers(&world), (2, 3), "nothing up to key 2 signs");

    let before = world.pins;
    assert_eq!(world.pins.raised_by(&start), before, "an older registry");
    let empty = KeyRows::read(&World::new(&[1]).reg, GROUP).unwrap();
    assert_eq!(world.pins.raised_by(&empty), before, "an empty registry");
    let other = azlin_regbase::MetaGroupId::new(1);
    let mut row = world.row(KeyKind::Credential, 1);
    (row.group, row.epoch, row.state) = (other, e(9), KeyState::Active);
    world.force_row(row);
    let foreign = KeyRows::read(&world.reg, other).unwrap();
    assert_eq!(foreign.latest(KeyKind::Credential), e(9));
    assert_eq!(world.pins.raised_by(&foreign), before, "another group");

    // A newer map raises them, an older one does not, and another group's numbers change nothing.
    let named = |group, given_out, from| {
        KeyPins::of(
            group,
            map_mark(5),
            EpochPin::NONE_YET,
            EpochPin::new(e(given_out), e(from)),
        )
    };
    let raised = before.raised_to(&named(GROUP, 40, 41));
    let pin = raised.pin(KeyKind::Credential);
    assert_eq!((pin.given_out(), pin.signs_from()), (e(40), e(41)));
    assert_eq!((before.map(), raised.map()), (map_mark(1), map_mark(5)));
    assert_eq!(raised.pin(KeyKind::Identity), before.pin(KeyKind::Identity));
    assert_eq!(raised.raised_to(&before), raised, "an older map");
    assert_eq!(before.raised_to(&named(other, 40, 41)), before);

    // Another map with the number of the one that it has says nothing to this server, however high its numbers
    // are: with them somebody who has one map key could end every credential key of the group.
    let twin = KeyPins::of(
        GROUP,
        another_map(5),
        EpochPin::NONE_YET,
        EpochPin::new(e(90), e(91)),
    );
    assert_eq!(raised.raised_to(&twin), raised);
}

/// Two operators sign at the same time, and both maps have the number 2. The voter has checked one of them, and
/// the leader wrote the anchors of the other one into the registry. The number alone says that all is well; the
/// hash does not, so no key is opened or made.
#[test]
fn the_anchors_of_another_map_with_this_number_are_not_used() {
    let mut world = World::founded(&[1, 2, 3]);
    world.lead(at(23, 0));
    world.name_identities(&[1, 2]);
    let mut foreign = world.reg.anchors().unwrap();
    foreign.from = AnchorsFrom::Map(another_map(2));
    world.reg.commit(&[Change::PutAnchors(foreign)]).unwrap();

    let (now, pinned) = (at(23, 60), world.pinned());
    let fault = AnchorsFault::OfAnotherMap {
        stored: AnchorsFrom::Map(another_map(2)),
        seen: map_mark(2),
    };
    assert_eq!(
        open_live(&world.reg, &world.holder(), GROUP, &pinned).unwrap_err(),
        KeyError::Anchors(fault)
    );
    assert_eq!(
        plan_rotation(&world.reg, GROUP, now, &world.rules, &pinned),
        Err(PlanError::Anchors(fault))
    );
    let status = key_status(&world.reg, GROUP, v(1), now, &pinned).unwrap();
    assert_eq!(status.faults, [KeyTrouble::Anchors(fault)]);
}

/// Anchors that came from no map are older than every map.
#[test]
fn the_anchors_of_no_map_are_not_used() {
    let mut world = World::founded(&[1, 2, 3]);
    let mut none = world.reg.anchors().unwrap();
    none.from = AnchorsFrom::NoMap;
    world.reg.commit(&[Change::PutAnchors(none)]).unwrap();
    assert_eq!(
        open_live(&world.reg, &world.holder(), GROUP, &world.pinned()).unwrap_err(),
        KeyError::Anchors(AnchorsFault::Behind {
            stored: AnchorsFrom::NoMap,
            seen: map_mark(1),
        })
    );
}

/// The bytes a server stores: 78, and nothing but these 78.
#[test]
fn the_stored_form_of_the_pins_is_strict() {
    let numbers = [
        0, 0, 0, 2, 0, 0, 0, 1, // the identity key
        0, 0, 0, 9, 0, 0, 0, 8, // the credential key
        0, 0, 0, 7, // the lowest key whose credentials count
    ];
    let expected = [
        [0, 3].as_slice(),          // the group
        &[0, 0, 0, 0, 0, 0, 0, 5],  // the number of the map
        map_mark(5).hash().bytes(), // its hash
        &numbers,
    ]
    .concat();
    assert_eq!(expected.len(), 78);
    let read = |bytes: &[u8]| {
        let mut r = Reader::new(bytes);
        let pins = KeyPins::get(&mut r)?;
        r.finish()?;
        Ok::<KeyPins, crate::error::CanonError>(pins)
    };
    let pins = read(&expected).unwrap();
    assert_eq!((pins.group().get(), pins.map()), (3, map_mark(5)));
    assert_eq!(pins.pin(KeyKind::Identity), EpochPin::new(e(2), e(1)));
    assert_eq!(pins.pin(KeyKind::Credential), EpochPin::new(e(9), e(8)));
    assert_eq!((pins.counts(e(6)), pins.counts(e(7))), (false, true));
    let mut w = Writer::new();
    pins.put(&mut w);
    assert_eq!(w.into_bytes(), expected);
    assert!(read(&expected[..77]).is_err(), "cut short is no pin");
    assert!(read(&[expected.as_slice(), &[0]].concat()).is_err());
    let mut no_map = expected.clone();
    no_map[9] = 0;
    assert!(read(&no_map).is_err(), "no map has the number 0");
}

/// The key before the active one is in the copy, and it was revoked after the copy was made: nothing in the
/// restored registry says so. When the numbers show that the registry is an older one, that key ends too.
#[test]
fn after_a_restore_the_key_before_the_active_one_ends_as_well() {
    let mut world = World::founded(&[1, 2, 3]);
    world.lead(at(23, 0));
    world.lead(at(30, 0));
    let copy = world.clone();
    // After the copy: key 1 is revoked, and key 2 is replaced by key 3.
    for epoch in [1, 2] {
        let revoke = KeyCmd::Revoke {
            kind: KeyKind::Credential,
            epoch: e(epoch),
            reason: RevokeReason::Compromised,
        };
        assert_eq!(world.apply(&revoke, at(30, 60)), KeyOutcome::Done);
    }
    world.lead(at(30, 60));
    let mut world = restored(&copy, &world);
    assert_eq!(world.state(1), KeyState::Previous);
    let cmd = world.new_key(at(30, 120));
    assert_eq!(cert_of(&cmd).epoch, e(4));
    assert_eq!(world.apply(&cmd, at(30, 120)), KeyOutcome::Done);
    assert_eq!(world.state(1), KeyState::Retired);
    assert_eq!(world.state(2), KeyState::Retired);
}

/// A server that a map names for the first time has the numbers of that map. They are older than the registry,
/// because the credential key changes without a map; the log it follows raises them.
#[test]
fn the_numbers_of_the_map_are_raised_by_the_log() {
    let mut world = World::founded(&[1, 2, 3]);
    let first = EpochPin::new(e(1), e(1));
    let of_the_map = KeyPins::of(GROUP, map_mark(1), first, first);
    let copy = world.clone();
    for day in [23, 30] {
        world.lead(at(day, 0));
    }
    let rows = KeyRows::read(&world.reg, GROUP).unwrap();
    let followed = of_the_map.raised_by(&rows);
    assert_eq!(followed, world.pins);

    // The database is restored, and this server is the one that leads now: it opens nothing old.
    world.pins = followed;
    let world = restored(&copy, &world);
    assert!(matches!(world.open(2), Err(KeyError::OlderThanSeen { .. })));
}

/// A leader whose own pins are OLDER than the registry (it was away) does no harm: the registry's numbers
/// count, and its rows raise the pins.
#[test]
fn a_leader_that_was_away_does_not_set_the_numbers_back() {
    let mut world = World::founded(&[1, 2, 3]);
    let old_pins = world.pins;
    for day in [23, 30] {
        world.lead(at(day, 0));
    }
    world.pins = old_pins;
    assert_eq!(world.open(1).unwrap().epoch(), e(2));
    assert_eq!(world.plan(at(53, 0)).stage.map(|s| s.epoch), Some(e(3)));
    let again = stage_with(
        &mut world,
        1,
        signing_key(10),
        2,
        at(53, 0),
        at(90, 0),
        &[1, 2, 3],
    );
    assert!(matches!(
        world.apply(&again, at(53, 0)),
        KeyOutcome::Refused(_)
    ));
    assert_eq!(world.active(), Some(e(2)));
}

//! A new device asks: who may, how many may wait, and what a second question changes.

use azlin_regbase::{AccountId, DeviceId, MemberId, MemberKind, SealedBlob};

use super::support::*;
use crate::devices::{
    Begun, DeviceRefusal, EnrollBegin, Vouched, DEVICES_PER_MEMBER_HARD_MAX, MAX_PENDING_PER_MEMBER,
};
use crate::rows::{
    DeviceEvidence, DeviceState, MemberState, RevocationRow, RevocationSubject, RevokeReason,
};
use crate::store::{Change, RegistryRead};

/// A thousand strangers know Alice's number and ask to come in as her new device. Each of them has a good word of the sign-in, for himself
/// or for another device. None takes a place, and none hears whether there is an Alice. Then her own laptop asks.
#[test]
fn a_thousand_strangers_leave_the_owner_a_place() {
    let mut w = World::business();
    let (alice, bob) = (w.alice, w.bob);
    let nobody = MemberId::from_bytes([0xcc; 16]);
    let before = w.devices_of(alice);
    for n in 0..1_000u16 {
        let mut id = [0xee; 16];
        id[..2].copy_from_slice(&n.to_be_bytes());
        let device = DeviceId::from_bytes(id);
        let cmd = |member| EnrollBegin {
            device,
            ..w.asks(member, &new_device(77))
        };
        let (as_alice, as_nobody) = (cmd(alice), cmd(nobody));
        let elsewhere = AccountId::from_bytes([0xcc; 16]);
        let word = match n % 3 {
            0 => Vouched::for_tests(w.account, bob, device),
            1 => Vouched::for_tests(elsewhere, alice, device),
            _ => Vouched::for_tests(w.account, alice, DeviceId::from_bytes([0xdd; 16])),
        };
        for cmd in [as_alice, as_nobody] {
            let asked = w.run_with(NOW, &word, &cmd);
            assert_eq!(refusal(&asked), DeviceRefusal::NobodyVouches, "{n}");
        }
    }
    assert_eq!(w.devices_of(alice), before);
    assert_eq!(reply(&w.begin(alice, &new_device(78))), Begun::Waits);
}

/// Devices that wait take a place too. One that is taken out gives its place back.
#[test]
fn s9c_06_the_device_limit_counts_active_and_pending_devices() {
    let mut w = World::business();
    let (alice, bob) = (w.alice, w.bob);
    w.rules.max_devices_per_member = 2;
    let new = new_device(80);
    assert_eq!(refusal(&w.begin(bob, &new)), DeviceRefusal::DevicesFull);
    assert!(w.f.reg.device(&new.id).unwrap().is_none());

    let first = new_device(81);
    assert_eq!(reply(&w.begin(alice, &first)), Begun::Waits);
    let second = new_device(82);
    assert_eq!(
        refusal(&w.begin(alice, &second)),
        DeviceRefusal::DevicesFull
    );
    w.takes_out(first.id);
    assert_eq!(reply(&w.begin(alice, &second)), Begun::Waits);
}

/// Only so many wait at the same time, for each person. Devices that are out do not count.
#[test]
fn s9c_06_pending_enrollments_are_capped_and_revoked_devices_do_not_count() {
    let mut w = World::business();
    let (account, alice, bob) = (w.account, w.alice, w.bob);
    for _ in 0..20 {
        w.f.add_device(account, alice, DeviceState::Revoked);
    }
    let waiting: Vec<NewDevice> = (0..MAX_PENDING_PER_MEMBER)
        .map(|n| new_device(90 + n))
        .collect();
    for new in &waiting {
        assert_eq!(reply(&w.begin(alice, new)), Begun::Waits);
    }
    let over = new_device(99);
    assert_eq!(
        refusal(&w.begin(alice, &over)),
        DeviceRefusal::TooManyPending
    );
    assert!(w.f.reg.device(&over.id).unwrap().is_none());
    assert_eq!(reply(&w.begin(bob, &new_device(98))), Begun::Waits);
    w.takes_out(waiting[0].id);
    assert_eq!(reply(&w.begin(alice, &over)), Begun::Waits);
}

/// A policy that allows more than anybody may have allows the most that anybody may have.
#[test]
fn s9c_06_a_policy_above_the_hard_maximum_is_clamped() {
    let mut w = World::business();
    let (account, alice) = (w.account, w.alice);
    w.rules.max_devices_per_member = 200;
    for _ in 1..DEVICES_PER_MEMBER_HARD_MAX {
        w.f.add_device(account, alice, DeviceState::Active);
    }
    let new = new_device(100);
    assert_eq!(refusal(&w.begin(alice, &new)), DeviceRefusal::DevicesFull);
    let one = w.active_device(alice);
    w.takes_out(one);
    assert_eq!(reply(&w.begin(alice, &new)), Begun::Waits);
}

#[test]
fn s9c_06_who_cannot_begin() {
    let mut w = World::business();
    let (account, alice, bob) = (w.account, w.alice, w.bob);
    for state in MemberState::VARIANTS {
        if *state == MemberState::Active {
            continue;
        }
        w.edit_member(alice, |row| row.state = *state);
        let asked = w.begin(alice, &new_device(110));
        assert_eq!(refusal(&asked), DeviceRefusal::MemberNotActive, "{state:?}");
    }
    w.edit_member(alice, |row| {
        row.state = MemberState::Active;
        row.kind = MemberKind::App;
    });
    let asked = w.begin(alice, &new_device(111));
    assert_eq!(refusal(&asked), DeviceRefusal::NotAPerson);
    w.edit_member(alice, |row| row.kind = MemberKind::Person);
    assert_eq!(reply(&w.begin(alice, &new_device(112))), Begun::Waits);

    let nobody = MemberId::from_bytes([0xcc; 16]);
    let asked = w.begin(nobody, &new_device(113));
    assert_eq!(refusal(&asked), DeviceRefusal::NoSuchMember);
    let elsewhere = EnrollBegin {
        account: AccountId::from_bytes([0xcc; 16]),
        ..w.asks(alice, &new_device(114))
    };
    assert_eq!(
        refusal(&w.run(NOW, &elsewhere)),
        DeviceRefusal::NoSuchAccount
    );

    // Bob is out, whatever his own row says.
    w.f.reg.seed(&[Change::PutRevocation(RevocationRow {
        subject: RevocationSubject::Member(account, bob),
        at: day(NOW),
        reason: RevokeReason::MemberRemoved,
        prune_after: None,
    })]);
    let asked = w.begin(bob, &new_device(115));
    assert_eq!(refusal(&asked), DeviceRefusal::CredentialsRevoked);
}

/// Last week somebody tried four times to come in as Alice, and nobody has let him in. That takes none of her places.
#[test]
fn s9c_06_stale_begins_count_for_nothing() {
    let mut w = World::business();
    let (account, alice) = (w.account, w.alice);
    for _ in 0..4 {
        w.asked_days_ago(account, alice, 8);
    }
    assert_eq!(reply(&w.begin(alice, &new_device(120))), Begun::Waits);

    let mut w = World::business();
    for _ in 0..MAX_PENDING_PER_MEMBER {
        w.asked_days_ago(account, alice, 7);
    }
    let asked = w.begin(alice, &new_device(125));
    assert_eq!(refusal(&asked), DeviceRefusal::TooManyPending);
}

/// Alice's paper let her devices in last week, and the list of the team has not settled yet. They are hers, so they keep their places.
#[test]
fn s9c_06_a_device_that_was_let_in_keeps_its_place() {
    let mut w = World::business();
    let (account, alice) = (w.account, w.alice);
    for _ in 0..MAX_PENDING_PER_MEMBER {
        let id = w.asked_days_ago(account, alice, 30);
        w.edit_device(id, |row| row.hold_until = Some(at(NOW - DAY)));
    }
    let asked = w.begin(alice, &new_device(126));
    assert_eq!(refusal(&asked), DeviceRefusal::TooManyPending);
}

/// The same device may ask again. Another one with its number, or the same one for somebody else, gets nothing.
#[test]
fn s9c_07_begin_is_idempotent_and_never_overwrites() {
    let mut w = World::business();
    let (alice, bob) = (w.alice, w.bob);
    let new = new_device(130);
    let label = SealedBlob::new(vec![1, 2, 3]).unwrap();
    let cmd = EnrollBegin {
        label_sealed: Some(label.clone()),
        evidence: Some(DeviceEvidence::MdmCertificate),
        ..w.asks(alice, &new)
    };
    let first = w.run(NOW, &cmd);
    assert_eq!(reply(&first), Begun::Waits);
    assert!(
        first.events.is_empty() && first.effects.is_empty(),
        "nobody hears of it"
    );
    let stored = w.device(new.id);
    assert_eq!(
        (stored.state, stored.hold_until),
        (DeviceState::Pending, None)
    );
    assert_eq!(stored.evidence, Some(DeviceEvidence::MdmCertificate));
    assert_eq!(stored.label_sealed, Some(label));
    assert_eq!(stored.last_seen, day(NOW));
    assert_eq!((&stored.keys, stored.hardware), (&new.keys.bundles, None));

    let with_another_name = EnrollBegin {
        label_sealed: Some(SealedBlob::new(vec![9, 9]).unwrap()),
        ..w.asks(alice, &new)
    };
    let again = w.run(NOW + 3 * DAY, &with_another_name);
    assert_eq!(reply(&again), Begun::Waits);
    assert_no_effect(&again);

    let other_keys = EnrollBegin {
        keys: new_device(131).keys,
        ..w.asks(alice, &new)
    };
    let for_bob = w.asks(bob, &new);
    for cmd in [other_keys, for_bob] {
        assert_eq!(refusal(&w.run(NOW, &cmd)), DeviceRefusal::DeviceExists);
    }
    assert_eq!(w.device(new.id), stored);
}

/// The answer got lost, and meanwhile somebody has let the device in, or has said no.
#[test]
fn s9c_07_a_repeated_begin_never_resets_an_enrolled_device() {
    let mut w = World::business();
    let alice = w.alice;
    let until = at(NOW + 2 * DAY);
    let cases = [
        (DeviceState::Active, None, Begun::Approved),
        (DeviceState::Active, Some(until), Begun::Approved),
        (DeviceState::Pending, Some(until), Begun::Held { until }),
    ];
    for (seed, (state, hold_until, how_far)) in (132..).zip(cases) {
        let new = new_device(seed);
        w.begin(alice, &new);
        w.edit_device(new.id, |row| {
            row.state = state;
            row.hold_until = hold_until;
        });
        let before = w.device(new.id);
        let again = w.begin(alice, &new);
        assert_eq!(reply(&again), how_far);
        assert_no_effect(&again);
        assert_eq!(w.device(new.id), before);
    }

    let new = new_device(140);
    w.begin(alice, &new);
    w.takes_out(new.id);
    let again = w.begin(alice, &new);
    assert_eq!(refusal(&again), DeviceRefusal::DeviceExists);
    assert_eq!(w.device(new.id).state, DeviceState::Revoked);
}

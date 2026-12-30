//! A person is taken out.

use azlin_regbase::{AccountId, AccountRole, MemberId};

use super::support::*;
use crate::apply::Applied;
use crate::devices::{revoke_member, DeviceOutcome, DeviceRefusal};
use crate::events::{Audience, Effect, EventKind, EventSubject};
use crate::rows::{DeviceState, LogAction, MemberState, RevocationSubject, RevokeReason};
use crate::store::{Change, RegistryRead};

fn goes(w: &mut World, account: AccountId, member: MemberId) -> Applied<DeviceOutcome<usize>> {
    let ctx = w.next(NOW);
    let applied = revoke_member(
        &w.f.reg,
        &ctx,
        &account,
        &member,
        RevokeReason::MemberRemoved,
    );
    let applied = applied.unwrap();
    w.f.commit(&applied).unwrap();
    applied
}

/// Bob goes: his two devices, the one that still waits, and his links. Each device hears of it once, and the admins once. Nobody
/// else loses anything, and his own row is left to the team log.
#[test]
fn s9c_14_member_removal_revokes_everything_of_the_member() {
    let mut w = World::business();
    let (account, alice, bob) = (w.account, w.alice, w.bob);
    let waiting = w.f.pending_device(account, bob, at(NOW + 3_600));
    let mut now_out: Vec<_> = w.devices_of(bob).iter().map(|row| row.device).collect();
    assert!(now_out.contains(&waiting) && now_out.len() == 3);
    now_out.sort();
    let out_before = w.f.add_device(account, bob, DeviceState::Revoked);
    let of_alice = w.devices_of(alice);
    let of_bob = w.f.reg.member(&account, &bob).unwrap();

    let applied = goes(&mut w, account, bob);
    assert_eq!(reply(&applied), 3);
    for row in w.devices_of(bob) {
        assert_eq!(row.state, DeviceState::Revoked);
    }
    let why = |w: &World, subject| {
        let row = w.f.reg.revocation(&subject).unwrap();
        row.map(|row| (row.reason, row.at))
    };
    let today = Some((RevokeReason::MemberRemoved, day(NOW)));
    assert_eq!(why(&w, RevocationSubject::Member(account, bob)), today);
    for device in &now_out {
        assert_eq!(why(&w, RevocationSubject::Device(*device)), today);
    }
    let before = RevocationSubject::Device(out_before);
    assert_eq!(why(&w, before), None, "its first reason stays as it was");
    assert_eq!(w.f.reg.member(&account, &bob).unwrap(), of_bob);
    assert_eq!(w.devices_of(alice), of_alice);

    let of_a_device = |device| {
        (
            EventKind::Revoked,
            EventSubject::Device(device),
            Audience::Device(device),
        )
    };
    let mut expected: Vec<_> = now_out.iter().copied().map(of_a_device).collect();
    expected.push((
        EventKind::Revoked,
        EventSubject::Member(bob),
        Audience::AccountAdmins,
    ));
    let events = applied.events.iter();
    let events: Vec<_> = events
        .map(|event| (event.kind, event.subject.clone(), event.audience))
        .collect();
    assert_eq!(events, expected);
    let links = Effect::RevokeLinksOfMember {
        account,
        member: bob,
    };
    assert_eq!(applied.effects, [links]);
    let lines = applied.changes.iter().filter_map(|change| match change {
        Change::AppendLog(line) => Some((line.action, line.detail.as_str())),
        _ => None,
    });
    let lines: Vec<_> = lines.collect();
    assert_eq!(lines, [(LogAction::MemberRemove, "member_removed")]);

    let again = goes(&mut w, account, bob);
    assert_eq!(reply(&again), 0);
    assert_no_effect(&again);
    let asked = w.begin(bob, &new_device(150));
    assert_eq!(refusal(&asked), DeviceRefusal::CredentialsRevoked);
}

/// An app has no device, and its links go all the same.
#[test]
fn s9c_14_a_member_without_devices_is_revoked_by_its_row() {
    let mut w = World::business();
    let account = w.account;
    let app =
        w.f.add_member(account, AccountRole::Member, MemberState::Active);
    let applied = goes(&mut w, account, app);
    assert_eq!(reply(&applied), 0);
    let row = RevocationSubject::Member(account, app);
    assert!(w.f.reg.revocation(&row).unwrap().is_some());
    assert_eq!((applied.effects.len(), applied.events.len()), (1, 1));
}

#[test]
fn nobody_goes_who_is_not_there() {
    let mut w = World::business();
    let (account, bob) = (w.account, w.bob);
    let nobody = goes(&mut w, account, MemberId::from_bytes([0x57; 16]));
    assert_eq!(refusal(&nobody), DeviceRefusal::NoSuchMember);
    let elsewhere = goes(&mut w, AccountId::from_bytes([0x58; 16]), bob);
    assert_eq!(refusal(&elsewhere), DeviceRefusal::NoSuchAccount);
}

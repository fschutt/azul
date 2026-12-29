//! S9C-10 (a lockdown revokes every other device of the member), S9C-11 (who may not lock down) and
//! S9C-12 (a lockdown touches only its member): "Lock down from this device" (planning/architecture.md
//! section 2.5 verb `account_lockdown`, section 5.3, section 5.13; the old `device_lockdown`).

use std::collections::BTreeSet;

use azlin_regbase::{AccountId, AccountKind, AccountRole, DeviceId, MemberId};

use crate::devices::{apply_device, DeviceCmd, DeviceRefusal, DeviceReply};
use crate::digest::account_digest;
use crate::events::{Audience, Effect, EventKind, EventSubject};
use crate::family::{self, Match};
use crate::rows::{DeviceState, LogAction, LogActor, MemberState, RevocationSubject, RevokeReason};
use crate::store::{Change, PageLimit, RegistryRead, RegistryStore};
use crate::testkit::{Fixture, SeededRng, TestToken};

use super::support::*;

/// The command of a lockdown by `caller` for `member` with the token of `byte`.
fn lockdown(w: &World, member: MemberId, caller: DeviceId, byte: u8) -> DeviceCmd {
    DeviceCmd::Lockdown {
        account: w.account,
        member,
        caller,
        new_hash: TestToken::from_bytes([byte; 32]).hash,
    }
}

/// S9C-10 `lockdown_revokes_every_other_device_of_the_member` [M] (old `device_lockdown`): from an
/// active device every other device of the member (active and pending) is revoked with its families
/// (reason `Lockdown`), one revocation row each, `revoked` events to the admins, the member's devices
/// and each revoked device, the links of the member once, one log line `lockdown`; the asking device
/// stays active and its family is rotated (new hash, generation + 1, same family id); other members
/// and other accounts are untouched.
#[test]
fn s9c_10_lockdown_revokes_every_other_device_of_the_member() {
    let mut w = World::business();
    let (account, alice, bob) = (w.account, w.alice, w.bob);
    let bobs = w.devices_of(bob);
    let (asker, other_active) = (bobs[0].device, bobs[1].device);
    let pending = w.f.pending_device(account, bob, at(NOW + 3_600));
    let revoked_before = w.f.add_device(account, bob, DeviceState::Revoked);
    let (asker_family, asker_token) = w.f.add_family(asker).unwrap();
    let (other_family, _) = w.f.add_family(other_active).unwrap();
    let (pending_family, _) = w.f.add_family(pending).unwrap();
    let alices = w.active_device(alice);
    let (alice_family, _) = w.f.add_family(alices).unwrap();
    // a device of another account with a family
    let other_account = AccountId::from_bytes([0x61; 16]);
    let other_member = MemberId::from_bytes([0x62; 16]);
    let other_device = DeviceId::from_bytes([0x63; 16]);
    let seeded = [
        Change::PutAccount(w.f.account_row(other_account, AccountKind::Personal)),
        Change::PutMember(w.f.member_row(
            other_account,
            other_member,
            AccountRole::Owner,
            MemberState::Active,
        )),
        Change::PutDevice(w.f.device_row(
            other_account,
            other_member,
            other_device,
            DeviceState::Active,
        )),
    ];
    w.f.reg.seed(&seeded);
    let (_, _) = w.f.add_family(other_device).unwrap();
    let alice_rows = w.devices_of(alice);
    let other_digest = account_digest(&w.f.reg, &other_account).unwrap();

    let applied = w.run(NOW, lockdown(&w, bob, asker, 77));
    assert_eq!(reply(&applied), DeviceReply::LockedDown { revoked: 2 });
    let new_hash = TestToken::from_bytes([77; 32]).hash;

    // the other devices of bob: the active and the pending one are revoked
    for d in [other_active, pending] {
        assert_eq!(w.device(d).state, DeviceState::Revoked);
        let row =
            w.f.reg
                .revocation(&RevocationSubject::Device(d))
                .unwrap()
                .unwrap();
        assert_eq!(row.reason, RevokeReason::Lockdown);
        assert_eq!(row.at, day(NOW));
        assert_eq!(row.prune_after, None);
    }
    for f in [other_family, pending_family] {
        let family = w.f.reg.family(&f).unwrap().unwrap();
        assert_eq!(family.revoked_at, Some(day(NOW)));
        assert_eq!(family.reason, Some(RevokeReason::Lockdown));
    }
    // the one that was revoked before keeps its row and gets no second revocation
    assert_eq!(w.device(revoked_before).state, DeviceState::Revoked);
    assert!(w
        .f
        .reg
        .revocation(&RevocationSubject::Device(revoked_before))
        .unwrap()
        .is_none());
    // the asker stays active, its family rotated under the same id
    assert_eq!(w.device(asker).state, DeviceState::Active);
    let rotated = w.f.reg.family(&asker_family).unwrap().unwrap();
    assert_eq!(rotated.revoked_at, None);
    assert_eq!(rotated.current, new_hash);
    assert_eq!(rotated.generation.get(), 1);
    assert_eq!(rotated.used.as_slice(), &[asker_token.hash]);
    assert!(!rotated.current_used);
    assert_eq!(rotated.device, asker);
    // another member and another account are not touched
    assert_eq!(w.devices_of(alice), alice_rows);
    assert_eq!(
        w.f.reg.family(&alice_family).unwrap().unwrap().revoked_at,
        None
    );
    assert_eq!(
        account_digest(&w.f.reg, &other_account).unwrap(),
        other_digest
    );
    // the writes: one revocation row per revoked device, one log line, nothing else but rows of bob
    let revocations = applied
        .changes
        .iter()
        .filter(|c| matches!(c, Change::PutRevocation(_)))
        .count();
    assert_eq!(revocations, 2);
    let lines: Vec<_> = applied
        .changes
        .iter()
        .filter_map(|c| match c {
            Change::AppendLog(line) => Some(line),
            _ => None,
        })
        .collect();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].action, LogAction::Lockdown);
    assert_eq!(lines[0].by, Some(LogActor::Device(asker)));
    assert_eq!(lines[0].detail.as_str(), "lockdown");
    assert_eq!(lines[0].at, day(NOW));
    // the effect, once
    assert_eq!(
        applied.effects,
        vec![Effect::RevokeLinksOfMember {
            account,
            member: bob
        }]
    );
    // the events: for each revoked device (in id order) one to the admins and the member's devices
    // and one to the device itself
    let mut revoked_now = [other_active, pending];
    revoked_now.sort();
    let mut expected = Vec::new();
    for d in revoked_now {
        for audience in [Audience::AdminsAndMemberDevices(bob), Audience::Device(d)] {
            expected.push((EventKind::Revoked, EventSubject::Device(d), audience));
        }
    }
    let got: Vec<_> = applied
        .events
        .iter()
        .map(|e| (e.kind, e.subject.clone(), e.audience))
        .collect();
    assert_eq!(got, expected);
    assert!(applied
        .events
        .iter()
        .all(|e| e.account == account && e.index.get() == w.index));
}

/// S9C-10 (continued): a lockdown from a device whose member has pending enrollments by recovery
/// revokes them too (the loss of the old F12 "a pending recovery survives a thief's lockdown",
/// answered for the wave by X-D-09): none of the person's other devices survives.
#[test]
fn s9c_10_a_lockdown_cuts_pending_recoveries_too() {
    let mut w = World::business();
    let (account, alice) = (w.account, w.alice);
    let asker = w.active_device(alice);
    let r = new_device(5);
    w.begin(alice, &r);
    w.run(
        NOW,
        DeviceCmd::EnrollApprove(w.recovery_facts(alice, &r, None)),
    );
    assert_eq!(w.device(r.id).state, DeviceState::Pending);
    let applied = w.run(NOW + 60, lockdown(&w, alice, asker, 78));
    assert_eq!(reply(&applied), DeviceReply::LockedDown { revoked: 1 });
    assert_eq!(w.device(r.id).state, DeviceState::Revoked);
    // its hold ends: nothing to activate, and no wrap is ever released
    let swept = w.sweep(NOW + HOLD, 50);
    assert_eq!(swept.reply.activated, 0);
    assert_eq!(
        crate::devices::wraps_releasable(&w.f.reg, &r.id).unwrap(),
        crate::devices::Releasable::Never
    );
    // a device of the member that is in no list: the account has not changed otherwise
    assert_eq!(w.device(asker).state, DeviceState::Active);
    assert_eq!(
        w.f.reg.member(&account, &alice).unwrap().unwrap().state,
        MemberState::Active
    );
}

/// S9C-11 `lockdown_is_refused_from_a_device_that_may_not`: from a pending, revoked or foreign
/// device, or one whose member is not active, `not_active` with no change ("the pending device's
/// token locks nothing down: that would hand it the drive at once"); an unknown device or member is
/// `not_found`; a repeated lockdown with nothing left to revoke changes nothing, the asker's family
/// included.
#[test]
fn s9c_11_lockdown_is_refused_from_a_device_that_may_not() {
    let mut w = World::business();
    let (account, alice, bob) = (w.account, w.alice, w.bob);
    let bobs = w.devices_of(bob);
    let asker = bobs[0].device;
    let pending = w.f.pending_device(account, bob, at(NOW + 3_600));
    let revoked = w.f.add_device(account, bob, DeviceState::Revoked);
    let alices = w.active_device(alice);
    let other_account = AccountId::from_bytes([0x71; 16]);
    let other_member = MemberId::from_bytes([0x72; 16]);
    let foreign = DeviceId::from_bytes([0x73; 16]);
    let row =
        w.f.device_row(other_account, other_member, foreign, DeviceState::Active);
    w.f.reg.seed(&[Change::PutDevice(row)]);
    let before = w.f.reg.clone();
    let cases = [
        ("a pending device", bob, pending),
        ("a revoked device", bob, revoked),
        ("a device of another member", bob, alices),
        ("a device of another account", bob, foreign),
    ];
    for (what, member, caller) in cases {
        let applied = w.run(NOW, lockdown(&w, member, caller, 79));
        assert_eq!(refusal(&applied), DeviceRefusal::NotActive, "{what}");
    }
    // an unknown device
    let applied = w.run(NOW, lockdown(&w, bob, DeviceId::from_bytes([0x74; 16]), 79));
    assert_eq!(refusal(&applied), DeviceRefusal::NoSuchDevice);
    // a member that is not active
    w.edit_member(bob, |row| row.state = MemberState::Suspended);
    let applied = w.run(NOW, lockdown(&w, bob, asker, 79));
    assert_eq!(refusal(&applied), DeviceRefusal::NotActive);
    w.edit_member(bob, |row| row.state = MemberState::Active);
    // a device of a member that has no row
    let ghost = MemberId::from_bytes([0x75; 16]);
    let ghost_device = w.f.add_device(account, ghost, DeviceState::Active);
    let applied = w.run(NOW, lockdown(&w, ghost, ghost_device, 79));
    assert_eq!(refusal(&applied), DeviceRefusal::NoSuchMember);
    // nothing of all that changed a row (the member edit and the seeded ghost aside)
    for row in before.devices_page(&account, None, PageLimit::MAX).unwrap() {
        assert_eq!(w.device(row.device), row);
    }
    assert_eq!(w.device(asker).state, DeviceState::Active);
    assert_eq!(w.device(pending).state, DeviceState::Pending);
}

/// S9C-11 (continued): a lockdown that has nothing left to revoke changes nothing at all: not a row,
/// not the asker's family, no log line, no effect. A member with one device locks nothing down.
#[test]
fn s9c_11_a_repeated_lockdown_changes_nothing() {
    let mut w = World::business();
    let (alice, bob) = (w.alice, w.bob);
    let bobs = w.devices_of(bob);
    let asker = bobs[0].device;
    let (family, _token) = w.f.add_family(asker).unwrap();
    let first = w.run(NOW, lockdown(&w, bob, asker, 80));
    assert_eq!(reply(&first), DeviceReply::LockedDown { revoked: 1 });
    let rotated = w.f.reg.family(&family).unwrap().unwrap();
    assert_eq!(rotated.generation.get(), 1);
    // again, even with another token: nothing is left to revoke
    let second = w.run(NOW + 60, lockdown(&w, bob, asker, 81));
    assert_eq!(reply(&second), DeviceReply::LockedDown { revoked: 0 });
    assert_no_effect(&second);
    assert_eq!(w.f.reg.family(&family).unwrap().unwrap(), rotated);
    // a member with one device
    let alices = w.active_device(alice);
    let (alice_family, _) = w.f.add_family(alices).unwrap();
    let before = w.f.reg.family(&alice_family).unwrap().unwrap();
    let lone = w.run(NOW, lockdown(&w, alice, alices, 82));
    assert_eq!(reply(&lone), DeviceReply::LockedDown { revoked: 0 });
    assert_no_effect(&lone);
    assert_eq!(w.f.reg.family(&alice_family).unwrap().unwrap(), before);
    assert_eq!(w.device(alices).state, DeviceState::Active);
}

/// S9C-10 (continued): the asker has no live family (it holds a credential of a family that was
/// revoked meanwhile): the lockdown still cuts the other devices and rotates nothing; the asker's
/// two live families are a broken invariant.
#[test]
fn s9c_10_the_asker_may_have_no_family_and_never_two() {
    let mut w = World::business();
    let bob = w.bob;
    let bobs = w.devices_of(bob);
    let asker = bobs[0].device;
    let applied = w.run(NOW, lockdown(&w, bob, asker, 83));
    assert_eq!(reply(&applied), DeviceReply::LockedDown { revoked: 1 });
    assert!(applied
        .changes
        .iter()
        .all(|c| !matches!(c, Change::PutFamily(_))));
    // two live families of the asker
    let mut w = World::business();
    let bob2 = w.bob;
    let asker2 = w.devices_of(bob2)[0].device;
    w.f.add_family(asker2).unwrap();
    w.f.add_family(asker2).unwrap();
    let cmd = lockdown(&w, bob2, asker2, 84);
    let ctx = w.f.ctx(w.index + 1, NOW);
    assert!(matches!(
        apply_device(&w.f.reg, &ctx, &cmd),
        Err(crate::error::ApplyError::Invariant(_))
    ));
}

/// S9C-12 `property_a_lockdown_touches_only_its_member` (seeded, 500 registries): on random business
/// registries a lockdown by a random active device writes only rows of its member in its account, the
/// revocation rows of their devices and one log line; it leaves every other row as it was; and it
/// cuts every other device of the member with its families.
#[test]
fn s9c_12_property_a_lockdown_touches_only_its_member() {
    let mut revoked_total = 0usize;
    for seed in 0..500u64 {
        let mut rng = SeededRng::new(seed + 1);
        let admins = 1 + rng.below(2) as u8;
        let members = 2 + rng.below(4) as u8;
        let mut f = Fixture::business(admins, members);
        let account = f.account;
        let mut everyone: Vec<MemberId> = vec![f.owner];
        everyone.extend(f.admins.iter().copied());
        everyone.extend(f.members.iter().copied());
        for _ in 0..(2 + rng.below(8)) {
            let member = everyone[rng.below(everyone.len() as u64) as usize];
            let state = match rng.below(3) {
                0 => DeviceState::Active,
                1 => DeviceState::Pending,
                _ => DeviceState::Revoked,
            };
            let device = if state == DeviceState::Pending {
                f.pending_device(account, member, at(NOW + 1_000 + rng.below(10_000)))
            } else {
                f.add_device(account, member, state)
            };
            if state != DeviceState::Revoked && rng.below(2) == 0 {
                f.add_family(device).unwrap();
            }
        }
        // every active device with a live family has one, some have none
        let actives: Vec<_> = f
            .reg
            .devices_page(&account, None, PageLimit::MAX)
            .unwrap()
            .into_iter()
            .filter(|row| row.state == DeviceState::Active)
            .collect();
        for row in &actives {
            if rng.below(2) == 0 && f.reg.families_of_device(&row.device).unwrap().is_empty() {
                f.add_family(row.device).unwrap();
            }
        }
        // another account that must never be touched
        let other = AccountId::from_bytes([0x91; 16]);
        let other_member = MemberId::from_bytes([0x92; 16]);
        let other_device = DeviceId::from_bytes([0x93; 16]);
        let rows = [
            Change::PutAccount(f.account_row(other, AccountKind::Personal)),
            Change::PutMember(f.member_row(
                other,
                other_member,
                AccountRole::Owner,
                MemberState::Active,
            )),
            Change::PutDevice(f.device_row(other, other_member, other_device, DeviceState::Active)),
        ];
        f.reg.seed(&rows);
        f.add_family(other_device).unwrap();

        let asker = actives[rng.below(actives.len() as u64) as usize].clone();
        let member = asker.member;
        let before = f.reg.clone();
        let token = TestToken::from_bytes(rng.bytes::<32>());
        let ctx = f.ctx(7, NOW);
        let cmd = DeviceCmd::Lockdown {
            account,
            member,
            caller: asker.device,
            new_hash: token.hash,
        };
        let applied = apply_device(&before, &ctx, &cmd).unwrap();
        let member_devices: BTreeSet<DeviceId> = before
            .devices_of_member(&account, &member)
            .unwrap()
            .into_iter()
            .map(|row| row.device)
            .collect();
        let mut log_lines = 0usize;
        for change in &applied.changes {
            match change {
                Change::PutDevice(row) => {
                    assert!(
                        row.account == account && row.member == member,
                        "seed {seed}"
                    )
                }
                Change::PutFamily(row) => {
                    assert!(
                        row.account == account && row.member == member,
                        "seed {seed}"
                    )
                }
                Change::PutRevocation(row) => match row.subject {
                    RevocationSubject::Device(d) => {
                        assert!(member_devices.contains(&d), "seed {seed}")
                    }
                    other => panic!("seed {seed}: a lockdown wrote the revocation {other:?}"),
                },
                Change::AppendLog(line) => {
                    assert_eq!(line.account, account, "seed {seed}");
                    log_lines += 1;
                }
                other => panic!("seed {seed}: a lockdown wrote {other:?}"),
            }
        }
        assert!(log_lines <= 1, "seed {seed}: at most one log line");
        let mut after = before.clone();
        after.commit(&applied.changes).unwrap();
        // every row of another member or another account is as it was
        for row in before.devices_page(&account, None, PageLimit::MAX).unwrap() {
            if row.member != member {
                assert_eq!(
                    after.device(&row.device).unwrap().unwrap(),
                    row,
                    "seed {seed}"
                );
            }
        }
        for row in before
            .families_page(&account, None, PageLimit::MAX)
            .unwrap()
        {
            if row.member != member {
                assert_eq!(
                    after.family(&row.family).unwrap().unwrap(),
                    row,
                    "seed {seed}"
                );
            }
        }
        assert_eq!(
            before.members_page(&account, None, PageLimit::MAX).unwrap(),
            after.members_page(&account, None, PageLimit::MAX).unwrap(),
            "seed {seed}: members"
        );
        assert_eq!(
            before.account(&account).unwrap(),
            after.account(&account).unwrap()
        );
        assert_eq!(
            account_digest(&before, &other).unwrap(),
            account_digest(&after, &other).unwrap(),
            "seed {seed}: the other account"
        );
        // the member's other devices are all revoked, with all their families, and the asker stays
        for row in after.devices_of_member(&account, &member).unwrap() {
            if row.device == asker.device {
                assert_eq!(row.state, DeviceState::Active, "seed {seed}");
            } else {
                assert_eq!(row.state, DeviceState::Revoked, "seed {seed}");
                for family in after.families_of_device(&row.device).unwrap() {
                    assert!(family.revoked_at.is_some(), "seed {seed}");
                }
            }
        }
        if let DeviceReply::LockedDown { revoked } = reply(&applied) {
            revoked_total += usize::from(revoked);
        }
    }
    assert!(
        revoked_total > 100,
        "the registries gave a lockdown work to do ({revoked_total} devices revoked)"
    );
}

/// S9C-10 (continued), DRIFT X-DELTA-W1S9C-6: after a lockdown the asker's old token is the newest
/// rotated-away hash of a family whose current token was never presented, so `family::classify` reads it as a
/// LOST ANSWER and a rotation with it succeeds once; the legitimate device's new token is then a reuse. Once the
/// new token was presented the old one is `Previous` and rotates nothing. The test pins the rotation under the
/// same family id that the brief asks for (a stolen token of the asker is cut from the moment its new token is
/// used, not before): a change of the design (a new family, a marked token) turns it red on purpose.
#[test]
fn s9c_10_the_old_token_of_the_asker_rotates_once_more_until_the_new_one_is_used() {
    let mut w = World::business();
    let bob = w.bob;
    let bobs = w.devices_of(bob);
    let asker = bobs[0].device;
    let (family_id, old) = w.f.add_family(asker).unwrap();
    let applied = w.run(NOW, lockdown(&w, bob, asker, 90));
    assert_eq!(reply(&applied), DeviceReply::LockedDown { revoked: 1 });
    let new = TestToken::from_bytes([90; 32]);
    let row = w.f.reg.family(&family_id).unwrap().unwrap();
    assert_eq!(row.current, new.hash);
    // the old token is the newest of the used hashes and the new one was never presented: a lost answer
    assert_eq!(family::classify(&row, &old.hash), Match::LostAnswer);
    assert_eq!(family::classify(&row, &new.hash), Match::Current);
    // a holder of the old token rotates the family once more ...
    let thief = TestToken::from_bytes([91; 32]);
    let taken = family::rotate(&row, Match::LostAnswer, thief.hash, day(NOW)).unwrap();
    assert_eq!(taken.current, thief.hash);
    // ... and the legitimate device's new token is then a reuse (the family is revoked by the caller)
    assert_eq!(family::classify(&taken, &new.hash), Match::Reused);
    // once the new token was presented the old one is a refresh in flight: it rotates nothing
    let used = family::mark_used(&row, day(NOW));
    assert_eq!(family::classify(&used, &old.hash), Match::Previous);
    assert!(family::rotate(&used, Match::Previous, thief.hash, day(NOW)).is_err());
}

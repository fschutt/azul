//! S9C-13 (device removal), S9C-14 (member removal), S9C-15 (a credential nonce), S9C-16 (wipe) and
//! S9C-17 (push and p2p ids): planning/architecture.md section 5.9 `device_remove`, section 5.3
//! `reg_revocation`, `wipe_requested_at`, `push_sealed`, `p2p_id`, section 5.13 events `revoked` and
//! `wipe_requested`.

use azlin_keys::ChainSeq;
use azlin_regbase::{
    AccountId, AccountRole, CredentialNonce, DeviceId, MemberId, SealedBlob, SmallText,
    SEALED_BLOB_MAX,
};

use crate::devices::{
    sweep_revocations, DeviceCmd, DeviceRefusal, DeviceRemoveFacts, DeviceReply, RevokedBy, WipeBy,
};
use crate::events::{Audience, Effect, EventKind, EventSubject, LogSubject};
use crate::rows::{
    DeviceState, LogAction, LogActor, MemberState, RevocationRow, RevocationSubject, RevokeReason,
};
use crate::store::{Change, PageLimit, RegistryRead};

use super::support::*;

/// The facts of a removal of `device` signed by `signer`.
fn removal(w: &World, device: DeviceId, signer: DeviceId, quorum_met: bool) -> DeviceRemoveFacts {
    DeviceRemoveFacts {
        account: w.account,
        device,
        signer,
        quorum_met,
        entry_seq: ChainSeq::new(60),
        entry_hash: [0x44; 32],
    }
}

/// S9C-13 `device_removal` [M] (old `removing_one_member_revokes_its_families_and_credentials_...`): a
/// removal by another active device of the member revokes the device with its families (reason
/// `DeviceRemoved`), writes its revocation row, a log line, `log_appended` to the admins and the
/// member's devices, and `revoked` to them and to the removed device itself.
#[test]
fn s9c_13_device_removal() {
    let mut w = World::business();
    let bob = w.bob;
    let bobs = w.devices_of(bob);
    let (b1, b2) = (bobs[0].device, bobs[1].device);
    let (family, _token) = w.f.add_family(b2).unwrap();
    let applied = w.run(NOW, DeviceCmd::Remove(removal(&w, b2, b1, false)));
    assert_eq!(reply(&applied), DeviceReply::Revoked { devices: 1 });
    let row = w.device(b2);
    assert_eq!(row.state, DeviceState::Revoked);
    assert_eq!(
        row.removed_seq,
        Some(60),
        "the position of the device_remove entry"
    );
    assert_eq!(w.device(b1).state, DeviceState::Active);
    let revocation =
        w.f.reg
            .revocation(&RevocationSubject::Device(b2))
            .unwrap()
            .unwrap();
    assert_eq!(
        revocation,
        RevocationRow {
            subject: RevocationSubject::Device(b2),
            at: day(NOW),
            reason: RevokeReason::DeviceRemoved,
            prune_after: None,
        }
    );
    let fam = w.f.reg.family(&family).unwrap().unwrap();
    assert_eq!(fam.revoked_at, Some(day(NOW)));
    assert_eq!(fam.reason, Some(RevokeReason::DeviceRemoved));
    let got: Vec<_> = applied
        .events
        .iter()
        .map(|e| (e.kind, e.subject.clone(), e.audience))
        .collect();
    assert_eq!(
        got,
        vec![
            (
                EventKind::LogAppended,
                EventSubject::TeamLog {
                    seq: ChainSeq::new(60),
                    op: SmallText::new("device_remove").unwrap(),
                    subject: LogSubject::Device(b2),
                },
                Audience::AdminsAndMemberDevices(bob),
            ),
            (
                EventKind::Revoked,
                EventSubject::Device(b2),
                Audience::AdminsAndMemberDevices(bob),
            ),
            (
                EventKind::Revoked,
                EventSubject::Device(b2),
                Audience::Device(b2),
            ),
        ]
    );
    assert!(applied.effects.is_empty());
    let lines: Vec<_> = applied
        .changes
        .iter()
        .filter_map(|c| match c {
            Change::AppendLog(line) => Some(line),
            _ => None,
        })
        .collect();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].action, LogAction::DeviceRemove);
    assert_eq!(lines[0].by, Some(LogActor::Device(b1)));
    assert_eq!(lines[0].detail.as_str(), "device_removed");
    assert_eq!(
        crate::devices::wraps_releasable(&w.f.reg, &b2).unwrap(),
        crate::devices::Releasable::Never
    );
}

/// S9C-13 (continued): who may remove: an active device of the same member, the device itself, or
/// anybody when the entry carries the quorum; a device of another member without the quorum, a
/// pending or revoked device of the member and an unknown signer may not.
#[test]
fn s9c_13_who_may_remove_a_device() {
    let mut w = World::business();
    let (account, alice, bob) = (w.account, w.alice, w.bob);
    let bobs = w.devices_of(bob);
    let (b1, b2) = (bobs[0].device, bobs[1].device);
    let alices = w.active_device(alice);
    let pending = w.f.pending_device(account, bob, at(NOW + 3_600));
    let revoked = w.f.add_device(account, bob, DeviceState::Revoked);
    let ghost = DeviceId::from_bytes([0x55; 16]);
    // without the quorum
    let cases = [
        (
            "another member's device",
            alices,
            DeviceRefusal::QuorumNotMet,
        ),
        (
            "a pending device of the member",
            pending,
            DeviceRefusal::NotYourDevice,
        ),
        (
            "a revoked device of the member",
            revoked,
            DeviceRefusal::NotYourDevice,
        ),
        ("an unknown signer", ghost, DeviceRefusal::QuorumNotMet),
    ];
    for (what, signer, expected) in cases {
        let applied = w.run(NOW, DeviceCmd::Remove(removal(&w, b2, signer, false)));
        assert_eq!(refusal(&applied), expected, "{what}");
        assert_eq!(w.device(b2).state, DeviceState::Active, "{what}");
    }
    // with the quorum anybody's signature carries it (the team log verified the admins')
    let applied = w.run(NOW, DeviceCmd::Remove(removal(&w, b2, alices, true)));
    assert_eq!(reply(&applied), DeviceReply::Revoked { devices: 1 });
    assert_eq!(w.device(b2).state, DeviceState::Revoked);
    // a device may remove itself
    let applied = w.run(NOW, DeviceCmd::Remove(removal(&w, b1, b1, false)));
    assert_eq!(reply(&applied), DeviceReply::Revoked { devices: 1 });
    assert_eq!(w.device(b1).state, DeviceState::Revoked);
    // a pending device can be removed by an own active device: here none is left, so by quorum
    let applied = w.run(NOW, DeviceCmd::Remove(removal(&w, pending, alices, true)));
    assert_eq!(reply(&applied), DeviceReply::Revoked { devices: 1 });
    // the last device of a member may be removed: the person recovers (7.5)
    let applied = w.run(NOW, DeviceCmd::Remove(removal(&w, alices, alices, false)));
    assert_eq!(reply(&applied), DeviceReply::Revoked { devices: 1 });
    assert_eq!(w.device(alices).state, DeviceState::Revoked);
    // a device that is revoked already: a no-op; an unknown device and one of another account
    let again = w.run(NOW, DeviceCmd::Remove(removal(&w, alices, alices, true)));
    assert_eq!(reply(&again), DeviceReply::Revoked { devices: 0 });
    assert_no_effect(&again);
    let unknown = w.run(NOW, DeviceCmd::Remove(removal(&w, ghost, alices, true)));
    assert_eq!(refusal(&unknown), DeviceRefusal::NoSuchDevice);
    let other_account = DeviceRemoveFacts {
        account: AccountId::from_bytes([0x56; 16]),
        ..removal(&w, b2, b2, true)
    };
    let foreign = w.run(NOW, DeviceCmd::Remove(other_account));
    assert_eq!(refusal(&foreign), DeviceRefusal::NoSuchDevice);
}

/// S9C-14 `member_removal_revokes_everything_of_the_member` (old
/// `removing_one_member_revokes_its_families_...`): every device of the member (any state) and every
/// family of it is revoked, pending enrollments cancelled, the member gets a revocation row, each
/// revoked device and the admins hear of it once, the links of the member are revoked once; other
/// members are untouched; a second call changes nothing; an unknown member is `not_found`.
#[test]
fn s9c_14_member_removal_revokes_everything_of_the_member() {
    let mut w = World::business();
    let (account, alice, bob) = (w.account, w.alice, w.bob);
    let bobs = w.devices_of(bob);
    let (b1, b2) = (bobs[0].device, bobs[1].device);
    let pending = w.f.pending_device(account, bob, at(NOW + 3_600));
    let revoked_before = w.f.add_device(account, bob, DeviceState::Revoked);
    let (f1, _) = w.f.add_family(b1).unwrap();
    let (f2, _) = w.f.add_family(b2).unwrap();
    let (f3, _) = w.f.add_family(pending).unwrap();
    let alices = w.active_device(alice);
    let (alice_family, _) = w.f.add_family(alices).unwrap();
    let alice_rows = w.devices_of(alice);
    let member_row = w.f.reg.member(&account, &bob).unwrap().unwrap();
    let cmd = DeviceCmd::RevokeMember {
        account,
        member: bob,
        reason: RevokeReason::MemberRemoved,
    };
    let applied = w.run(NOW, cmd.clone());
    assert_eq!(reply(&applied), DeviceReply::Revoked { devices: 3 });
    for d in [b1, b2, pending, revoked_before] {
        assert_eq!(w.device(d).state, DeviceState::Revoked);
    }
    for f in [f1, f2, f3] {
        let fam = w.f.reg.family(&f).unwrap().unwrap();
        assert_eq!(fam.revoked_at, Some(day(NOW)));
        assert_eq!(fam.reason, Some(RevokeReason::MemberRemoved));
    }
    let member =
        w.f.reg
            .revocation(&RevocationSubject::Member(account, bob))
            .unwrap()
            .unwrap();
    assert_eq!(member.reason, RevokeReason::MemberRemoved);
    assert_eq!(member.at, day(NOW));
    for d in [b1, b2, pending] {
        let row =
            w.f.reg
                .revocation(&RevocationSubject::Device(d))
                .unwrap()
                .unwrap();
        assert_eq!(row.reason, RevokeReason::MemberRemoved);
    }
    assert!(
        w.f.reg
            .revocation(&RevocationSubject::Device(revoked_before))
            .unwrap()
            .is_none(),
        "a device that was revoked before keeps its row and gets no second revocation"
    );
    // the member's own row is the team log's, not this module's
    assert_eq!(w.f.reg.member(&account, &bob).unwrap().unwrap(), member_row);
    // the events: once per revoked device (in id order) to the device, and one to the admins
    let mut revoked_now = [b1, b2, pending];
    revoked_now.sort();
    let mut expected: Vec<_> = revoked_now
        .iter()
        .map(|d| {
            (
                EventKind::Revoked,
                EventSubject::Device(*d),
                Audience::Device(*d),
            )
        })
        .collect();
    expected.push((
        EventKind::Revoked,
        EventSubject::Member(bob),
        Audience::AccountAdmins,
    ));
    let got: Vec<_> = applied
        .events
        .iter()
        .map(|e| (e.kind, e.subject.clone(), e.audience))
        .collect();
    assert_eq!(got, expected);
    assert_eq!(
        applied.effects,
        vec![Effect::RevokeLinksOfMember {
            account,
            member: bob
        }]
    );
    let lines: Vec<_> = applied
        .changes
        .iter()
        .filter_map(|c| match c {
            Change::AppendLog(line) => Some(line),
            _ => None,
        })
        .collect();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].action, LogAction::MemberRemove);
    assert_eq!(lines[0].detail.as_str(), "member_removed");
    // other members are untouched
    assert_eq!(w.devices_of(alice), alice_rows);
    assert_eq!(
        w.f.reg.family(&alice_family).unwrap().unwrap().revoked_at,
        None
    );
    // a second call changes nothing
    let second = w.run(NOW + 60, cmd);
    assert_eq!(reply(&second), DeviceReply::Revoked { devices: 0 });
    assert_no_effect(&second);
    // an unknown member and an unknown account
    let unknown = w.run(
        NOW,
        DeviceCmd::RevokeMember {
            account,
            member: MemberId::from_bytes([0x57; 16]),
            reason: RevokeReason::MemberRemoved,
        },
    );
    assert_eq!(refusal(&unknown), DeviceRefusal::NoSuchMember);
    let unknown = w.run(
        NOW,
        DeviceCmd::RevokeMember {
            account: AccountId::from_bytes([0x58; 16]),
            member: bob,
            reason: RevokeReason::MemberRemoved,
        },
    );
    assert_eq!(refusal(&unknown), DeviceRefusal::NoSuchAccount);
    // and the member cannot enroll a new device any more, whatever its row says
    assert_eq!(
        refusal(&w.begin(bob, &new_device(150))),
        DeviceRefusal::CredentialsRevoked
    );
}

/// S9C-14 (continued): a member who has no device at all (an app principal, a member who never
/// enrolled) is revoked by its row and its links; the reason of an operator revocation is kept.
#[test]
fn s9c_14_a_member_without_devices_is_revoked_by_its_row() {
    let mut w = World::business();
    let account = w.account;
    let lonely =
        w.f.add_member(account, AccountRole::Member, MemberState::Active);
    let applied = w.run(
        NOW,
        DeviceCmd::RevokeMember {
            account,
            member: lonely,
            reason: RevokeReason::Operator,
        },
    );
    assert_eq!(reply(&applied), DeviceReply::Revoked { devices: 0 });
    let row =
        w.f.reg
            .revocation(&RevocationSubject::Member(account, lonely))
            .unwrap()
            .unwrap();
    assert_eq!(row.reason, RevokeReason::Operator);
    assert_eq!(applied.effects.len(), 1);
    assert_eq!(applied.events.len(), 1, "the admins hear of the member");
}

/// S9C-15 `a_credential_nonce_can_be_revoked_and_is_forgotten`: the row's `prune_after` is the day
/// after the credential expires; applying it twice changes nothing; `sweep_revocations` removes a
/// row only when its `prune_after` has come, oldest first, at most `limit`, and keeps every row that
/// names no day.
#[test]
fn s9c_15_a_credential_nonce_can_be_revoked_and_is_forgotten() {
    let mut w = World::business();
    let account = w.account;
    let nonce = CredentialNonce::from_bytes([5; 16]);
    let cmd = |nonce: CredentialNonce, expires: u64, by: RevokedBy| DeviceCmd::RevokeCredential {
        account,
        nonce,
        expires: at(expires),
        by,
    };
    // expires on the day of NOW: forgotten from the next day on
    let applied = w.run(NOW, cmd(nonce, NOW + 12 * 3_600, RevokedBy::Operator));
    assert_eq!(reply(&applied), DeviceReply::None);
    assert_eq!(
        applied.changes,
        vec![Change::PutRevocation(RevocationRow {
            subject: RevocationSubject::CredentialNonce(nonce),
            at: day(NOW),
            reason: RevokeReason::Operator,
            prune_after: Some(day(NOW + DAY)),
        })]
    );
    assert!(applied.events.is_empty() && applied.effects.is_empty());
    // the same revocation again changes nothing
    let again = w.run(NOW + 60, cmd(nonce, NOW + 12 * 3_600, RevokedBy::Operator));
    assert_eq!(reply(&again), DeviceReply::None);
    assert_no_effect(&again);
    // one that expires on the next day: forgotten two days after NOW
    let late = CredentialNonce::from_bytes([6; 16]);
    let applied = w.run(NOW, cmd(late, NOW + 20 * 3_600, RevokedBy::Operator));
    assert_eq!(
        applied.changes,
        vec![Change::PutRevocation(RevocationRow {
            subject: RevocationSubject::CredentialNonce(late),
            at: day(NOW),
            reason: RevokeReason::Operator,
            prune_after: Some(day(NOW + 2 * DAY)),
        })]
    );
    // a revocation of a device is kept for ever
    let kept = w.f.add_device(account, w.alice, DeviceState::Revoked);
    w.f.reg.seed(&[Change::PutRevocation(RevocationRow {
        subject: RevocationSubject::Device(kept),
        at: day(NOW),
        reason: RevokeReason::DeviceRemoved,
        prune_after: None,
    })]);
    let first_day = day(NOW + DAY).start().as_secs();
    let rows = |w: &World| {
        w.f.reg
            .revocations_page(None, PageLimit::MAX)
            .unwrap()
            .len()
    };
    assert_eq!(rows(&w), 3);
    let sweep = |w: &mut World, unix: u64, limit: usize| {
        w.index += 1;
        let ctx = w.f.ctx(w.index, unix);
        let applied = sweep_revocations(&w.f.reg, &ctx, PageLimit::new(limit).unwrap()).unwrap();
        w.f.commit(&applied).unwrap();
        applied
    };
    // the second before the day: nothing
    let early = sweep(&mut w, first_day - 1, 10);
    assert_no_effect(&early);
    assert_eq!(early.reply.pruned, 0);
    assert_eq!(rows(&w), 3);
    // on the day: the first nonce goes, the later one and the device's revocation stay
    let on_day = sweep(&mut w, first_day, 10);
    assert_eq!(on_day.reply.pruned, 1);
    assert_eq!(
        on_day.changes,
        vec![Change::DeleteRevocation(
            RevocationSubject::CredentialNonce(nonce)
        )]
    );
    assert_eq!(rows(&w), 2);
    // two days on: the other goes, the device's revocation stays
    let later = sweep(&mut w, first_day + DAY, 10);
    assert_eq!(later.reply.pruned, 1);
    assert!(!later.reply.more);
    assert_eq!(rows(&w), 1);
    assert!(w
        .f
        .reg
        .revocation(&RevocationSubject::Device(kept))
        .unwrap()
        .is_some());
    // nothing is left to prune, however late
    let none = sweep(&mut w, first_day + 100 * DAY, 10);
    assert_no_effect(&none);
}

/// S9C-15 (continued): the sweep takes the oldest first and at most `limit`; a nonce that expires so
/// late that no day can be added is kept; who may revoke a credential.
#[test]
fn s9c_15_the_sweep_is_ordered_and_bounded_and_who_may_revoke() {
    let mut w = World::business();
    let (account, alice, owner) = (w.account, w.alice, w.owner);
    for i in 0..5u8 {
        // five nonces that expire on five consecutive days
        let nonce = CredentialNonce::from_bytes([10 + i; 16]);
        w.run(
            NOW,
            DeviceCmd::RevokeCredential {
                account,
                nonce,
                expires: at(NOW + u64::from(i) * DAY),
                by: RevokedBy::Operator,
            },
        );
    }
    let far = day(NOW + 10 * DAY).start().as_secs();
    w.index += 1;
    let ctx = w.f.ctx(w.index, far);
    let applied = sweep_revocations(&w.f.reg, &ctx, PageLimit::new(2).unwrap()).unwrap();
    assert_eq!(applied.reply.pruned, 2);
    assert!(applied.reply.more);
    let order: Vec<RevocationSubject> = applied
        .changes
        .iter()
        .map(|c| match c {
            Change::DeleteRevocation(subject) => *subject,
            other => panic!("unexpected change {other:?}"),
        })
        .collect();
    assert_eq!(
        order,
        vec![
            RevocationSubject::CredentialNonce(CredentialNonce::from_bytes([10; 16])),
            RevocationSubject::CredentialNonce(CredentialNonce::from_bytes([11; 16])),
        ],
        "the nonce that expired first goes first"
    );
    // a time too far ahead to add a day to: the row is kept for ever
    let forever = CredentialNonce::from_bytes([30; 16]);
    let applied = w.run(
        NOW,
        DeviceCmd::RevokeCredential {
            account,
            nonce: forever,
            expires: azlin_keys::UnixTime::from_secs(u64::MAX),
            by: RevokedBy::Operator,
        },
    );
    match &applied.changes[0] {
        Change::PutRevocation(row) => assert_eq!(row.prune_after, None),
        other => panic!("unexpected change {other:?}"),
    }
    // who may revoke a credential
    let cases = [
        ("an owner", RevokedBy::Admin(owner), None),
        ("an admin", RevokedBy::Admin(w.admin), None),
        (
            "a plain member",
            RevokedBy::Admin(alice),
            Some(DeviceRefusal::NotYourDevice),
        ),
        (
            "an unknown member",
            RevokedBy::Admin(MemberId::from_bytes([0x59; 16])),
            Some(DeviceRefusal::NotYourDevice),
        ),
        (
            "an active device",
            RevokedBy::Device(w.active_device(alice)),
            None,
        ),
        (
            "a pending device",
            RevokedBy::Device(w.f.pending_device(account, alice, at(NOW + 5))),
            Some(DeviceRefusal::NotActive),
        ),
        (
            "an unknown device",
            RevokedBy::Device(DeviceId::from_bytes([0x5a; 16])),
            Some(DeviceRefusal::NoSuchDevice),
        ),
    ];
    for (i, (who, by, expected)) in cases.into_iter().enumerate() {
        let applied = w.run(
            NOW,
            DeviceCmd::RevokeCredential {
                account,
                nonce: CredentialNonce::from_bytes([40 + i as u8; 16]),
                expires: at(NOW + 3_600),
                by,
            },
        );
        match expected {
            None => assert_eq!(reply(&applied), DeviceReply::None, "{who}"),
            Some(why) => assert_eq!(refusal(&applied), why, "{who}"),
        }
    }
    let unknown = w.run(
        NOW,
        DeviceCmd::RevokeCredential {
            account: AccountId::from_bytes([0x5b; 16]),
            nonce: CredentialNonce::from_bytes([50; 16]),
            expires: at(NOW),
            by: RevokedBy::Operator,
        },
    );
    assert_eq!(refusal(&unknown), DeviceRefusal::NoSuchAccount);
}

/// S9C-16 `wipe_request` (5.3 `wipe_requested_at`, 5.13 `wipe_requested`): an active device of the
/// same member, or an owner or admin of the account in scope, sets `wipe_requested_at` to today once
/// and tells the device; nothing else changes; a second request keeps the first day and tells nobody.
#[test]
fn s9c_16_wipe_request() {
    for who in 0..3u8 {
        let mut w = World::business();
        let (account, bob) = (w.account, w.bob);
        let bobs = w.devices_of(bob);
        let (b1, b2) = (bobs[0].device, bobs[1].device);
        let before = w.device(b2);
        let by = match who {
            0 => WipeBy::OtherDevice(b1),
            1 => WipeBy::Admin {
                member: w.owner,
                in_scope: true,
            },
            _ => WipeBy::Admin {
                member: w.admin,
                in_scope: true,
            },
        };
        let applied = w.run(
            NOW,
            DeviceCmd::WipeRequest {
                account,
                device: b2,
                by,
            },
        );
        assert_eq!(reply(&applied), DeviceReply::None, "requester {who}");
        let after = w.device(b2);
        assert_eq!(after.wipe_requested_at, Some(day(NOW)));
        assert_eq!(
            after,
            crate::rows::DeviceRow {
                wipe_requested_at: Some(day(NOW)),
                ..before
            },
            "no other field changes"
        );
        assert_eq!(applied.changes.len(), 1);
        let got: Vec<_> = applied
            .events
            .iter()
            .map(|e| (e.kind, e.subject.clone(), e.audience))
            .collect();
        assert_eq!(
            got,
            vec![(
                EventKind::WipeRequested,
                EventSubject::Device(b2),
                Audience::Device(b2)
            )]
        );
        // a second request, a day later: the first day stays, nobody is told
        let second = w.run(
            NOW + DAY,
            DeviceCmd::WipeRequest {
                account,
                device: b2,
                by,
            },
        );
        assert_eq!(reply(&second), DeviceReply::None);
        assert_no_effect(&second);
        assert_eq!(w.device(b2).wipe_requested_at, Some(day(NOW)));
    }
}

/// S9C-16 (continued): the device itself, a device of another member, a pending or revoked device, a
/// plain member, helpdesk, a group admin, a guest, an admin out of scope and an unknown member may not
/// ask for a wipe; an unknown device is `no_such_device`; a revoked device can be wiped (it must
/// learn it).
#[test]
fn s9c_16_who_may_not_wipe() {
    let mut w = World::business();
    let (account, alice, bob) = (w.account, w.alice, w.bob);
    let bobs = w.devices_of(bob);
    let (b1, b2) = (bobs[0].device, bobs[1].device);
    let alices = w.active_device(alice);
    let pending = w.f.pending_device(account, bob, at(NOW + 3_600));
    let revoked = w.f.add_device(account, bob, DeviceState::Revoked);
    let helpdesk =
        w.f.add_member(account, AccountRole::Helpdesk, MemberState::Active);
    let group_admin =
        w.f.add_member(account, AccountRole::GroupAdmin, MemberState::Active);
    let guest =
        w.f.add_member(account, AccountRole::Guest, MemberState::Active);
    let cases = [
        ("the device itself", WipeBy::OtherDevice(b2)),
        ("a device of another member", WipeBy::OtherDevice(alices)),
        ("a pending device", WipeBy::OtherDevice(pending)),
        ("a revoked device", WipeBy::OtherDevice(revoked)),
        (
            "an unknown device",
            WipeBy::OtherDevice(DeviceId::from_bytes([0x5c; 16])),
        ),
        (
            "a plain member",
            WipeBy::Admin {
                member: alice,
                in_scope: true,
            },
        ),
        (
            "helpdesk",
            WipeBy::Admin {
                member: helpdesk,
                in_scope: true,
            },
        ),
        (
            "a group admin",
            WipeBy::Admin {
                member: group_admin,
                in_scope: true,
            },
        ),
        (
            "a guest",
            WipeBy::Admin {
                member: guest,
                in_scope: true,
            },
        ),
        (
            "an admin out of scope",
            WipeBy::Admin {
                member: w.owner,
                in_scope: false,
            },
        ),
        (
            "an unknown member",
            WipeBy::Admin {
                member: MemberId::from_bytes([0x5d; 16]),
                in_scope: true,
            },
        ),
    ];
    for (who, by) in cases {
        let applied = w.run(
            NOW,
            DeviceCmd::WipeRequest {
                account,
                device: b2,
                by,
            },
        );
        assert_eq!(refusal(&applied), DeviceRefusal::NotYourDevice, "{who}");
    }
    assert_eq!(w.device(b2).wipe_requested_at, None);
    let unknown = w.run(
        NOW,
        DeviceCmd::WipeRequest {
            account,
            device: DeviceId::from_bytes([0x5e; 16]),
            by: WipeBy::OtherDevice(b1),
        },
    );
    assert_eq!(refusal(&unknown), DeviceRefusal::NoSuchDevice);
    let foreign = w.run(
        NOW,
        DeviceCmd::WipeRequest {
            account: AccountId::from_bytes([0x5f; 16]),
            device: b2,
            by: WipeBy::OtherDevice(b1),
        },
    );
    assert_eq!(refusal(&foreign), DeviceRefusal::NoSuchDevice);
    // a revoked device is told to wipe itself
    let applied = w.run(
        NOW,
        DeviceCmd::WipeRequest {
            account,
            device: revoked,
            by: WipeBy::OtherDevice(b1),
        },
    );
    assert_eq!(reply(&applied), DeviceReply::None);
    assert_eq!(w.device(revoked).wipe_requested_at, Some(day(NOW)));
}

/// S9C-17 `push_and_p2p_are_set_by_the_device_itself`: `caller != device` is `not_your_device`; a
/// pending or revoked device is refused; the last write wins; no other field changes; blobs are
/// bounded.
#[test]
fn s9c_17_push_and_p2p_are_set_by_the_device_itself() {
    let mut w = World::business();
    let (account, alice, bob) = (w.account, w.alice, w.bob);
    let b1 = w.devices_of(bob)[0].device;
    let alices = w.active_device(alice);
    let pending = w.f.pending_device(account, bob, at(NOW + 3_600));
    let revoked = w.f.add_device(account, bob, DeviceState::Revoked);
    let blob = |bytes: &[u8]| SealedBlob::new(bytes.to_vec()).unwrap();
    let push = |device: DeviceId, caller: DeviceId, sealed: SealedBlob| DeviceCmd::PushSet {
        device,
        caller,
        sealed,
    };
    let p2p = |device: DeviceId, caller: DeviceId, id: u8| DeviceCmd::P2pSet {
        device,
        caller,
        id: [id; 32],
    };
    // another device's credential
    assert_eq!(
        refusal(&w.run(NOW, push(b1, alices, blob(&[1])))),
        DeviceRefusal::NotYourDevice
    );
    assert_eq!(
        refusal(&w.run(NOW, p2p(b1, alices, 1))),
        DeviceRefusal::NotYourDevice
    );
    // a pending, a revoked and an unknown device
    for device in [pending, revoked] {
        assert_eq!(
            refusal(&w.run(NOW, push(device, device, blob(&[1])))),
            DeviceRefusal::NotActive
        );
        assert_eq!(
            refusal(&w.run(NOW, p2p(device, device, 1))),
            DeviceRefusal::NotActive
        );
    }
    let ghost = DeviceId::from_bytes([0x6a; 16]);
    assert_eq!(
        refusal(&w.run(NOW, push(ghost, ghost, blob(&[1])))),
        DeviceRefusal::NoSuchDevice
    );
    assert_eq!(
        refusal(&w.run(NOW, p2p(ghost, ghost, 1))),
        DeviceRefusal::NoSuchDevice
    );
    // the device itself: set, replace, repeat
    let before = w.device(b1);
    let applied = w.run(NOW, push(b1, b1, blob(&[1, 2, 3])));
    assert_eq!(reply(&applied), DeviceReply::None);
    assert!(applied.events.is_empty() && applied.effects.is_empty());
    assert_eq!(
        w.device(b1),
        crate::rows::DeviceRow {
            push_sealed: Some(blob(&[1, 2, 3])),
            ..before.clone()
        },
        "only the push token changed"
    );
    let applied = w.run(NOW, push(b1, b1, blob(&[9])));
    assert_eq!(reply(&applied), DeviceReply::None);
    assert_eq!(
        w.device(b1).push_sealed,
        Some(blob(&[9])),
        "the last write wins"
    );
    let repeat = w.run(NOW, push(b1, b1, blob(&[9])));
    assert_no_effect(&repeat);
    let applied = w.run(NOW, p2p(b1, b1, 7));
    assert_eq!(reply(&applied), DeviceReply::None);
    assert_eq!(w.device(b1).p2p_id, Some([7; 32]));
    assert_eq!(w.device(b1).push_sealed, Some(blob(&[9])));
    let applied = w.run(NOW, p2p(b1, b1, 8));
    assert_eq!(reply(&applied), DeviceReply::None);
    assert_eq!(w.device(b1).p2p_id, Some([8; 32]));
    assert_no_effect(&w.run(NOW, p2p(b1, b1, 8)));
    let after = w.device(b1);
    assert_eq!(
        crate::rows::DeviceRow {
            push_sealed: None,
            p2p_id: None,
            ..after
        },
        crate::rows::DeviceRow {
            push_sealed: None,
            p2p_id: None,
            ..before
        },
        "no other field changed"
    );
    // blobs are bounded by their type: empty and too long are refused before a command exists
    assert!(SealedBlob::new(Vec::new()).is_err());
    assert!(SealedBlob::new(vec![0; SEALED_BLOB_MAX.get() as usize]).is_ok());
    assert!(SealedBlob::new(vec![0; SEALED_BLOB_MAX.get() as usize + 1]).is_err());
}

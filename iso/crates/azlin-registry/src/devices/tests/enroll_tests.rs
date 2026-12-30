//! S9C-01 (an own device approves), S9C-02 (the hold), S9C-04 (the veto), S9C-05 (recovery
//! evidence), S9C-06 (limits per person) and S9C-07 (begin is idempotent): begin, approve and
//! cancel (planning/architecture.md section 7.5).

use azlin_keys::{ChainSeq, Span};
use azlin_regbase::{
    AccountId, AccountRole, DeviceId, HardwareChip, MemberId, MemberKind, SealedBlob, SmallText,
    StrongColumns,
};

use crate::devices::{
    sweep_holds, Canceller, DeviceAddFacts, DeviceCmd, DeviceRefusal, DeviceReply,
    RecoveryEvidence, DEVICES_PER_MEMBER_HARD_MAX, MAX_PENDING_PER_MEMBER,
};
use crate::events::{Audience, EventKind, EventSubject, LogSubject};
use crate::policy::DeviceApproval;
use crate::rows::{
    DeviceEvidence, DeviceState, EnrolledBy, LogAction, LogActor, MemberState, RevocationRow,
    RevocationSubject, RevokeReason,
};
use crate::store::{Change, PageLimit, RegistryRead};
use crate::testkit::public_point;

use super::support::*;

/// The log lines among the changes.
fn log_lines(changes: &[Change]) -> Vec<&crate::rows::LogLine> {
    changes
        .iter()
        .filter_map(|change| match change {
            Change::AppendLog(line) => Some(line),
            _ => None,
        })
        .collect()
}

/// S9C-01 `an_own_device_approves_and_the_device_is_active_at_once` (7.5 table row 1: "no hold
/// needed"): begin, then an own-device approval: active, `enrolled_by` own device, no hold, one
/// `log_appended` to the admins and the member's devices in the same entry.
#[test]
fn s9c_01_an_own_device_approves_and_the_device_is_active_at_once() {
    let mut w = World::business();
    let alice = w.alice;
    let approver = w.active_device(alice);
    let n = new_device(1);
    let begun = w.begin(alice, &n);
    assert_eq!(reply(&begun), DeviceReply::Enrolled { hold_until: None });
    assert!(
        begun.events.is_empty(),
        "a begin is silent: nothing is announced until somebody approves"
    );
    let row = w.device(n.id);
    assert_eq!(row.state, DeviceState::Pending);
    assert_eq!(row.hold_until, None);

    let facts = w.own_facts(alice, &n, Some(approver));
    let applied = w.run(NOW, DeviceCmd::EnrollApprove(facts));
    assert_eq!(reply(&applied), DeviceReply::Enrolled { hold_until: None });
    let row = w.device(n.id);
    assert_eq!(row.state, DeviceState::Active);
    assert_eq!(row.enrolled_by, EnrolledBy::OwnDevice);
    assert_eq!(row.hold_until, None);
    assert_eq!(row.added_seq, 50, "the team-log position of the entry");
    assert_eq!(applied.events.len(), 1);
    let event = &applied.events[0];
    assert_eq!(event.kind, EventKind::LogAppended);
    assert_eq!(event.account, w.account);
    assert_eq!(event.audience, Audience::AdminsAndMemberDevices(alice));
    assert_eq!(event.index.get(), w.index);
    assert_eq!(
        event.subject,
        EventSubject::TeamLog {
            seq: ChainSeq::new(50),
            op: SmallText::new("device_add").unwrap(),
            subject: LogSubject::Device(n.id),
        }
    );
    let lines = log_lines(&applied.changes);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].action, LogAction::DeviceAdd);
    assert_eq!(lines[0].by, Some(LogActor::Device(approver)));
    assert_eq!(lines[0].detail.as_str(), "own_device");
    assert_eq!(lines[0].at, day(NOW));
}

/// S9C-01 (continued): the signer of an own-device approval must be an ACTIVE device of the same
/// member that is not the new device: a pending device, a revoked device, the device itself, a
/// device of another member and no signer at all are refused `not_your_device`, with no change.
#[test]
fn s9c_01_only_an_active_device_of_the_same_member_approves() {
    for case in 0..5u8 {
        let mut w = World::business();
        let (account, alice, bob) = (w.account, w.alice, w.bob);
        let n = new_device(30);
        let signer = match case {
            0 => Some(w.f.pending_device(account, alice, at(NOW + 10))),
            1 => Some(w.f.add_device(account, alice, DeviceState::Revoked)),
            2 => Some(n.id),
            3 => Some(w.active_device(bob)),
            _ => None,
        };
        w.begin(alice, &n);
        let facts = w.own_facts(alice, &n, signer);
        let applied = w.run(NOW, DeviceCmd::EnrollApprove(facts));
        assert_eq!(
            refusal(&applied),
            DeviceRefusal::NotYourDevice,
            "case {case}"
        );
        let row = w.device(n.id);
        assert_eq!(row.state, DeviceState::Pending, "case {case}");
        assert_eq!(row.hold_until, None);
    }
}

/// The bundles with the KEM key of one device and the signing key of another.
fn joined(kem: &StrongColumns, sig: &StrongColumns) -> StrongColumns {
    StrongColumns::new(kem.suite(), kem.kem_pub().to_vec(), sig.sig_pub().to_vec()).unwrap()
}

/// S9C-01 (continued): an approval names the keys the device registered; the keys of another device
/// (the fingerprint phrase the approver compared is over them) are refused, whatever part differs.
#[test]
fn s9c_01_an_approval_names_the_keys_the_device_registered() {
    let mut w = World::business();
    let alice = w.alice;
    let approver = w.active_device(alice);
    let n = new_device(2);
    let other = new_device(3);
    w.begin(alice, &n);
    for what in 0..3u8 {
        let mut facts = w.own_facts(alice, &n, Some(approver));
        match what {
            0 => facts.keys.bundles = joined(&n.keys.bundles, &other.keys.bundles),
            1 => facts.keys.bundles = joined(&other.keys.bundles, &n.keys.bundles),
            _ => facts.keys.hardware = Some(public_point(HardwareChip::Tpm)),
        }
        let applied = w.run(NOW, DeviceCmd::EnrollApprove(facts));
        assert_eq!(refusal(&applied), DeviceRefusal::KeysDiffer, "part {what}");
    }
    assert_eq!(w.device(n.id).state, DeviceState::Pending);
    // with its own keys the same approval is fine
    let facts = w.own_facts(alice, &n, Some(approver));
    let applied = w.run(NOW, DeviceCmd::EnrollApprove(facts));
    assert_eq!(reply(&applied), DeviceReply::Enrolled { hold_until: None });
}

/// S9C-01 (continued): only a pending device of that member that nobody approved yet can be
/// approved; an approval never restarts a hold and never brings a revoked device back.
#[test]
fn s9c_01_an_approval_needs_a_pending_device_of_that_member() {
    let mut w = World::business();
    let (account, alice, bob) = (w.account, w.alice, w.bob);
    let approver = w.active_device(alice);
    // no begin at all
    let ghost = new_device(4);
    let applied = w.run(
        NOW,
        DeviceCmd::EnrollApprove(w.own_facts(alice, &ghost, Some(approver))),
    );
    assert_eq!(refusal(&applied), DeviceRefusal::NoSuchDevice);
    // a begin of alice's, approved for bob
    let n = new_device(5);
    w.begin(alice, &n);
    let facts = w.own_facts(bob, &n, Some(w.active_device(bob)));
    let applied = w.run(NOW, DeviceCmd::EnrollApprove(facts));
    assert_eq!(refusal(&applied), DeviceRefusal::NoSuchDevice);
    // an account or a member that does not exist
    let facts = DeviceAddFacts {
        account: AccountId::from_bytes([9; 16]),
        ..w.own_facts(alice, &n, Some(approver))
    };
    let applied = w.run(NOW, DeviceCmd::EnrollApprove(facts));
    assert_eq!(refusal(&applied), DeviceRefusal::NoSuchAccount);
    let facts = DeviceAddFacts {
        member: MemberId::from_bytes([9; 16]),
        ..w.own_facts(alice, &n, Some(approver))
    };
    let applied = w.run(NOW, DeviceCmd::EnrollApprove(facts));
    assert_eq!(refusal(&applied), DeviceRefusal::NoSuchMember);
    // approved: a second approval of an active device is refused
    let facts = w.own_facts(alice, &n, Some(approver));
    assert_eq!(
        reply(&w.run(NOW, DeviceCmd::EnrollApprove(facts.clone()))),
        DeviceReply::Enrolled { hold_until: None }
    );
    let applied = w.run(NOW, DeviceCmd::EnrollApprove(facts));
    assert_eq!(refusal(&applied), DeviceRefusal::DeviceExists);
    // a hold that runs is not restarted by another approval
    let q = new_device(6);
    w.begin(alice, &q);
    let first = w.run(NOW, DeviceCmd::EnrollApprove(w.quorum_facts(alice, &q)));
    let hold = at(NOW + HOLD);
    assert_eq!(
        reply(&first),
        DeviceReply::Enrolled {
            hold_until: Some(hold)
        }
    );
    let later = w.run(
        NOW + 3_600,
        DeviceCmd::EnrollApprove(w.quorum_facts(alice, &q)),
    );
    assert_eq!(refusal(&later), DeviceRefusal::DeviceExists);
    assert_eq!(w.device(q.id).hold_until, Some(hold));
    // a cancelled device does not come back
    let c = new_device(7);
    w.begin(alice, &c);
    let by = Canceller::Admin(w.owner);
    w.run(
        NOW,
        DeviceCmd::EnrollCancel {
            account,
            device: c.id,
            by,
        },
    );
    let applied = w.run(
        NOW,
        DeviceCmd::EnrollApprove(w.own_facts(alice, &c, Some(approver))),
    );
    assert_eq!(refusal(&applied), DeviceRefusal::CredentialsRevoked);
    assert_eq!(w.device(c.id).state, DeviceState::Revoked);
    // a member that is not active cannot get a device approved
    let m = new_device(8);
    w.begin(alice, &m);
    w.edit_member(alice, |row| row.state = MemberState::Suspended);
    let applied = w.run(
        NOW,
        DeviceCmd::EnrollApprove(w.own_facts(alice, &m, Some(approver))),
    );
    assert_eq!(refusal(&applied), DeviceRefusal::MemberNotActive);
}

/// S9C-02 `quorum_and_recovery_enrollments_wait_the_hold` [M] (7.5; 5.10 `enroll_hold_s` "48 h for
/// any enrollment without the person's own device"): the device stays pending with `hold_until` =
/// now + the policy's hold, EXACT (not a day start); the sweep one second before does nothing and at
/// `hold_until` activates it (`hold_until` stays as history).
#[test]
fn s9c_02_quorum_and_recovery_enrollments_wait_the_hold() {
    for path in [EnrolledBy::Quorum, EnrolledBy::RecoveryCode] {
        let mut w = World::business();
        let alice = w.alice;
        let n = new_device(40);
        w.begin(alice, &n);
        let facts = DeviceAddFacts {
            path,
            quorum_met: true,
            ..w.own_facts(alice, &n, None)
        };
        let applied = w.run(NOW, DeviceCmd::EnrollApprove(facts));
        let hold = at(NOW + HOLD);
        assert_eq!(
            reply(&applied),
            DeviceReply::Enrolled {
                hold_until: Some(hold)
            },
            "{path:?}"
        );
        let row = w.device(n.id);
        assert_eq!(row.state, DeviceState::Pending, "{path:?}");
        assert_eq!(row.enrolled_by, path);
        assert_eq!(row.hold_until, Some(hold));
        assert_ne!(
            hold.as_secs() % DAY,
            0,
            "an exact time, not a day start (this is the one exact column)"
        );
        // the notice is in the same Applied as the pending row
        assert_eq!(applied.events.len(), 1, "{path:?}");
        assert_eq!(applied.events[0].kind, EventKind::LogAppended);
        assert_eq!(
            applied.events[0].audience,
            Audience::AdminsAndMemberDevices(alice)
        );
        // one second before the hold ends: nothing
        let before = w.sweep(NOW + HOLD - 1, 50);
        assert_no_effect(&before);
        assert_eq!(before.reply.activated, 0);
        assert_eq!(w.device(n.id).state, DeviceState::Pending);
        // at hold_until: active, the hold stays as history
        let at_hold = w.sweep(NOW + HOLD, 50);
        assert_eq!(at_hold.reply.activated, 1);
        assert_no_effect_but_changes(&at_hold);
        let row = w.device(n.id);
        assert_eq!(row.state, DeviceState::Active, "{path:?}");
        assert_eq!(row.hold_until, Some(hold));
        assert_eq!(row.enrolled_by, path);
    }
}

/// The sweep changed rows but sent no event and no effect.
fn assert_no_effect_but_changes<R: std::fmt::Debug>(applied: &crate::apply::Applied<R>) {
    assert!(!applied.changes.is_empty(), "{applied:?}");
    assert!(
        applied.events.is_empty() && applied.effects.is_empty(),
        "{applied:?}"
    );
}

/// S9C-02 (continued): the hold is the POLICY's (not a constant), and a quorum enrollment needs the
/// quorum the team log verified.
#[test]
fn s9c_02_the_hold_is_the_policys_and_a_quorum_must_be_met() {
    for hours in [1u32, 7, 100] {
        let mut w = World::business();
        let (account, alice) = (w.account, w.alice);
        assert!(w.f.set_account(account, |row| {
            row.policy.core.enroll_hold = Span::hours(hours);
        }));
        let n = new_device(41);
        w.begin(alice, &n);
        let applied = w.run(NOW, DeviceCmd::EnrollApprove(w.quorum_facts(alice, &n)));
        let hold = at(NOW + u64::from(hours) * 3_600);
        assert_eq!(
            reply(&applied),
            DeviceReply::Enrolled {
                hold_until: Some(hold)
            },
            "{hours} h"
        );
        assert_eq!(w.device(n.id).hold_until, Some(hold));
    }
    let mut w = World::business();
    let alice = w.alice;
    let n = new_device(42);
    w.begin(alice, &n);
    let facts = DeviceAddFacts {
        quorum_met: false,
        ..w.quorum_facts(alice, &n)
    };
    let applied = w.run(NOW, DeviceCmd::EnrollApprove(facts));
    assert_eq!(refusal(&applied), DeviceRefusal::QuorumNotMet);
    let row = w.device(n.id);
    assert_eq!(row.state, DeviceState::Pending);
    assert_eq!(row.hold_until, None);
}

/// A pending device of a member of the world that was begun and is in the hold or not.
fn begun(w: &mut World, member: MemberId, seed: u8) -> NewDevice {
    let n = new_device(seed);
    w.begin(member, &n);
    n
}

/// S9C-04 `cancel_is_for_admins_and_the_persons_own_devices` [M] (7.5 "Any admin or any of the
/// person's devices can cancel"): an owner, an admin or an ACTIVE device of the same member cancels a
/// pending device: revoked with the reason `Cancelled`, its families revoked, the events `revoked` to
/// the admins, the person's devices and the device itself.
#[test]
fn s9c_04_cancel_is_for_admins_and_the_persons_own_devices() {
    for who in 0..3u8 {
        let mut w = World::business();
        let (account, alice) = (w.account, w.alice);
        let n = begun(&mut w, alice, 60);
        let (family, _token) = w.f.add_family(n.id).unwrap();
        let by = match who {
            0 => Canceller::Admin(w.owner),
            1 => Canceller::Admin(w.admin),
            _ => Canceller::OwnDevice(w.active_device(alice)),
        };
        let applied = w.run(
            NOW,
            DeviceCmd::EnrollCancel {
                account,
                device: n.id,
                by,
            },
        );
        assert_eq!(
            reply(&applied),
            DeviceReply::Revoked { devices: 1 },
            "canceller {who}"
        );
        assert_eq!(w.device(n.id).state, DeviceState::Revoked);
        let revocation =
            w.f.reg
                .revocation(&RevocationSubject::Device(n.id))
                .unwrap()
                .unwrap();
        assert_eq!(
            revocation,
            RevocationRow {
                subject: RevocationSubject::Device(n.id),
                at: day(NOW),
                reason: RevokeReason::Cancelled,
                prune_after: None,
            }
        );
        let fam = w.f.reg.family(&family).unwrap().unwrap();
        assert_eq!(fam.revoked_at, Some(day(NOW)));
        assert_eq!(fam.reason, Some(RevokeReason::Cancelled));
        assert_eq!(applied.events.len(), 2);
        assert!(applied
            .events
            .iter()
            .all(|e| e.kind == EventKind::Revoked && e.subject == EventSubject::Device(n.id)));
        assert_eq!(
            applied.events[0].audience,
            Audience::AdminsAndMemberDevices(alice)
        );
        assert_eq!(applied.events[1].audience, Audience::Device(n.id));
        let lines = log_lines(&applied.changes);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].action, LogAction::DeviceRemove);
        assert_eq!(lines[0].detail.as_str(), "cancelled");
        // a veto is final: the wrap is never released
        assert_eq!(
            crate::devices::wraps_releasable(&w.f.reg, &n.id).unwrap(),
            crate::devices::Releasable::Never
        );
    }
}

/// S9C-04 (continued): a pending device that is in its hold can be cancelled too, by the same people.
#[test]
fn s9c_04_a_device_in_its_hold_can_be_cancelled() {
    let mut w = World::business();
    let (account, alice) = (w.account, w.alice);
    let n = begun(&mut w, alice, 61);
    w.run(NOW, DeviceCmd::EnrollApprove(w.quorum_facts(alice, &n)));
    assert_eq!(w.device(n.id).state, DeviceState::Pending);
    let by = Canceller::OwnDevice(w.active_device(alice));
    let applied = w.run(
        NOW + 3_600,
        DeviceCmd::EnrollCancel {
            account,
            device: n.id,
            by,
        },
    );
    assert_eq!(reply(&applied), DeviceReply::Revoked { devices: 1 });
    assert_eq!(w.device(n.id).state, DeviceState::Revoked);
    // the tick at the end of the hold finds nothing to activate
    let swept = w.sweep(NOW + HOLD, 50);
    assert_eq!(swept.reply.activated, 0);
    assert_eq!(w.device(n.id).state, DeviceState::Revoked);
}

/// S9C-04 (continued): who may NOT cancel: a device of another member, a plain member, helpdesk, a
/// group admin, a guest, a suspended admin, an unknown member, a pending device (itself or another),
/// a revoked device, an unknown device. Each is `not_your_device`, with no change.
#[test]
fn s9c_04_everybody_else_is_refused() {
    let mut w = World::business();
    let (account, alice, bob) = (w.account, w.alice, w.bob);
    let helpdesk =
        w.f.add_member(account, AccountRole::Helpdesk, MemberState::Active);
    let group_admin =
        w.f.add_member(account, AccountRole::GroupAdmin, MemberState::Active);
    let guest =
        w.f.add_member(account, AccountRole::Guest, MemberState::Active);
    let suspended =
        w.f.add_member(account, AccountRole::Admin, MemberState::Suspended);
    let n = begun(&mut w, alice, 62);
    let other_pending = w.f.pending_device(account, alice, at(NOW + 5));
    let revoked = w.f.add_device(account, alice, DeviceState::Revoked);
    let bobs = w.active_device(bob);
    let cases = [
        ("a device of another member", Canceller::OwnDevice(bobs)),
        ("a plain member", Canceller::Admin(alice)),
        ("helpdesk", Canceller::Admin(helpdesk)),
        ("a group admin", Canceller::Admin(group_admin)),
        ("a guest", Canceller::Admin(guest)),
        ("a suspended admin", Canceller::Admin(suspended)),
        (
            "an unknown member",
            Canceller::Admin(MemberId::from_bytes([0xee; 16])),
        ),
        ("the pending device itself", Canceller::OwnDevice(n.id)),
        (
            "another pending device",
            Canceller::OwnDevice(other_pending),
        ),
        ("a revoked device", Canceller::OwnDevice(revoked)),
        (
            "an unknown device",
            Canceller::OwnDevice(DeviceId::from_bytes([0xee; 16])),
        ),
    ];
    for (who, by) in cases {
        let applied = w.run(
            NOW,
            DeviceCmd::EnrollCancel {
                account,
                device: n.id,
                by,
            },
        );
        assert_eq!(refusal(&applied), DeviceRefusal::NotYourDevice, "{who}");
        assert_eq!(w.device(n.id).state, DeviceState::Pending, "{who}");
    }
}

/// S9C-04 (continued): cancelling a revoked device is a no-op, cancelling an ACTIVE device is
/// refused `not_active` (use remove), an unknown device or one of another account is `no_such_device`.
#[test]
fn s9c_04_cancel_only_touches_a_pending_device() {
    let mut w = World::business();
    let (account, alice) = (w.account, w.alice);
    let owner = w.owner;
    let n = begun(&mut w, alice, 63);
    let cancel = |w: &mut World, device: DeviceId, account: AccountId| {
        w.run(
            NOW,
            DeviceCmd::EnrollCancel {
                account,
                device,
                by: Canceller::Admin(owner),
            },
        )
    };
    assert_eq!(
        reply(&cancel(&mut w, n.id, account)),
        DeviceReply::Revoked { devices: 1 }
    );
    let again = cancel(&mut w, n.id, account);
    assert_eq!(reply(&again), DeviceReply::Revoked { devices: 0 });
    assert_no_effect(&again);
    let active = w.active_device(alice);
    assert_eq!(
        refusal(&cancel(&mut w, active, account)),
        DeviceRefusal::NotActive
    );
    assert_eq!(w.device(active).state, DeviceState::Active);
    assert_eq!(
        refusal(&cancel(&mut w, DeviceId::from_bytes([0xee; 16]), account)),
        DeviceRefusal::NoSuchDevice
    );
    assert_eq!(
        refusal(&cancel(&mut w, n.id, AccountId::from_bytes([0xdd; 16]))),
        DeviceRefusal::NoSuchDevice
    );
}

/// S9C-05 `recovery_of_a_managed_member_needs_sso_and_escrow` (7.5 table row 2): a recovery of a
/// MANAGED member needs the fresh single sign-on attestation AND the escrow opened; either missing is
/// `recovery_evidence` with no change.
#[test]
fn s9c_05_recovery_of_a_managed_member_needs_sso_and_escrow() {
    let evidence = |sso_ok, escrow_opened| {
        Some(RecoveryEvidence {
            sso_ok,
            escrow_opened,
        })
    };
    for (label, given) in [
        ("none", None),
        ("sso only", evidence(true, false)),
        ("escrow only", evidence(false, true)),
        ("neither", evidence(false, false)),
    ] {
        let mut w = World::business();
        let alice = w.alice;
        w.edit_member(alice, |row| row.managed = true);
        let n = begun(&mut w, alice, 70);
        let facts = w.recovery_facts(alice, &n, given);
        let applied = w.run(NOW, DeviceCmd::EnrollApprove(facts));
        assert_eq!(
            refusal(&applied),
            DeviceRefusal::RecoveryEvidence,
            "{label}"
        );
        let row = w.device(n.id);
        assert_eq!(row.state, DeviceState::Pending);
        assert_eq!(row.hold_until, None, "{label}: no hold was started");
    }
    let mut w = World::business();
    let alice = w.alice;
    w.edit_member(alice, |row| row.managed = true);
    let n = begun(&mut w, alice, 71);
    let facts = w.recovery_facts(alice, &n, evidence(true, true));
    let applied = w.run(NOW, DeviceCmd::EnrollApprove(facts));
    assert_eq!(
        reply(&applied),
        DeviceReply::Enrolled {
            hold_until: Some(at(NOW + HOLD))
        },
        "both pieces of evidence: the hold still applies"
    );
    assert_eq!(w.device(n.id).state, DeviceState::Pending);
}

/// S9C-05 (continued): for an unmanaged member (personal, family) neither piece is required and the
/// hold alone applies; a quorum enrollment where the policy's `device_approval` is `self` is refused.
#[test]
fn s9c_05_an_unmanaged_member_needs_only_the_hold_and_self_policy_refuses_a_quorum() {
    for given in [
        None,
        Some(RecoveryEvidence {
            sso_ok: false,
            escrow_opened: false,
        }),
    ] {
        let mut w = World::business();
        let alice = w.alice;
        let n = begun(&mut w, alice, 72);
        let facts = w.recovery_facts(alice, &n, given);
        let applied = w.run(NOW, DeviceCmd::EnrollApprove(facts));
        assert_eq!(
            reply(&applied),
            DeviceReply::Enrolled {
                hold_until: Some(at(NOW + HOLD))
            }
        );
        assert_eq!(w.device(n.id).state, DeviceState::Pending);
    }
    let mut w = World::business();
    let (account, alice) = (w.account, w.alice);
    assert!(w.f.set_account(account, |row| {
        row.policy.core.device_approval = DeviceApproval::SelfOnly;
    }));
    let n = begun(&mut w, alice, 73);
    let applied = w.run(NOW, DeviceCmd::EnrollApprove(w.quorum_facts(alice, &n)));
    assert_eq!(refusal(&applied), DeviceRefusal::ApprovalNotAllowed);
    assert_eq!(w.device(n.id).hold_until, None);
    // the same account that allows a quorum accepts it
    assert!(w.f.set_account(account, |row| {
        row.policy.core.device_approval = DeviceApproval::SelfOrQuorum;
    }));
    let applied = w.run(NOW, DeviceCmd::EnrollApprove(w.quorum_facts(alice, &n)));
    assert_eq!(
        reply(&applied),
        DeviceReply::Enrolled {
            hold_until: Some(at(NOW + HOLD))
        }
    );
}

/// S9C-06 `limits_per_person` [M] (5.10 `max_devices_per_member` 10, 1.4 rule 4): a begin is refused
/// `devices_full` when the active and pending devices of the member are at the policy's maximum, and
/// `too_many_pending` when `MAX_PENDING_PER_MEMBER` are pending.
#[test]
fn s9c_06_the_device_limit_counts_active_and_pending_devices() {
    let mut w = World::business();
    let (account, alice, bob) = (w.account, w.alice, w.bob);
    assert!(w.f.set_account(account, |row| {
        row.policy.core.max_devices_per_member = 2;
    }));
    // bob has two active devices: full
    let n = new_device(80);
    let applied = w.begin(bob, &n);
    assert_eq!(refusal(&applied), DeviceRefusal::DevicesFull);
    assert!(w.f.reg.device(&n.id).unwrap().is_none());
    // alice has one active device: one more fits, then it is full (one active, one pending)
    let first = new_device(81);
    assert_eq!(
        reply(&w.begin(alice, &first)),
        DeviceReply::Enrolled { hold_until: None }
    );
    let second = new_device(82);
    assert_eq!(
        refusal(&w.begin(alice, &second)),
        DeviceRefusal::DevicesFull
    );
    // a pending device that is cancelled frees its place
    let owner = w.owner;
    w.run(
        NOW,
        DeviceCmd::EnrollCancel {
            account,
            device: first.id,
            by: Canceller::Admin(owner),
        },
    );
    assert_eq!(
        reply(&w.begin(alice, &second)),
        DeviceReply::Enrolled { hold_until: None }
    );
}

/// S9C-06 (continued): `MAX_PENDING_PER_MEMBER` begins may be pending at once; the next is
/// `too_many_pending`; cancelling one frees a place; revoked devices count for nothing.
#[test]
fn s9c_06_pending_enrollments_are_capped_and_revoked_devices_do_not_count() {
    let mut w = World::business();
    let (account, alice, owner) = (w.account, w.alice, w.owner);
    // twenty revoked devices of alice do not count against a limit of ten
    for _ in 0..20 {
        w.f.add_device(account, alice, DeviceState::Revoked);
    }
    let cap = usize::from(MAX_PENDING_PER_MEMBER);
    let mut pending = Vec::new();
    for i in 0..cap {
        let n = new_device(90 + i as u8);
        assert_eq!(
            reply(&w.begin(alice, &n)),
            DeviceReply::Enrolled { hold_until: None },
            "begin {i}"
        );
        pending.push(n);
    }
    let over = new_device(99);
    assert_eq!(
        refusal(&w.begin(alice, &over)),
        DeviceRefusal::TooManyPending
    );
    assert!(w.f.reg.device(&over.id).unwrap().is_none());
    // another member has its own places
    let bobs = new_device(98);
    let bob = w.bob;
    assert_eq!(
        reply(&w.begin(bob, &bobs)),
        DeviceReply::Enrolled { hold_until: None }
    );
    // a cancel frees a place
    w.run(
        NOW,
        DeviceCmd::EnrollCancel {
            account,
            device: pending[0].id,
            by: Canceller::Admin(owner),
        },
    );
    assert_eq!(
        reply(&w.begin(alice, &over)),
        DeviceReply::Enrolled { hold_until: None }
    );
}

/// S9C-06 (continued): a policy value above `DEVICES_PER_MEMBER_HARD_MAX` is clamped to it.
#[test]
fn s9c_06_a_policy_above_the_hard_maximum_is_clamped() {
    let mut w = World::business();
    let (account, alice) = (w.account, w.alice);
    assert!(w.f.set_account(account, |row| {
        row.policy.core.max_devices_per_member = 200;
    }));
    // alice has one active device: 63 more make 64 live devices
    for _ in 0..(usize::from(DEVICES_PER_MEMBER_HARD_MAX) - 1) {
        w.f.add_device(account, alice, DeviceState::Active);
    }
    let n = new_device(100);
    assert_eq!(refusal(&w.begin(alice, &n)), DeviceRefusal::DevicesFull);
    // one of them revoked: 63 live devices, room for one
    let victim = w.active_device(alice);
    let mut row = w.device(victim);
    row.state = DeviceState::Revoked;
    w.f.reg.seed(&[Change::PutDevice(row)]);
    assert_eq!(
        reply(&w.begin(alice, &n)),
        DeviceReply::Enrolled { hold_until: None }
    );
}

/// S9C-06 (continued): a removed, suspended or not yet joined member cannot begin, an app principal
/// has no devices, a member with a revocation row cannot begin, an unknown account or member is
/// `not_found`; a begin that was not approved for longer than the TTL counts for nothing.
#[test]
fn s9c_06_who_cannot_begin() {
    let mut w = World::business();
    let (account, alice) = (w.account, w.alice);
    for (state, label) in [
        (MemberState::Removed, "removed"),
        (MemberState::Suspended, "suspended"),
        (MemberState::Invited, "invited"),
        (MemberState::Pending, "pending"),
    ] {
        w.edit_member(alice, |row| row.state = state);
        let n = new_device(110);
        assert_eq!(
            refusal(&w.begin(alice, &n)),
            DeviceRefusal::MemberNotActive,
            "{label}"
        );
    }
    w.edit_member(alice, |row| row.state = MemberState::Active);
    w.edit_member(alice, |row| row.kind = MemberKind::App);
    assert_eq!(
        refusal(&w.begin(alice, &new_device(111))),
        DeviceRefusal::NotAPerson
    );
    w.edit_member(alice, |row| row.kind = MemberKind::Person);
    assert_eq!(
        reply(&w.begin(alice, &new_device(112))),
        DeviceReply::Enrolled { hold_until: None }
    );
    // an unknown member and an unknown account
    let stranger = MemberId::from_bytes([0xcc; 16]);
    assert_eq!(
        refusal(&w.begin(stranger, &new_device(113))),
        DeviceRefusal::NoSuchMember
    );
    let cmd = DeviceCmd::EnrollBegin {
        account: AccountId::from_bytes([0xcc; 16]),
        member: alice,
        device: new_device(114).id,
        keys: new_device(114).keys,
        label_sealed: None,
        evidence: None,
    };
    assert_eq!(refusal(&w.run(NOW, cmd)), DeviceRefusal::NoSuchAccount);
    // a member with a revocation row (an operator revocation that never reached the team log)
    let bob = w.bob;
    w.f.reg.seed(&[Change::PutRevocation(RevocationRow {
        subject: RevocationSubject::Member(account, bob),
        at: day(NOW),
        reason: RevokeReason::Operator,
        prune_after: None,
    })]);
    assert_eq!(
        refusal(&w.begin(bob, &new_device(115))),
        DeviceRefusal::CredentialsRevoked
    );
}

/// S9C-06 (continued): begins that nobody approved for longer than `PENDING_BEGIN_TTL` count for
/// nothing against the limits, so three stale begins never lock a member out of enrolling.
#[test]
fn s9c_06_stale_begins_count_for_nothing() {
    let mut w = World::business();
    let (account, alice) = (w.account, w.alice);
    let stale_day = day(NOW).minus_days(Span::days(8)).unwrap();
    for _ in 0..4 {
        let d = w.f.add_device(account, alice, DeviceState::Pending);
        let mut row = w.device(d);
        row.last_seen = stale_day;
        w.f.reg.seed(&[Change::PutDevice(row)]);
    }
    assert_eq!(
        reply(&w.begin(alice, &new_device(120))),
        DeviceReply::Enrolled { hold_until: None }
    );
    // a begin of today is not stale: three of them fill the places
    let mut w = World::business();
    let alice = w.alice;
    for i in 0..3 {
        w.begin(alice, &new_device(121 + i));
    }
    assert_eq!(
        refusal(&w.begin(alice, &new_device(125))),
        DeviceRefusal::TooManyPending
    );
}

/// S9C-07 `begin_is_idempotent_and_never_overwrites`: the same begin twice changes nothing the
/// second time; a begin with the same device id and other keys is `device_exists` and the stored keys
/// are unchanged; a begin never sets a state other than pending.
#[test]
fn s9c_07_begin_is_idempotent_and_never_overwrites() {
    let mut w = World::business();
    let (alice, bob) = (w.alice, w.bob);
    let n = new_device(130);
    let cmd = DeviceCmd::EnrollBegin {
        account: w.account,
        member: alice,
        device: n.id,
        keys: n.keys.clone(),
        label_sealed: Some(SealedBlob::new(vec![1, 2, 3]).unwrap()),
        evidence: Some(DeviceEvidence::MdmCertificate),
    };
    let first = w.run(NOW, cmd.clone());
    assert_eq!(reply(&first), DeviceReply::Enrolled { hold_until: None });
    assert!(first.events.is_empty(), "a begin is silent");
    let stored = w.device(n.id);
    assert_eq!(stored.state, DeviceState::Pending);
    assert_eq!(stored.hold_until, None);
    assert_eq!(stored.evidence, Some(DeviceEvidence::MdmCertificate));
    assert_eq!(
        stored.label_sealed,
        Some(SealedBlob::new(vec![1, 2, 3]).unwrap())
    );
    assert_eq!(stored.last_seen, day(NOW));
    assert_eq!(stored.keys, n.keys.bundles);
    assert_eq!(stored.hardware, None);
    // the same begin again, even later and with another label: nothing changes
    let cmd_again = DeviceCmd::EnrollBegin {
        account: w.account,
        member: alice,
        device: n.id,
        keys: n.keys.clone(),
        label_sealed: Some(SealedBlob::new(vec![9, 9]).unwrap()),
        evidence: None,
    };
    let second = w.run(NOW + 3 * DAY, cmd_again);
    assert_eq!(reply(&second), DeviceReply::Enrolled { hold_until: None });
    assert_no_effect(&second);
    assert_eq!(w.device(n.id), stored);
    // other keys under the same id: refused, the stored keys stay
    let other = new_device(131);
    let theirs = DeviceCmd::EnrollBegin {
        account: w.account,
        member: alice,
        device: n.id,
        keys: other.keys.clone(),
        label_sealed: None,
        evidence: None,
    };
    assert_eq!(refusal(&w.run(NOW, theirs)), DeviceRefusal::DeviceExists);
    assert_eq!(w.device(n.id), stored);
    // the same id for another member: refused
    let for_bob = DeviceCmd::EnrollBegin {
        account: w.account,
        member: bob,
        device: n.id,
        keys: n.keys.clone(),
        label_sealed: None,
        evidence: None,
    };
    assert_eq!(refusal(&w.run(NOW, for_bob)), DeviceRefusal::DeviceExists);
    assert_eq!(w.device(n.id), stored);
}

/// S9C-07 (continued): a begin of a device that was approved since (a repeat after a lost answer)
/// changes nothing and never sets it pending again; a begin of a revoked device is `device_exists`.
#[test]
fn s9c_07_a_repeated_begin_never_resets_an_enrolled_device() {
    let mut w = World::business();
    let (account, alice, owner) = (w.account, w.alice, w.owner);
    let n = new_device(132);
    w.enroll_own(alice, &n);
    let applied = w.begin(alice, &n);
    assert_eq!(reply(&applied), DeviceReply::Enrolled { hold_until: None });
    assert_no_effect(&applied);
    assert_eq!(w.device(n.id).state, DeviceState::Active);
    // one in its hold reports the hold
    let q = new_device(133);
    w.begin(alice, &q);
    w.run(NOW, DeviceCmd::EnrollApprove(w.quorum_facts(alice, &q)));
    let applied = w.begin(alice, &q);
    assert_eq!(
        reply(&applied),
        DeviceReply::Enrolled {
            hold_until: Some(at(NOW + HOLD))
        }
    );
    assert_no_effect(&applied);
    assert_eq!(w.device(q.id).state, DeviceState::Pending);
    // a cancelled device cannot begin again
    let c = new_device(134);
    w.begin(alice, &c);
    w.run(
        NOW,
        DeviceCmd::EnrollCancel {
            account,
            device: c.id,
            by: Canceller::Admin(owner),
        },
    );
    assert_eq!(refusal(&w.begin(alice, &c)), DeviceRefusal::DeviceExists);
    assert_eq!(w.device(c.id).state, DeviceState::Revoked);
}

/// The sweep reads the same rows through a page limit of one row: the pending device with a hold
/// that is over is the one that is found (guards the test kit's use in this file).
#[test]
fn s9c_02_the_sweep_reads_the_device_it_activates() {
    let mut w = World::business();
    let alice = w.alice;
    let n = begun(&mut w, alice, 140);
    w.run(NOW, DeviceCmd::EnrollApprove(w.quorum_facts(alice, &n)));
    let ctx = w.f.ctx(w.index + 1, NOW + HOLD);
    let swept = sweep_holds(&w.f.reg, &ctx, PageLimit::ONE).unwrap();
    assert_eq!(swept.reply.activated, 1);
    assert_eq!(swept.changes.len(), 1);
    match &swept.changes[0] {
        Change::PutDevice(row) => {
            assert_eq!(row.device, n.id);
            assert_eq!(row.state, DeviceState::Active);
        }
        other => panic!("unexpected change {other:?}"),
    }
}

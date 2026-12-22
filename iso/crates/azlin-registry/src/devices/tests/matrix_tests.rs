//! S9C-25: the E2 matrix of planning/architecture.md section 12 ("no key is released before its hold
//! ends on any path; an existing device sees every request and can veto it"), run against the
//! registry's own enforcement point: `wraps_releasable`, the one tick door `sweep_holds` and the veto
//! `EnrollCancel`.

use azlin_regbase::SealedBlob;

use crate::devices::{
    wraps_releasable, Canceller, DeviceCmd, DeviceReply, RecoveryEvidence, Releasable, RevokedBy,
    WipeBy,
};
use crate::events::{Audience, EventKind, EventSubject};
use crate::rows::DeviceState;
use crate::store::Change;

use super::support::*;

/// How the new device is approved.
#[derive(Clone, Copy, Debug)]
enum Path {
    Own,
    Quorum,
    RecoveryManaged,
    RecoveryUnmanaged,
}

/// Where the clock is when the wrap is asked for.
#[derive(Clone, Copy, Debug)]
enum When {
    NotElapsed,
    ElapsedNotTicked,
    ElapsedAndTicked,
}

/// Who vetoes.
#[derive(Clone, Copy, Debug)]
enum Veto {
    Nobody,
    Admin,
    DeviceOfThePerson,
}

/// S9C-25 `e2_no_wrap_before_the_hold_ends_on_any_path` [M]: over the paths (own device, quorum,
/// recovery of a managed member, recovery of an unmanaged member) x the clock (the hold not elapsed,
/// elapsed but the tick has not run, elapsed and ticked) x the veto (none, an admin, a device of the
/// person), `wraps_releasable` is `Yes` ONLY for the own-device path and for the ticked and not
/// vetoed rows; a vetoed device is `Never` on every row; every request emitted its notice to the
/// person's devices in the same `Applied` as the state it announces; and a clock that jumps forward
/// without a tick releases nothing.
#[test]
fn s9c_25_e2_no_wrap_before_the_hold_ends_on_any_path() {
    let paths = [
        Path::Own,
        Path::Quorum,
        Path::RecoveryManaged,
        Path::RecoveryUnmanaged,
    ];
    let whens = [
        When::NotElapsed,
        When::ElapsedNotTicked,
        When::ElapsedAndTicked,
    ];
    let vetoes = [Veto::Nobody, Veto::Admin, Veto::DeviceOfThePerson];
    let mut rows = 0;
    for path in paths {
        for when in whens {
            for veto in vetoes {
                rows += 1;
                one_row(path, when, veto);
            }
        }
    }
    assert_eq!(rows, 36);
}

/// One row of the matrix.
fn one_row(path: Path, when: When, veto: Veto) {
    let label = format!("{path:?} / {when:?} / {veto:?}");
    let mut w = World::business();
    let (account, alice, bob) = (w.account, w.alice, w.bob);
    if matches!(path, Path::RecoveryManaged) {
        w.edit_member(alice, |row| row.managed = true);
    }
    let n = new_device(1);
    w.begin(alice, &n);
    let approver = w.active_device(alice);
    let cancel = |w: &mut World| {
        let by = match veto {
            Veto::Admin => Canceller::Admin(w.admin),
            Veto::DeviceOfThePerson => Canceller::OwnDevice(w.active_device(alice)),
            Veto::Nobody => panic!("{label}: nobody cancels"),
        };
        w.run(
            NOW + 60,
            DeviceCmd::EnrollCancel {
                account,
                device: n.id,
                by,
            },
        )
    };
    let vetoed = !matches!(veto, Veto::Nobody);
    // the own-device approval is final at once: the veto has to come first
    let veto_before = vetoed && matches!(path, Path::Own);
    if veto_before {
        assert_eq!(
            reply(&cancel(&mut w)),
            DeviceReply::Revoked { devices: 1 },
            "{label}"
        );
    }
    let facts = match path {
        Path::Own => w.own_facts(alice, &n, Some(approver)),
        Path::Quorum => w.quorum_facts(alice, &n),
        Path::RecoveryManaged => w.recovery_facts(
            alice,
            &n,
            Some(RecoveryEvidence {
                sso_ok: true,
                escrow_opened: true,
            }),
        ),
        Path::RecoveryUnmanaged => w.recovery_facts(alice, &n, None),
    };
    let approved_at = NOW + 120;
    let hold_end = approved_at + HOLD;
    let approval = w.run(approved_at, DeviceCmd::EnrollApprove(facts));
    if veto_before {
        assert_eq!(
            refusal(&approval),
            crate::devices::DeviceRefusal::CredentialsRevoked,
            "{label}: a cancelled device is not approved"
        );
    } else {
        // the notice is in the same Applied as the state it announces
        let notice = approval.events.iter().any(|e| {
            e.kind == EventKind::LogAppended
                && e.audience == Audience::AdminsAndMemberDevices(alice)
                && matches!(&e.subject, EventSubject::TeamLog { op, .. } if op.as_str() == "device_add")
        });
        assert!(notice, "{label}: no notice with the approval");
        let written = approval
            .changes
            .iter()
            .find_map(|c| match c {
                Change::PutDevice(row) if row.device == n.id => Some(row.clone()),
                _ => None,
            })
            .unwrap();
        match path {
            Path::Own => {
                assert_eq!(written.state, DeviceState::Active, "{label}");
                assert_eq!(written.hold_until, None, "{label}");
            }
            _ => {
                assert_eq!(written.state, DeviceState::Pending, "{label}");
                assert_eq!(written.hold_until, Some(at(hold_end)), "{label}");
            }
        }
        // right after the approval nothing waits for the clock that has not passed
        let right_after = wraps_releasable(&w.f.reg, &n.id).unwrap();
        match path {
            Path::Own => assert_eq!(right_after, Releasable::Yes, "{label}"),
            _ => assert_eq!(
                right_after,
                Releasable::Not {
                    until: Some(at(hold_end))
                },
                "{label}"
            ),
        }
    }
    // the veto during the hold
    if vetoed && !veto_before {
        assert_eq!(
            reply(&cancel(&mut w)),
            DeviceReply::Revoked { devices: 1 },
            "{label}"
        );
    }
    // the clock
    let before_all = w.device(n.id);
    match when {
        When::NotElapsed => {
            let tick = w.sweep(hold_end - 1, 50);
            assert_eq!(tick.reply.activated, 0, "{label}");
        }
        When::ElapsedNotTicked => {
            // the clock jumped a day beyond the hold: no command but the tick may release anything
            let late = hold_end + DAY;
            let bobs = w.active_device(bob);
            let blob = SealedBlob::new(vec![1]).unwrap();
            w.run(
                late,
                DeviceCmd::PushSet {
                    device: approver,
                    caller: approver,
                    sealed: blob,
                },
            );
            w.run(
                late,
                DeviceCmd::P2pSet {
                    device: approver,
                    caller: approver,
                    id: [3; 32],
                },
            );
            w.run(
                late,
                DeviceCmd::RevokeCredential {
                    account,
                    nonce: azlin_regbase::CredentialNonce::from_bytes([9; 16]),
                    expires: at(late),
                    by: RevokedBy::Operator,
                },
            );
            w.run(
                late,
                DeviceCmd::WipeRequest {
                    account,
                    device: bobs,
                    by: WipeBy::Admin {
                        member: w.owner,
                        in_scope: true,
                    },
                },
            );
            let other = new_device(2);
            w.begin(bob, &other);
            // a repeated begin of the pending device itself, and its claim of a first token
            w.begin(alice, &n);
            w.run(
                late,
                DeviceCmd::EnrollFinish {
                    account,
                    device: n.id,
                    proof: n.proof(&account, 1),
                    family: azlin_regbase::FamilyId::from_bytes([7; 16]),
                    new_hash: crate::testkit::TestToken::from_bytes([7; 32]).hash,
                },
            );
            assert_eq!(
                w.device(n.id),
                before_all,
                "{label}: no command but the tick changes the device"
            );
        }
        When::ElapsedAndTicked => {
            let tick = w.sweep(hold_end, 50);
            let expect_activated = usize::from(!vetoed && !matches!(path, Path::Own));
            assert_eq!(tick.reply.activated, expect_activated, "{label}");
        }
    }
    let got = wraps_releasable(&w.f.reg, &n.id).unwrap();
    let expected = if vetoed {
        Releasable::Never
    } else if matches!(path, Path::Own) || matches!(when, When::ElapsedAndTicked) {
        Releasable::Yes
    } else {
        Releasable::Not {
            until: Some(at(hold_end)),
        }
    };
    assert_eq!(got, expected, "{label}");
    // a vetoed device is never active, whatever the clock does afterwards
    if vetoed {
        let tick = w.sweep(hold_end + 10 * DAY, 50);
        assert_eq!(tick.reply.activated, 0, "{label}");
        assert_eq!(
            wraps_releasable(&w.f.reg, &n.id).unwrap(),
            Releasable::Never,
            "{label}"
        );
        assert_eq!(w.device(n.id).state, DeviceState::Revoked, "{label}");
    }
}

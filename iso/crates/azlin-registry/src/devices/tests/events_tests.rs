//! S9C-18 (events and audiences) and S9C-22 (no address and no free text): planning/architecture.md
//! section 5.13 (events, "Security events reach every device of the member"), section 5.15 R1 and R3.

use azlin_keys::ChainSeq;
use azlin_regbase::{DeviceId, MemberId, SealedBlob, SmallText};

use crate::apply::Applied;
use crate::columns::{ColumnKind, TimeKind, REGISTRY_COLUMNS};
use crate::devices::{Canceller, DeviceCmd, DeviceOutcome, DeviceRemoveFacts, RevokedBy, WipeBy};
use crate::events::{Audience, EventKind, EventSubject, LogSubject};
use crate::rows::{DeviceState, EnrolledBy, RevokeReason};
use crate::store::Change;
use crate::testkit::TestToken;

use super::support::*;

/// The events of an `Applied` as (kind, subject, audience).
fn triples<R>(applied: &Applied<R>) -> Vec<(EventKind, EventSubject, Audience)> {
    applied
        .events
        .iter()
        .map(|e| (e.kind, e.subject.clone(), e.audience))
        .collect()
}

/// A `log_appended` event of the team log's op word for a device: the entry `seq`.
fn team_log(
    seq: u64,
    op: &str,
    device: DeviceId,
    member: MemberId,
) -> (EventKind, EventSubject, Audience) {
    (
        EventKind::LogAppended,
        EventSubject::TeamLog {
            seq: ChainSeq::new(seq),
            op: SmallText::new(op).unwrap(),
            subject: LogSubject::Device(device),
        },
        Audience::AdminsAndMemberDevices(member),
    )
}

/// The two `revoked` events of a revoked device.
fn revoked_pair(device: DeviceId, member: MemberId) -> Vec<(EventKind, EventSubject, Audience)> {
    vec![
        (
            EventKind::Revoked,
            EventSubject::Device(device),
            Audience::AdminsAndMemberDevices(member),
        ),
        (
            EventKind::Revoked,
            EventSubject::Device(device),
            Audience::Device(device),
        ),
    ]
}

/// S9C-18 `events_and_audiences`: for each transition the exact list of events (kind, subject,
/// audience); no event for a refusal or a no-op; `log_appended` only for `device_add` (an approval) and
/// `device_remove`.
#[test]
fn s9c_18_events_and_audiences() {
    let mut w = World::business();
    let (account, alice, bob, owner) = (w.account, w.alice, w.bob, w.owner);
    let bobs = w.devices_of(bob);
    let (b1, b2) = (bobs[0].device, bobs[1].device);
    let approver = w.active_device(alice);
    let mut all: Vec<(&'static str, Applied<DeviceOutcome>)> = Vec::new();

    // a begin is silent
    let own = new_device(1);
    let applied = w.begin(alice, &own);
    assert!(triples(&applied).is_empty());
    all.push(("begin", applied));
    // an own-device approval: log_appended (device_add) to the admins and the person's devices
    let applied = w.run(
        NOW,
        DeviceCmd::EnrollApprove(w.own_facts(alice, &own, Some(approver))),
    );
    assert_eq!(
        triples(&applied),
        vec![team_log(50, "device_add", own.id, alice)]
    );
    all.push(("approve own", applied));
    // the first token: silent
    let applied = w.run(
        NOW,
        DeviceCmd::EnrollFinish {
            account,
            device: own.id,
            proof: own.proof(&account, 1),
            family: azlin_regbase::FamilyId::from_bytes([1; 16]),
            new_hash: TestToken::from_bytes([1; 32]).hash,
        },
    );
    assert!(triples(&applied).is_empty());
    all.push(("finish", applied));
    // quorum and recovery approvals: the same notice
    for (seed, path) in [(2u8, EnrolledBy::Quorum), (3u8, EnrolledBy::RecoveryCode)] {
        let n = new_device(seed);
        w.begin(alice, &n);
        let facts = crate::devices::DeviceAddFacts {
            path,
            quorum_met: true,
            ..w.own_facts(alice, &n, None)
        };
        let applied = w.run(NOW, DeviceCmd::EnrollApprove(facts));
        assert_eq!(
            triples(&applied),
            vec![team_log(50, "device_add", n.id, alice)]
        );
        all.push(("approve hold", applied));
    }
    // the tick: silent, for the end of a hold and for an expiry
    let applied = w.sweep(NOW + HOLD, 50);
    assert_eq!(applied.reply.activated, 2);
    assert!(triples(&applied).is_empty() && applied.effects.is_empty());
    // a cancel: revoked to the admins and the person's devices, and to the device
    let c = new_device(4);
    w.begin(alice, &c);
    let applied = w.run(
        NOW,
        DeviceCmd::EnrollCancel {
            account,
            device: c.id,
            by: Canceller::Admin(owner),
        },
    );
    assert_eq!(triples(&applied), pair_triples(c.id, alice));
    all.push(("cancel", applied));
    // a removal: log_appended (device_remove), then the pair
    let applied = w.run(
        NOW,
        DeviceCmd::Remove(DeviceRemoveFacts {
            account,
            device: b2,
            signer: b1,
            quorum_met: false,
            entry_seq: ChainSeq::new(5),
            entry_hash: [5; 32],
        }),
    );
    let mut expected = vec![team_log(5, "device_remove", b2, bob)];
    expected.extend(revoked_pair(b2, bob));
    assert_eq!(triples(&applied), expected);
    all.push(("remove", applied));
    // a wipe: wipe_requested to the device only
    let applied = w.run(
        NOW,
        DeviceCmd::WipeRequest {
            account,
            device: b1,
            by: WipeBy::Admin {
                member: owner,
                in_scope: true,
            },
        },
    );
    assert_eq!(
        triples(&applied),
        vec![(
            EventKind::WipeRequested,
            EventSubject::Device(b1),
            Audience::Device(b1)
        )]
    );
    all.push(("wipe", applied));
    // push, p2p, a credential: silent
    let applied = w.run(
        NOW,
        DeviceCmd::PushSet {
            device: b1,
            caller: b1,
            sealed: SealedBlob::new(vec![1]).unwrap(),
        },
    );
    assert!(triples(&applied).is_empty());
    all.push(("push", applied));
    let applied = w.run(
        NOW,
        DeviceCmd::P2pSet {
            device: b1,
            caller: b1,
            id: [1; 32],
        },
    );
    assert!(triples(&applied).is_empty());
    all.push(("p2p", applied));
    let applied = w.run(
        NOW,
        DeviceCmd::RevokeCredential {
            account,
            nonce: azlin_regbase::CredentialNonce::from_bytes([1; 16]),
            expires: at(NOW),
            by: RevokedBy::Operator,
        },
    );
    assert!(triples(&applied).is_empty());
    all.push(("credential", applied));
    // a lockdown by the person's device: the pair of every device it revokes, in id order
    let mut others: Vec<DeviceId> = w
        .devices_of(alice)
        .into_iter()
        .filter(|row| row.state != DeviceState::Revoked && row.device != approver)
        .map(|row| row.device)
        .collect();
    others.sort();
    assert!(!others.is_empty());
    let applied = w.run(
        NOW,
        DeviceCmd::Lockdown {
            account,
            member: alice,
            caller: approver,
            new_hash: TestToken::from_bytes([2; 32]).hash,
        },
    );
    let mut expected = Vec::new();
    for d in &others {
        expected.extend(revoked_pair(*d, alice));
    }
    assert_eq!(triples(&applied), expected);
    all.push(("lockdown", applied));
    // a member's removal: once per device to the device, once to the admins
    let applied = w.run(
        NOW,
        DeviceCmd::RevokeMember {
            account,
            member: bob,
            reason: RevokeReason::MemberRemoved,
        },
    );
    let t = triples(&applied);
    assert_eq!(
        t.last().unwrap(),
        &(
            EventKind::Revoked,
            EventSubject::Member(bob),
            Audience::AccountAdmins
        )
    );
    assert!(t[..t.len() - 1]
        .iter()
        .all(|(kind, subject, audience)| *kind == EventKind::Revoked
            && matches!((subject, audience), (EventSubject::Device(d), Audience::Device(a)) if d == a)));
    all.push(("revoke member", applied));

    // refusals and no-ops tell nobody
    let refused = [
        w.run(
            NOW,
            DeviceCmd::EnrollCancel {
                account,
                device: own.id,
                by: Canceller::Admin(owner),
            },
        ),
        w.run(
            NOW,
            DeviceCmd::EnrollCancel {
                account,
                device: c.id,
                by: Canceller::Admin(owner),
            },
        ),
        w.run(
            NOW,
            DeviceCmd::WipeRequest {
                account,
                device: b1,
                by: WipeBy::Admin {
                    member: owner,
                    in_scope: true,
                },
            },
        ),
        w.run(
            NOW,
            DeviceCmd::PushSet {
                device: b1,
                caller: approver,
                sealed: SealedBlob::new(vec![2]).unwrap(),
            },
        ),
        w.begin(alice, &own),
        w.run(
            NOW,
            DeviceCmd::RevokeMember {
                account,
                member: bob,
                reason: RevokeReason::MemberRemoved,
            },
        ),
    ];
    for (i, applied) in refused.iter().enumerate() {
        assert!(
            applied.events.is_empty() && applied.effects.is_empty(),
            "refusal or no-op {i} told somebody: {applied:?}"
        );
    }
    // log_appended is only for approvals (device_add) and removals (device_remove)
    for (label, applied) in &all {
        for event in &applied.events {
            if event.kind == EventKind::LogAppended {
                assert!(
                    *label == "approve own" || *label == "approve hold" || *label == "remove",
                    "{label}: a log_appended that is no approval and no removal"
                );
                match &event.subject {
                    EventSubject::TeamLog { op, .. } => {
                        assert!(["device_add", "device_remove"].contains(&op.as_str()))
                    }
                    other => panic!("{label}: {other:?}"),
                }
            }
        }
    }
}

/// The events of a cancel: the pair of the device.
fn pair_triples(device: DeviceId, member: MemberId) -> Vec<(EventKind, EventSubject, Audience)> {
    revoked_pair(device, member)
}

/// S9C-22 `no_address_and_no_free_text` (R1, R3): the columns of the tables this module writes hold
/// ids, keys, hashes, sealed blobs, words, counts, flags and times (the one exact time is `hold_until`);
/// the rows it writes have exact times only in `hold_until`, day starts elsewhere, bounded sealed
/// blobs, and the `detail` of every log line is a word of the closed lists of enrollment paths and
/// revocation reasons.
#[test]
fn s9c_22_no_address_and_no_free_text() {
    let tables = [
        "reg_device",
        "reg_family",
        "reg_revocation",
        "reg_account_log",
    ];
    let mut exact = Vec::new();
    for column in REGISTRY_COLUMNS
        .iter()
        .filter(|c| tables.contains(&c.table))
    {
        assert!(
            matches!(
                column.holds,
                ColumnKind::Id
                    | ColumnKind::Key
                    | ColumnKind::Hash
                    | ColumnKind::Sealed
                    | ColumnKind::Word
                    | ColumnKind::Count
                    | ColumnKind::Flag
                    | ColumnKind::Time
            ),
            "{}.{} holds {:?}",
            column.table,
            column.name,
            column.holds
        );
        for part in column.name.split('_') {
            assert!(
                !["ip", "addr", "address", "host", "url", "email", "text"].contains(&part),
                "{}.{} looks like an address or free text",
                column.table,
                column.name
            );
        }
        if column.time == TimeKind::Exact {
            exact.push((column.table, column.name));
        }
    }
    assert_eq!(exact, vec![("reg_device", "hold_until")]);

    // a run that writes every kind of row
    let mut w = World::business();
    let (account, alice, bob, owner) = (w.account, w.alice, w.bob, w.owner);
    let approver = w.active_device(alice);
    let mut writes: Vec<(u64, Vec<Change>)> = Vec::new();
    let mut run = |w: &mut World, unix: u64, cmd: DeviceCmd| {
        let applied = w.run(unix, cmd);
        writes.push((unix, applied.changes.clone()));
        applied
    };
    let own = new_device(1);
    let begin = w.begin_cmd(alice, &own);
    run(&mut w, NOW, begin);
    let facts = w.own_facts(alice, &own, Some(approver));
    run(&mut w, NOW, DeviceCmd::EnrollApprove(facts));
    for (seed, path) in [(2u8, EnrolledBy::Quorum), (3u8, EnrolledBy::RecoveryCode)] {
        let n = new_device(seed);
        let begin = w.begin_cmd(alice, &n);
        run(&mut w, NOW + 100, begin);
        let facts = crate::devices::DeviceAddFacts {
            path,
            quorum_met: true,
            ..w.own_facts(alice, &n, None)
        };
        run(&mut w, NOW + 100, DeviceCmd::EnrollApprove(facts));
    }
    let c = new_device(4);
    let begin = w.begin_cmd(alice, &c);
    run(&mut w, NOW + 200, begin);
    run(
        &mut w,
        NOW + 200,
        DeviceCmd::EnrollCancel {
            account,
            device: c.id,
            by: Canceller::Admin(owner),
        },
    );
    let bobs = w.devices_of(bob);
    run(
        &mut w,
        NOW + 300,
        DeviceCmd::PushSet {
            device: bobs[0].device,
            caller: bobs[0].device,
            sealed: SealedBlob::new(vec![0; 512]).unwrap(),
        },
    );
    run(
        &mut w,
        NOW + 300,
        DeviceCmd::P2pSet {
            device: bobs[0].device,
            caller: bobs[0].device,
            id: [9; 32],
        },
    );
    run(
        &mut w,
        NOW + 300,
        DeviceCmd::WipeRequest {
            account,
            device: bobs[1].device,
            by: WipeBy::OtherDevice(bobs[0].device),
        },
    );
    run(
        &mut w,
        NOW + 300,
        DeviceCmd::RevokeCredential {
            account,
            nonce: azlin_regbase::CredentialNonce::from_bytes([3; 16]),
            expires: at(NOW + 7_000),
            by: RevokedBy::Operator,
        },
    );
    run(
        &mut w,
        NOW + 400,
        DeviceCmd::Lockdown {
            account,
            member: alice,
            caller: approver,
            new_hash: TestToken::from_bytes([3; 32]).hash,
        },
    );
    run(
        &mut w,
        NOW + 500,
        DeviceCmd::RevokeMember {
            account,
            member: bob,
            reason: RevokeReason::Operator,
        },
    );
    // the words a detail may be
    let mut words: Vec<&str> = EnrolledBy::VARIANTS.iter().map(|p| p.as_str()).collect();
    words.extend(RevokeReason::VARIANTS.iter().map(|r| r.as_str()));
    let mut lines = 0;
    for (unix, changes) in &writes {
        for change in changes {
            match change {
                Change::AppendLog(line) => {
                    lines += 1;
                    assert!(line.detail.is_word(), "{:?}", line.detail);
                    assert!(
                        words.contains(&line.detail.as_str()),
                        "the detail {:?} is no word of the closed lists",
                        line.detail
                    );
                }
                Change::PutDevice(row) => {
                    assert!(
                        row.hold_until.is_none() || row.hold_until == Some(at(NOW + 100 + HOLD)),
                        "the one exact time is the hold's end: {row:?}"
                    );
                    assert_eq!(row.last_seen.start().as_secs() % DAY, 0);
                    if let Some(day) = row.wipe_requested_at {
                        assert_eq!(day.start().as_secs() % DAY, 0);
                    }
                    for blob in [&row.label_sealed, &row.push_sealed].into_iter().flatten() {
                        assert!(blob.len() <= 512);
                    }
                }
                Change::PutFamily(row) => {
                    for day in [
                        Some(row.created_at),
                        Some(row.rotated_at),
                        Some(row.last_used),
                        row.revoked_at,
                    ]
                    .into_iter()
                    .flatten()
                    {
                        assert_eq!(day.start().as_secs() % DAY, 0, "at {unix}");
                    }
                }
                Change::PutRevocation(row) => {
                    assert_eq!(row.at.start().as_secs() % DAY, 0);
                    if let Some(day) = row.prune_after {
                        assert_eq!(day.start().as_secs() % DAY, 0);
                    }
                }
                other => panic!("unexpected write {other:?}"),
            }
        }
    }
    assert!(lines >= 6, "the run wrote {lines} log lines");
    // the closed words fit a SmallText and are words
    for word in &words {
        assert!(SmallText::new(word).unwrap().is_word(), "{word}");
    }
    // and the two operation words of the notices are the words of the log actions
    assert_eq!(crate::rows::LogAction::DeviceAdd.as_str(), "device_add");
    assert_eq!(
        crate::rows::LogAction::DeviceRemove.as_str(),
        "device_remove"
    );
}

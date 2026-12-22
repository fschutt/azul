//! S9C-19 (the apply is deterministic and pure), S9C-20 (a store failure is an error) and S9C-24
//! (the refusals are named in 2.5): the plumbing every command shares (planning/architecture.md
//! section 1.4 rules 1, 3 and 11, section 2.5).

use azlin_keys::ChainSeq;
use azlin_regbase::{CredentialNonce, DeviceId, FamilyId, SealedBlob};

use crate::apply::{refusal_defects, ApplyCtx, Refusal};
use crate::devices::{
    apply_device, sweep_holds, sweep_revocations, wraps_releasable, Canceller, DeviceAddFacts,
    DeviceCmd, DeviceKeys, DeviceOutcome, DeviceRefusal, DeviceRemoveFacts, RecoveryEvidence,
    RevokedBy, SweepReport, WipeBy,
};
use crate::digest::registry_digest;
use crate::error::{ApplyError, StoreError};
use crate::rows::{DeviceRow, DeviceState, EnrolledBy, RevokeReason};
use crate::store::{Change, PageLimit, RegistryRead};
use crate::testkit::{CountingRead, FaultyRead, SeededRng};
use crate::Applied;

use super::support::*;

/// One step of the generated sequence: a device command or a sweep.
#[derive(Clone, Debug)]
enum Step {
    Cmd(DeviceCmd),
    Holds(usize),
    Revocations(usize),
}

/// What a step did, for comparison between two registries.
#[derive(Debug, PartialEq)]
enum Outcome {
    Cmd(Applied<DeviceOutcome>),
    Holds(Applied<SweepReport>),
    Revocations(Applied<SweepReport>),
}

/// An item of a non-empty slice.
fn pick<T: Copy>(rng: &mut SeededRng, items: &[T]) -> T {
    items[rng.below(items.len() as u64) as usize]
}

/// The next step of the sequence, chosen from the state of the world: most commands are meant to
/// work, some are meant to be refused, so that every kind meets both.
fn random_step(
    rng: &mut SeededRng,
    w: &World,
    pool: &[NewDevice],
    step: u64,
) -> (&'static str, Step) {
    let reg = &w.f.reg;
    let account = w.account;
    let members = [w.owner, w.admin, w.alice, w.bob];
    let all = reg.devices_page(&account, None, PageLimit::MAX).unwrap();
    let any = |rng: &mut SeededRng| pick(rng, &all.iter().map(|d| d.device).collect::<Vec<_>>());
    let active: Vec<&DeviceRow> = all
        .iter()
        .filter(|d| d.state == DeviceState::Active)
        .collect();
    let unapproved: Vec<&DeviceRow> = all
        .iter()
        .filter(|d| d.state == DeviceState::Pending && d.hold_until.is_none())
        .collect();
    let fresh: Vec<&NewDevice> = pool
        .iter()
        .filter(|n| reg.device(&n.id).unwrap().is_none())
        .collect();
    if active.is_empty() {
        // everything was revoked: only the tick has anything to do
        return ("skip", Step::Holds(2));
    }
    let any_active = |rng: &mut SeededRng| active[rng.below(active.len() as u64) as usize].device;
    let new_hash = |rng: &mut SeededRng| crate::testkit::TestToken::new(rng).hash;
    match rng.below(18) {
        0..=2 => {
            let member = pick(rng, &members);
            let n = if fresh.is_empty() || rng.below(6) == 0 {
                &pool[rng.below(pool.len() as u64) as usize]
            } else {
                fresh[rng.below(fresh.len() as u64) as usize]
            };
            let keys = if rng.below(8) == 0 {
                pool[0].keys.clone()
            } else {
                n.keys.clone()
            };
            (
                "begin",
                Step::Cmd(DeviceCmd::EnrollBegin {
                    account,
                    member,
                    device: n.id,
                    keys,
                    label_sealed: if rng.below(2) == 0 {
                        Some(SealedBlob::new(vec![step as u8 + 1]).unwrap())
                    } else {
                        None
                    },
                    evidence: None,
                }),
            )
        }
        3..=5 => {
            let row: DeviceRow = if unapproved.is_empty() || rng.below(8) == 0 {
                all[rng.below(all.len() as u64) as usize].clone()
            } else {
                unapproved[rng.below(unapproved.len() as u64) as usize].clone()
            };
            let path = match rng.below(4) {
                0 | 1 => EnrolledBy::OwnDevice,
                2 => EnrolledBy::Quorum,
                _ => EnrolledBy::RecoveryCode,
            };
            let same_member: Vec<&&DeviceRow> =
                active.iter().filter(|d| d.member == row.member).collect();
            let signer = if rng.below(6) == 0 {
                None
            } else if !same_member.is_empty() && rng.below(5) != 0 {
                Some(same_member[rng.below(same_member.len() as u64) as usize].device)
            } else {
                Some(any_active(rng))
            };
            let keys = if rng.below(10) == 0 {
                pool[0].keys.clone()
            } else {
                DeviceKeys {
                    sign_pub: row.sign_pub,
                    kx_pub: row.kx_pub,
                    pq_pub: row.pq_pub.clone(),
                }
            };
            let facts = DeviceAddFacts {
                account,
                member: if rng.below(10) == 0 {
                    pick(rng, &members)
                } else {
                    row.member
                },
                device: row.device,
                keys,
                path,
                signer,
                quorum_met: rng.below(4) != 0,
                recovery: match rng.below(3) {
                    0 => None,
                    1 => Some(RecoveryEvidence {
                        sso_ok: true,
                        escrow_opened: true,
                    }),
                    _ => Some(RecoveryEvidence {
                        sso_ok: rng.below(2) == 0,
                        escrow_opened: false,
                    }),
                },
                entry_seq: ChainSeq::new(step),
                entry_hash: [step as u8; 32],
            };
            ("approve", Step::Cmd(DeviceCmd::EnrollApprove(facts)))
        }
        6 | 7 => {
            let n = &pool[rng.below(pool.len() as u64) as usize];
            let other = &pool[rng.below(pool.len() as u64) as usize];
            let proof = if rng.below(6) == 0 {
                other.proof(&account, 1)
            } else {
                n.proof(&account, 1)
            };
            (
                "finish",
                Step::Cmd(DeviceCmd::EnrollFinish {
                    account,
                    device: n.id,
                    proof,
                    family: FamilyId::from_bytes([rng.below(6) as u8; 16]),
                    new_hash: new_hash(rng),
                }),
            )
        }
        8 => {
            let device = if unapproved.is_empty() || rng.below(5) == 0 {
                any(rng)
            } else {
                unapproved[rng.below(unapproved.len() as u64) as usize].device
            };
            let by = match rng.below(3) {
                0 => Canceller::Admin(w.owner),
                1 => Canceller::Admin(w.alice),
                _ => Canceller::OwnDevice(any_active(rng)),
            };
            (
                "cancel",
                Step::Cmd(DeviceCmd::EnrollCancel {
                    account,
                    device,
                    by,
                }),
            )
        }
        9 => {
            let device = any(rng);
            let facts = DeviceRemoveFacts {
                account,
                device,
                signer: if rng.below(3) == 0 {
                    any(rng)
                } else {
                    any_active(rng)
                },
                quorum_met: rng.below(3) == 0,
                entry_seq: ChainSeq::new(step),
                entry_hash: [step as u8; 32],
            };
            ("remove", Step::Cmd(DeviceCmd::Remove(facts)))
        }
        10 | 11 => {
            let caller = any_active(rng);
            let member = active
                .iter()
                .find(|d| d.device == caller)
                .map(|d| d.member)
                .unwrap();
            let member = if rng.below(10) == 0 {
                pick(rng, &members)
            } else {
                member
            };
            (
                "lockdown",
                Step::Cmd(DeviceCmd::Lockdown {
                    account,
                    member,
                    caller,
                    new_hash: new_hash(rng),
                }),
            )
        }
        12 => {
            // rare: a member's removal ends most of the registry
            if rng.below(6) != 0 {
                return ("skip", Step::Holds(3));
            }
            let reasons = [RevokeReason::MemberRemoved, RevokeReason::Operator];
            (
                "revoke_member",
                Step::Cmd(DeviceCmd::RevokeMember {
                    account,
                    member: pick(rng, &[w.alice, w.bob]),
                    reason: pick(rng, &reasons),
                }),
            )
        }
        13 => {
            let by = match rng.below(3) {
                0 => RevokedBy::Operator,
                1 => RevokedBy::Admin(pick(rng, &members)),
                _ => RevokedBy::Device(any(rng)),
            };
            (
                "revoke_credential",
                Step::Cmd(DeviceCmd::RevokeCredential {
                    account,
                    nonce: CredentialNonce::from_bytes([rng.below(40) as u8; 16]),
                    expires: at(NOW + step * 5 * 3_600 + rng.below(3 * DAY)),
                    by,
                }),
            )
        }
        14 => {
            let by = match rng.below(3) {
                0 => WipeBy::OtherDevice(any_active(rng)),
                1 => WipeBy::Admin {
                    member: pick(rng, &members),
                    in_scope: rng.below(4) != 0,
                },
                _ => WipeBy::OtherDevice(any(rng)),
            };
            (
                "wipe",
                Step::Cmd(DeviceCmd::WipeRequest {
                    account,
                    device: any(rng),
                    by,
                }),
            )
        }
        15 => {
            let device = if rng.below(5) == 0 {
                any(rng)
            } else {
                any_active(rng)
            };
            let caller = if rng.below(6) == 0 { any(rng) } else { device };
            if rng.below(2) == 0 {
                (
                    "push",
                    Step::Cmd(DeviceCmd::PushSet {
                        device,
                        caller,
                        sealed: SealedBlob::new(vec![rng.below(250) as u8 + 1]).unwrap(),
                    }),
                )
            } else {
                (
                    "p2p",
                    Step::Cmd(DeviceCmd::P2pSet {
                        device,
                        caller,
                        id: [rng.below(4) as u8; 32],
                    }),
                )
            }
        }
        16 => ("sweep_holds", Step::Holds(1 + rng.below(5) as usize)),
        _ => (
            "sweep_revocations",
            Step::Revocations(1 + rng.below(5) as usize),
        ),
    }
}

/// Applies one step to a world at `unix` as the next entry and commits it.
fn apply_step(w: &mut World, unix: u64, step: &Step) -> Outcome {
    match step {
        Step::Cmd(cmd) => Outcome::Cmd(w.run(unix, cmd.clone())),
        Step::Holds(limit) => Outcome::Holds(w.sweep(unix, *limit)),
        Step::Revocations(limit) => {
            w.index += 1;
            let ctx = w.f.ctx(w.index, unix);
            let applied =
                sweep_revocations(&w.f.reg, &ctx, PageLimit::new(*limit).unwrap()).unwrap();
            w.f.commit(&applied).unwrap();
            Outcome::Revocations(applied)
        }
    }
}

/// S9C-19 `apply_is_deterministic_and_pure`: two registries that are fed the same 200 seeded commands
/// (all kinds, valid and invalid) end with the same digest and the same list of outcomes; the
/// commands that were meant to work did work (so the sequence is not a list of refusals).
#[test]
fn s9c_19_apply_is_deterministic_and_pure() {
    let pool: Vec<NewDevice> = (1..=24u8).map(new_device).collect();
    for seed in [3u64, 11, 29] {
        let mut rng = SeededRng::new(seed);
        let mut a = World::business();
        let mut b = World::business();
        assert_eq!(
            registry_digest(&a.f.reg).unwrap(),
            registry_digest(&b.f.reg).unwrap(),
            "the two registries start alike"
        );
        let mut steps: Vec<(u64, Step)> = Vec::new();
        let mut done = 0usize;
        let mut refused = 0usize;
        let mut kinds: std::collections::BTreeMap<&'static str, (usize, usize)> =
            std::collections::BTreeMap::new();
        let mut outcomes_a: Vec<Outcome> = Vec::new();
        for n in 0..200u64 {
            let unix = NOW + n * 5 * 3_600;
            let (kind, step) = random_step(&mut rng, &a, &pool, n);
            let outcome = apply_step(&mut a, unix, &step);
            if let Outcome::Cmd(applied) = &outcome {
                let entry = kinds.entry(kind).or_insert((0, 0));
                match applied.reply {
                    DeviceOutcome::Done(_) => {
                        done += 1;
                        entry.0 += 1;
                    }
                    DeviceOutcome::Refused(_) => {
                        refused += 1;
                        entry.1 += 1;
                    }
                }
            }
            outcomes_a.push(outcome);
            steps.push((unix, step));
        }
        let mut outcomes_b: Vec<Outcome> = Vec::new();
        for (unix, step) in &steps {
            outcomes_b.push(apply_step(&mut b, *unix, step));
        }
        assert_eq!(outcomes_a, outcomes_b, "seed {seed}: the same outcomes");
        assert_eq!(
            registry_digest(&a.f.reg).unwrap(),
            registry_digest(&b.f.reg).unwrap(),
            "seed {seed}: the same state"
        );
        // the sequence did work: about a third of the commands were done, a good share refused
        assert!(
            done >= 15,
            "seed {seed}: only {done} commands were done: {kinds:?}"
        );
        assert!(
            refused >= 10,
            "seed {seed}: only {refused} refusals: {kinds:?}"
        );
        for kind in ["begin", "approve", "lockdown"] {
            let (ok, _) = kinds.get(kind).copied().unwrap_or((0, 0));
            assert!(ok >= 1, "seed {seed}: no {kind} was ever done: {kinds:?}");
        }
        // a push or a p2p id of an active device by itself is done at least once
        let small = kinds.get("push").map(|k| k.0).unwrap_or(0)
            + kinds.get("p2p").map(|k| k.0).unwrap_or(0);
        assert!(
            small >= 1,
            "seed {seed}: no push and no p2p id was ever set: {kinds:?}"
        );
        // the registry is consistent after all of it
        crate::testkit::check_fixture_invariants(&a.f.reg)
            .unwrap_or_else(|why| panic!("seed {seed}: {why}"));
    }
}

/// A probe of the fault test: a command or a read of the module.
#[derive(Clone, Debug)]
enum Probe {
    Cmd(DeviceCmd),
    Holds(usize),
    Revocations(usize),
    Wraps(DeviceId),
}

/// Runs a probe against any view; the result is only whether it failed.
fn run_probe<R: RegistryRead>(view: &R, ctx: &ApplyCtx, probe: &Probe) -> Result<(), ApplyError> {
    match probe {
        Probe::Cmd(cmd) => apply_device(view, ctx, cmd).map(|_| ()),
        Probe::Holds(limit) => sweep_holds(view, ctx, PageLimit::new(*limit).unwrap()).map(|_| ()),
        Probe::Revocations(limit) => {
            sweep_revocations(view, ctx, PageLimit::new(*limit).unwrap()).map(|_| ())
        }
        Probe::Wraps(device) => wraps_releasable(view, device)
            .map(|_| ())
            .map_err(ApplyError::from),
    }
}

/// The scenarios of the fault test: a world and a command that works in it (or is refused after
/// reading), each kind of command at least once.
fn scenarios() -> Vec<(&'static str, World, Probe, bool)> {
    let mut out: Vec<(&'static str, World, Probe, bool)> = Vec::new();

    let w = World::business();
    let n = new_device(1);
    let cmd = w.begin_cmd(w.alice, &n);
    out.push(("begin", w, Probe::Cmd(cmd), true));

    let mut w = World::business();
    w.f.set_account(w.account, |row| row.policy.core.max_devices_per_member = 1);
    let n = new_device(1);
    let cmd = w.begin_cmd(w.alice, &n);
    out.push(("begin refused", w, Probe::Cmd(cmd), false));

    let mut w = World::business();
    let n = new_device(2);
    w.begin(w.alice, &n);
    let signer = w.active_device(w.alice);
    let facts = w.own_facts(w.alice, &n, Some(signer));
    out.push((
        "approve own",
        w,
        Probe::Cmd(DeviceCmd::EnrollApprove(facts)),
        true,
    ));

    let mut w = World::business();
    let n = new_device(3);
    w.begin(w.alice, &n);
    let facts = w.quorum_facts(w.alice, &n);
    out.push((
        "approve quorum",
        w,
        Probe::Cmd(DeviceCmd::EnrollApprove(facts)),
        true,
    ));

    let mut w = World::business();
    let n = new_device(4);
    w.edit_member(w.alice, |row| row.managed = true);
    w.begin(w.alice, &n);
    let facts = w.recovery_facts(
        w.alice,
        &n,
        Some(RecoveryEvidence {
            sso_ok: true,
            escrow_opened: true,
        }),
    );
    out.push((
        "approve recovery",
        w,
        Probe::Cmd(DeviceCmd::EnrollApprove(facts)),
        true,
    ));

    let mut w = World::business();
    let n = new_device(5);
    w.enroll_own(w.alice, &n);
    let cmd = DeviceCmd::EnrollFinish {
        account: w.account,
        device: n.id,
        proof: n.proof(&w.account, 1),
        family: FamilyId::from_bytes([1; 16]),
        new_hash: crate::testkit::TestToken::from_bytes([1; 32]).hash,
    };
    out.push(("finish first", w, Probe::Cmd(cmd), true));

    let mut w = World::business();
    let n = new_device(6);
    w.enroll_own(w.alice, &n);
    let first = DeviceCmd::EnrollFinish {
        account: w.account,
        device: n.id,
        proof: n.proof(&w.account, 1),
        family: FamilyId::from_bytes([1; 16]),
        new_hash: crate::testkit::TestToken::from_bytes([1; 32]).hash,
    };
    w.run(NOW, first);
    let again = DeviceCmd::EnrollFinish {
        account: w.account,
        device: n.id,
        proof: n.proof(&w.account, 2),
        family: FamilyId::from_bytes([2; 16]),
        new_hash: crate::testkit::TestToken::from_bytes([2; 32]).hash,
    };
    out.push(("finish again", w, Probe::Cmd(again), true));

    let mut w = World::business();
    let n = new_device(7);
    w.begin(w.alice, &n);
    let cmd = DeviceCmd::EnrollCancel {
        account: w.account,
        device: n.id,
        by: Canceller::Admin(w.owner),
    };
    out.push(("cancel", w, Probe::Cmd(cmd), true));

    let mut w = World::business();
    let b = w.devices_of(w.bob);
    w.f.add_family(b[1].device).unwrap();
    let facts = DeviceRemoveFacts {
        account: w.account,
        device: b[1].device,
        signer: b[0].device,
        quorum_met: false,
        entry_seq: ChainSeq::new(9),
        entry_hash: [9; 32],
    };
    out.push(("remove", w, Probe::Cmd(DeviceCmd::Remove(facts)), true));

    let mut w = World::business();
    let b = w.devices_of(w.bob);
    w.f.add_family(b[0].device).unwrap();
    w.f.add_family(b[1].device).unwrap();
    let cmd = DeviceCmd::Lockdown {
        account: w.account,
        member: w.bob,
        caller: b[0].device,
        new_hash: crate::testkit::TestToken::from_bytes([3; 32]).hash,
    };
    out.push(("lockdown", w, Probe::Cmd(cmd), true));

    let mut w = World::business();
    let b = w.devices_of(w.bob);
    w.f.add_family(b[0].device).unwrap();
    let cmd = DeviceCmd::RevokeMember {
        account: w.account,
        member: w.bob,
        reason: RevokeReason::MemberRemoved,
    };
    out.push(("revoke member", w, Probe::Cmd(cmd), true));

    let w = World::business();
    let cmd = DeviceCmd::RevokeCredential {
        account: w.account,
        nonce: CredentialNonce::from_bytes([1; 16]),
        expires: at(NOW + 3_600),
        by: RevokedBy::Admin(w.owner),
    };
    out.push(("revoke credential", w, Probe::Cmd(cmd), true));

    let w = World::business();
    let b = w.devices_of(w.bob);
    let cmd = DeviceCmd::WipeRequest {
        account: w.account,
        device: b[1].device,
        by: WipeBy::OtherDevice(b[0].device),
    };
    out.push(("wipe", w, Probe::Cmd(cmd), true));

    let w = World::business();
    let b = w.devices_of(w.bob);
    let cmd = DeviceCmd::PushSet {
        device: b[0].device,
        caller: b[0].device,
        sealed: SealedBlob::new(vec![1, 2]).unwrap(),
    };
    out.push(("push", w, Probe::Cmd(cmd), true));

    let w = World::business();
    let b = w.devices_of(w.bob);
    let cmd = DeviceCmd::P2pSet {
        device: b[0].device,
        caller: b[0].device,
        id: [4; 32],
    };
    out.push(("p2p", w, Probe::Cmd(cmd), true));

    // a sweep with a hold that is over and a begin nobody approved
    let mut w = World::business();
    w.f.pending_device(w.account, w.alice, at(NOW - 10));
    let stale = w.f.add_device(w.account, w.bob, DeviceState::Pending);
    let mut row = w.device(stale);
    row.last_seen = day(NOW).minus_days(azlin_keys::Span::days(9)).unwrap();
    w.f.reg.seed(&[Change::PutDevice(row)]);
    out.push(("sweep holds", w, Probe::Holds(10), true));

    let mut w = World::business();
    w.run(
        NOW,
        DeviceCmd::RevokeCredential {
            account: w.account,
            nonce: CredentialNonce::from_bytes([8; 16]),
            expires: at(NOW - 3 * DAY),
            by: RevokedBy::Operator,
        },
    );
    out.push(("sweep revocations", w, Probe::Revocations(10), true));

    let w = World::business();
    let active = w.active_device(w.alice);
    out.push(("wraps", w, Probe::Wraps(active), true));
    out
}

/// S9C-20 `a_store_failure_is_an_error` [M] (QUALITY rule 4): a store that fails its n-th read, for
/// every n a command makes, answers `Err(ApplyError::Store(_))`: never a refusal, never a changed
/// row, never an absent row read in its place.
#[test]
fn s9c_20_a_store_failure_is_an_error() {
    for (name, world, probe, works) in scenarios() {
        let unix = NOW + 600;
        let ctx = world.f.ctx(world.index + 1, unix);
        if works {
            if let Probe::Cmd(cmd) = &probe {
                let applied = apply_device(&world.f.reg, &ctx, cmd).unwrap();
                assert!(
                    matches!(applied.reply, DeviceOutcome::Done(_)) && !applied.changes.is_empty(),
                    "{name}: the scenario must be a command that works: {applied:?}"
                );
            }
        }
        let counting = CountingRead::new(&world.f.reg);
        run_probe(&counting, &ctx, &probe).unwrap();
        let reads = counting.total();
        assert!(reads >= 1, "{name}: the scenario reads nothing");
        for nth in 1..=reads {
            let faulty = FaultyRead::new(&world.f.reg, nth);
            match run_probe(&faulty, &ctx, &probe) {
                Err(ApplyError::Store(StoreError::Unavailable)) => {}
                other => panic!(
                    "{name}: the failure of read {nth} of {reads} was not surfaced as a store error: {other:?}"
                ),
            }
        }
    }
}

/// The code and the reason word every refusal is meant to have, restated here from the brief (a new
/// variant without a row does not compile: the match has no wildcard arm).
fn expected(refusal: &DeviceRefusal) -> (&'static str, &'static str) {
    match refusal {
        DeviceRefusal::NotYourDevice => ("forbidden", "not_your_device"),
        DeviceRefusal::RecoveryEvidence => ("forbidden", "recovery_evidence"),
        DeviceRefusal::NotActive => ("forbidden", "not_active"),
        DeviceRefusal::DevicesFull => ("quota_exceeded", "devices_full"),
        DeviceRefusal::TooManyPending => ("retry_after", "too_many_pending"),
        DeviceRefusal::DevicePending { .. } => ("retry_after", "device_pending"),
        DeviceRefusal::DeviceExists => ("conflict", "device_exists"),
        DeviceRefusal::NoSuchDevice => ("not_found", "no_such_device"),
        DeviceRefusal::CredentialsRevoked => ("revoked", "credentials_revoked"),
        DeviceRefusal::AlreadyAnswered => ("conflict", "already_answered"),
        DeviceRefusal::NoSuchAccount => ("not_found", "no_such_account"),
        DeviceRefusal::NoSuchMember => ("not_found", "no_such_member"),
        DeviceRefusal::MemberNotActive => ("forbidden", "member_not_active"),
        DeviceRefusal::NotAPerson => ("forbidden", "not_a_person"),
        DeviceRefusal::QuorumNotMet => ("forbidden", "quorum_not_met"),
        DeviceRefusal::ApprovalNotAllowed => ("forbidden", "approval_not_allowed"),
        DeviceRefusal::BadProof => ("forbidden", "bad_proof"),
        DeviceRefusal::KeysDiffer => ("forbidden", "keys_differ"),
        DeviceRefusal::FamilyExists => ("conflict", "family_exists"),
    }
}

/// Every refusal, with a payload where the variant has one.
fn every_refusal() -> Vec<DeviceRefusal> {
    vec![
        DeviceRefusal::NotYourDevice,
        DeviceRefusal::RecoveryEvidence,
        DeviceRefusal::NotActive,
        DeviceRefusal::DevicesFull,
        DeviceRefusal::TooManyPending,
        DeviceRefusal::DevicePending { hold_until: None },
        DeviceRefusal::DevicePending {
            hold_until: Some(at(NOW)),
        },
        DeviceRefusal::DeviceExists,
        DeviceRefusal::NoSuchDevice,
        DeviceRefusal::CredentialsRevoked,
        DeviceRefusal::AlreadyAnswered,
        DeviceRefusal::NoSuchAccount,
        DeviceRefusal::NoSuchMember,
        DeviceRefusal::MemberNotActive,
        DeviceRefusal::NotAPerson,
        DeviceRefusal::QuorumNotMet,
        DeviceRefusal::ApprovalNotAllowed,
        DeviceRefusal::BadProof,
        DeviceRefusal::KeysDiffer,
        DeviceRefusal::FamilyExists,
    ]
}

/// The statuses of the plan's table of section 2.5, with their names.
fn plan_status_names(tables: &str) -> Vec<String> {
    let sec = table_block(tables, "### 2.5 table: the status codes");
    table_rows(&sec, "| Status | Class |")
        .iter()
        .flat_map(|row| backticked_words(&row[0]))
        .collect()
}

/// S9C-24 `refusals_are_named_in_2_5`: each `DeviceRefusal` has a code that is a row of the status
/// table of section 2.5 (read from the plan, and well-formed by the registry's own check) and a unique
/// reason word; the words the brief lists are there with the codes the brief gives.
#[test]
fn s9c_24_refusals_are_named_in_2_5() {
    let plan_names = tables().map(|tables| plan_status_names(&tables));
    let mut seen: std::collections::BTreeMap<&'static str, &DeviceRefusal> =
        std::collections::BTreeMap::new();
    let refusals = every_refusal();
    for refusal in &refusals {
        let defects = refusal_defects(refusal);
        assert!(defects.is_empty(), "{refusal:?}: {defects:?}");
        let (code, reason) = expected(refusal);
        assert_eq!(refusal.code().name(), code, "{refusal:?}");
        assert_eq!(refusal.reason(), reason, "{refusal:?}");
        assert!(
            refusal.spent_nothing(),
            "{refusal:?}: a refusal spends nothing"
        );
        if let Some(names) = &plan_names {
            assert!(
                names.iter().any(|name| name == code),
                "{refusal:?}: {code} is no status of the table of section 2.5 ({names:?})"
            );
        }
        // two variants never share a word; the one with a payload shares its word with itself only
        match seen.get(reason) {
            Some(first) => assert!(
                std::mem::discriminant(*first) == std::mem::discriminant(refusal),
                "the word {reason} names two refusals: {first:?} and {refusal:?}"
            ),
            None => {
                seen.insert(reason, refusal);
            }
        }
    }
    // the words of the brief's section 4 list
    for word in [
        "not_your_device",
        "recovery_evidence",
        "not_active",
        "devices_full",
        "too_many_pending",
        "device_pending",
        "device_exists",
        "no_such_device",
        "credentials_revoked",
        "already_answered",
    ] {
        assert!(seen.contains_key(word), "{word} is missing");
    }
    assert_eq!(
        seen.len(),
        19,
        "the number of refusals changed: update the table"
    );
}

/// A dry run (an `Overlay` over the registry) answers what the commit would: the leader's scratch
/// transaction sees a batch's earlier entries (planning/architecture.md section 2.4).
#[test]
fn s9c_19_a_dry_run_over_an_overlay_sees_the_earlier_entries() {
    let w = World::business();
    let n = new_device(61);
    let mut overlay = crate::store::Overlay::new(&w.f.reg);
    let ctx = w.f.ctx(1, NOW);
    let begin = w.begin_cmd(w.alice, &n);
    let first = apply_device(&overlay, &ctx, &begin).unwrap();
    overlay.push(&first.changes);
    let signer = w.active_device(w.alice);
    let approve = DeviceCmd::EnrollApprove(w.own_facts(w.alice, &n, Some(signer)));
    let ctx2 = w.f.ctx(2, NOW);
    let second = apply_device(&overlay, &ctx2, &approve).unwrap();
    assert!(matches!(
        second.reply,
        DeviceOutcome::Done(crate::devices::DeviceReply::Enrolled { hold_until: None })
    ));
    // the registry itself was never written
    assert!(w.f.reg.device(&n.id).unwrap().is_none());
}

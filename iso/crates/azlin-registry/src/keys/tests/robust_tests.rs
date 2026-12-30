//! S9F-15, S9F-16 and what holds over a long time: every voter comes to the same registry, a read that
//! fails is an error and never "there is nothing", a damaged registry is named as such, and the rows stay
//! few (planning/architecture.md section 1.4 rule 10 "every error has one class").

use std::collections::BTreeSet;
use std::fmt::Debug;

use azlin_regbase::{DocumentKey, LeaderTime, LogIndex, SignerId};

use super::support::*;
use crate::apply::{refusal_defects, ApplyCtx, Refusal, Sure};
use crate::digest::registry_digest;
use crate::error::{ApplyError, StoreError};
use crate::keys::{
    apply_key, credential_key_standing, identity_command, key_status, make_credential_key,
    open_identity, open_live, plan_rotation, reseal_command, sweep_keys, try_waiting_key, KeyCmd,
    KeyError, KeyOutcome, KeyRefusal, PlanError, KEY_ROWS_KEPT,
};
use crate::rows::{KeyFailure, KeyKind, KeyState};
use crate::store::{Change, MemRegistry, Overlay, RegistryRead, RegistryStore};
use crate::testkit::{end_group_key, CountingRead, FaultyRead, SeededEntropy, SeededRng};

// ---- S9F-15 ----------------------------------------------------------------------------------

/// One thing that happens to the registry.
enum Step {
    Command(KeyCmd),
    Tick,
    Voters(&'static [u64]),
    /// The operator says that this key is over.
    Over(SignerId),
}

/// The next thing: a command that fits the moment, or one that does not.
fn next_step(world: &mut World, rng: &mut SeededRng, now: LeaderTime) -> Step {
    let given = world.pins.pin(KeyKind::Credential).given_out().get();
    let epoch = e((given + 1).saturating_sub(rng.below(4) as u32));
    let plan = world.plan(now);
    let (holder, pinned) = (world.holder(), world.pinned());
    Step::Command(match rng.below(12) {
        0 => {
            let lists: [&[u64]; 4] = [&[1, 2, 3], &[1, 2], &[1, 2, 4], &[1, 2, 3, 4, 5]];
            return Step::Voters(lists[rng.below(4) as usize]);
        }
        1 => return Step::Tick,
        2 | 3 if plan.stage.is_some() => world.new_key(now),
        2..=5 => {
            let (reg, ent) = (&world.reg, &mut world.ent);
            try_waiting_key(reg, &holder, GROUP, &pinned, now, ent)
                .unwrap_or(KeyCmd::Activate { epoch })
        }
        6 => KeyCmd::Activate { epoch },
        7 => match plan.reseal.first() {
            Some(missing) => {
                let (reg, ent) = (&world.reg, &mut world.ent);
                reseal_command(reg, &holder, GROUP, *missing, &pinned, ent).unwrap()
            }
            None => KeyCmd::Retire { epoch },
        },
        8 => KeyCmd::ProbeFailed {
            epoch,
            why: KeyFailure::ProbeTimedOut,
        },
        9 => KeyCmd::Retire { epoch },
        10 => return Step::Over(world.key_id(KeyKind::Credential, epoch.get())),
        _ => {
            let last = world.pins.pin(KeyKind::Identity).given_out().get();
            let key = 1 + rng.below(4) as u8;
            world.identity(key, last + rng.below(2) as u32)
        }
    })
}

/// S9F-15: 500 things happen to a group, commands that fit and commands that do not, changes of the voters
/// and ticks. A second voter applies the same log to its own copy, through the scratch layer a batch uses.
/// Every answer is the same, every change is the same, and so is the registry at the end.
#[test]
fn s9f_15_apply_is_deterministic_and_pure() {
    let mut first = World::founded(&[1, 2, 3]);
    first.name_identities(&[1, 2, 3, 4]);
    let mut second = first.reg.clone();
    let mut rng = SeededRng::new(0x9f15_0001);
    let mut hours = 0;
    let mut seen = [0u32; 3];
    let mut ended = 0u32;
    for number in 1..=500u64 {
        hours += rng.below(20);
        let now = at(0, hours * 3_600);
        match next_step(&mut first, &mut rng, now) {
            Step::Voters(numbers) => {
                first.set_voters(numbers);
                let change = Change::PutVoters(voters(numbers));
                second.commit(&[change]).unwrap();
            }
            Step::Tick => {
                let retired = first.sweep(now);
                let ctx = ApplyCtx::new(GROUP, LogIndex::new(number), now, Sure::Agreed);
                let applied = sweep_keys(&Overlay::new(&second), &ctx).unwrap();
                assert_eq!(applied.reply, retired);
                second.commit(&applied.changes).unwrap();
            }
            Step::Over(key) => {
                let applied = first.revoke_applied(key, now);
                let ctx = ApplyCtx::new(GROUP, LogIndex::new(number), now, Sure::Agreed);
                let there = end_group_key(&Overlay::new(&second), &ctx, key).unwrap();
                assert_eq!(there, applied, "{key:?}");
                second.commit(&there.changes).unwrap();
                ended += u32::from(!there.changes.is_empty());
            }
            Step::Command(cmd) => {
                let applied = first.applied(&cmd, now);
                // The number of the entry is another one on purpose: no key depends on it.
                let ctx = ApplyCtx::new(GROUP, LogIndex::new(number), now, Sure::Agreed);
                let there = apply_key(&Overlay::new(&second), &ctx, &cmd).unwrap();
                assert_eq!(there, applied, "{cmd:?}");
                second.commit(&there.changes).unwrap();
                seen[match applied.reply {
                    KeyOutcome::Done => 0,
                    KeyOutcome::Stale => 1,
                    KeyOutcome::Refused(_) => 2,
                }] += 1;
            }
        }
    }
    assert!(seen.iter().all(|count| *count > 0), "{seen:?}");
    assert!(ended > 0, "no key was revoked");
    assert_eq!(
        registry_digest(&first.reg).unwrap(),
        registry_digest(&second).unwrap()
    );
}

// ---- S9F-16 ----------------------------------------------------------------------------------

/// Runs `ask` over a registry whose n-th read fails, for every n up to the reads of a clean run. Each time
/// the answer has to be the store's failure.
fn every_failed_read_is_named<T: Debug, E: Debug>(
    reg: &MemRegistry,
    what: &str,
    is_the_store: fn(&E) -> bool,
    ask: impl Fn(&dyn RegistryRead) -> Result<T, E>,
) {
    let counting = CountingRead::new(reg);
    let clean = ask(&counting);
    assert!(clean.is_ok(), "{what}: the clean run fails: {clean:?}");
    let reads = counting.total();
    assert!(reads >= 1, "{what}: no read");
    for nth in 1..=reads {
        let answer = ask(&FaultyRead::new(reg, nth));
        assert!(
            matches!(&answer, Err(error) if is_the_store(error)),
            "{what}: read {nth} of {reads} failed, and the answer is {answer:?}"
        );
    }
}

fn apply_failed(error: &ApplyError) -> bool {
    matches!(error, ApplyError::Store(StoreError::Unavailable))
}

fn key_failed(error: &KeyError) -> bool {
    matches!(error, KeyError::Store(StoreError::Unavailable))
}

fn plan_failed(error: &PlanError) -> bool {
    matches!(error, PlanError::Store(StoreError::Unavailable))
}

fn store_failed(error: &StoreError) -> bool {
    *error == StoreError::Unavailable
}

/// S9F-16 for the commands, each in a registry in which it is done, and one refused and one repeated.
#[test]
fn s9f_16_a_store_failure_is_an_error() {
    let mut world = World::founded(&[1, 2, 3]);
    let check = |world: &World, what: &str, cmd: &KeyCmd, now, expected: KeyOutcome| {
        let ctx = ApplyCtx::new(GROUP, LogIndex::new(99), now, Sure::Agreed);
        let reply = apply_key(&world.reg, &ctx, cmd).unwrap().reply;
        assert_eq!(reply, expected, "{what}");
        every_failed_read_is_named(&world.reg, what, apply_failed, |view| {
            apply_key(&view, &ctx, cmd)
        });
    };
    let done = KeyOutcome::Done;
    world.name_identities(&[1, 2]);
    let identity = world.identity(2, 2);
    check(&world, "a new identity key", &identity, at(1, 0), done);

    let now = at(23, 0);
    let stage = world.new_key(now);
    check(&world, "a new key", &stage, now, done);
    let activate = KeyCmd::Activate { epoch: e(2) };
    let unknown = KeyOutcome::Refused(KeyRefusal::NoSuchEpoch);
    check(&world, "no such key", &activate, now, unknown);
    assert_eq!(world.apply(&stage, now), done);
    check(&world, "a repeat", &stage, now, KeyOutcome::Stale);
    let tried = world.tried(now);
    check(&world, "a good probe", &tried, now, done);
    let failed = KeyCmd::ProbeFailed {
        epoch: e(2),
        why: KeyFailure::Other,
    };
    check(&world, "a failed probe", &failed, now, done);
    assert_eq!(world.apply(&tried, now), done);
    check(&world, "the change", &activate, at(30, 0), done);

    let mut joined = world.clone();
    joined.set_voters(&[1, 2, 3, 4]);
    let missing = joined.plan(now).reseal[0];
    let (holder, pinned) = (joined.holder(), joined.pinned());
    let mut ent = SeededEntropy::new(16);
    let reseal = reseal_command(&joined.reg, &holder, GROUP, missing, &pinned, &mut ent).unwrap();
    check(&joined, "one more copy", &reseal, now, done);

    assert_eq!(world.apply(&activate, at(30, 0)), done);
    let retire = KeyCmd::Retire { epoch: e(1) };
    check(&world, "the end of a key", &retire, at(31, 0), done);
    let key = world.key_id(KeyKind::Credential, 2);
    let ctx = ApplyCtx::new(GROUP, LogIndex::new(99), at(31, 0), Sure::Agreed);
    every_failed_read_is_named(&world.reg, "a revoked key", apply_failed, |view| {
        end_group_key(&view, &ctx, key)
    });
}

/// S9F-16 for everything that is no command: the tick, the plan, the status line, the question of a node,
/// and each act of the leader. An empty plan or a status without faults would hide the failure.
#[test]
fn s9f_16_a_store_failure_is_an_error_outside_the_commands_too() {
    let mut world = World::founded(&[1, 2, 3]);
    let now = at(23, 0);
    let stage = world.new_key(now);
    let plan = world.plan(now).stage.unwrap();
    assert_eq!(world.apply(&stage, now), KeyOutcome::Done);
    world.set_voters(&[1, 2, 3, 4]);
    let missing = world.plan(now).reseal[0];
    let (reg, holder, pinned) = (&world.reg, world.holder(), world.pinned());
    let ctx = ApplyCtx::new(GROUP, LogIndex::new(99), now, Sure::Agreed);
    let entropy = || SeededEntropy::new(16);

    every_failed_read_is_named(reg, "the tick", apply_failed, |view| {
        sweep_keys(&view, &ctx)
    });
    every_failed_read_is_named(reg, "the plan", plan_failed, |view| {
        plan_rotation(&view, GROUP, now, &world.rules, &pinned)
    });
    every_failed_read_is_named(reg, "the status line", store_failed, |view| {
        key_status(&view, GROUP, v(1), now, &pinned)
    });
    let key = world.row(KeyKind::Credential, 1).public.id();
    every_failed_read_is_named(reg, "the standing", store_failed, |view| {
        credential_key_standing(&view, &pinned, GROUP, e(1), &key, now)
    });
    let mut later = World::founded(&[1, 2, 3]);
    later.lead(at(23, 0));
    later.lead(at(30, 0));
    let (known, first) = (
        later.pinned(),
        later.row(KeyKind::Credential, 1).public.id(),
    );
    every_failed_read_is_named(&later.reg, "the key before", store_failed, |view| {
        credential_key_standing(&view, &known, GROUP, e(1), &first, at(30, 0))
    });
    every_failed_read_is_named(reg, "the live key", key_failed, |view| {
        open_live(&view, &holder, GROUP, &pinned)
    });
    every_failed_read_is_named(reg, "the identity key", key_failed, |view| {
        open_identity(&view, &holder, GROUP, &pinned)
    });
    let seen = world.pins.pin(KeyKind::Identity);
    every_failed_read_is_named(reg, "bringing an identity key", key_failed, |view| {
        let key = identity_key(2);
        identity_command(&view, &holder, GROUP, e(2), key, seen, &mut entropy())
    });
    let identity = open_identity(reg, &holder, GROUP, &pinned).unwrap();
    every_failed_read_is_named(reg, "making a key", key_failed, |view| {
        make_credential_key(&view, &holder, &identity, GROUP, &plan, &mut entropy())
    });
    every_failed_read_is_named(reg, "trying a key", key_failed, |view| {
        try_waiting_key(&view, &holder, GROUP, &pinned, now, &mut entropy())
    });
    every_failed_read_is_named(reg, "sealing one more copy", key_failed, |view| {
        reseal_command(&view, &holder, GROUP, missing, &pinned, &mut entropy())
    });
}

// ---- damage, refusals, the number of rows ----------------------------------------------------

/// A registry in which two credential keys are active is damaged. Nothing picks one of the two: not the
/// commands, not the plan, not a voter that wants to sign.
#[test]
fn two_active_keys_are_damage_and_no_choice() {
    let mut world = World::founded(&[1, 2, 3]);
    world.lead(at(23, 0));
    let (pinned, holder) = (world.pinned(), world.holder());
    let mut row = world.row(KeyKind::Credential, 2);
    row.state = KeyState::Active;
    world.force_row(row);
    let now = at(24, 0);
    let ctx = world.ctx(now);
    let retire = KeyCmd::Retire { epoch: e(1) };
    assert!(matches!(
        apply_key(&world.reg, &ctx, &retire),
        Err(ApplyError::Store(StoreError::Corrupt(_)))
    ));
    assert!(matches!(
        plan_rotation(&world.reg, GROUP, now, &world.rules, &pinned),
        Err(PlanError::Store(StoreError::Corrupt(_)))
    ));
    assert!(matches!(
        open_live(&world.reg, &holder, GROUP, &pinned),
        Err(KeyError::Store(StoreError::Corrupt(_)))
    ));
}

/// Every refusal has a word of its own and a code a client can act on.
#[test]
fn every_refusal_has_its_own_word() {
    let mut words = BTreeSet::new();
    for refusal in KeyRefusal::ALL {
        assert!(refusal_defects(&refusal).is_empty(), "{refusal:?}");
        assert!(words.insert(refusal.reason()), "{refusal:?} shares a word");
    }
}

/// Twenty months of rotation, and as many identity keys: the group keeps 16 rows of each kind, the newest
/// ones, and a number whose row is gone is not given out again.
#[test]
fn the_rows_stay_few_over_the_years() {
    let mut world = World::founded(&[1, 2, 3]);
    for month in 0..20 {
        world.lead(at(23 + 30 * month, 0));
        world.lead(at(30 + 30 * month, 0));
    }
    let names: Vec<u8> = (1..=20).collect();
    world.name_identities(&names);
    for key in 2..=20 {
        assert_eq!(
            world.install(key, u32::from(key), at(600, 0)),
            KeyOutcome::Done
        );
    }
    let rows = world.reg.key_epochs(GROUP).unwrap();
    for (kind, newest) in [(KeyKind::Credential, 21), (KeyKind::Identity, 20)] {
        let numbers: Vec<u32> = rows
            .iter()
            .filter(|row| row.kind == kind)
            .map(|row| row.epoch.get())
            .collect();
        let oldest = newest + 1 - KEY_ROWS_KEPT as u32;
        assert_eq!(numbers, (oldest..=newest).collect::<Vec<_>>(), "{kind}");
    }
    let mut ent = SeededEntropy::new(3);
    let again = stage_with(
        &mut world,
        20,
        DocumentKey::generate(&mut ent).unwrap(),
        1,
        at(600, 0),
        at(640, 0),
        &[1, 2, 3],
    );
    assert_eq!(
        world.apply(&again, at(600, 0)),
        KeyOutcome::Refused(KeyRefusal::EpochOrder),
        "key 1 has no row any more, and its number is used up all the same"
    );
}

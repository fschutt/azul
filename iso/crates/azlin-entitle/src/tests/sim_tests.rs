//! N16: the registry converges for any delivery order. The rig runs the whole service (ledger, outbox, signer) in
//! memory against a registry double behind a network that drops, duplicates, reorders and delays; after the outbox
//! drains, the registry holds exactly what the ledger says, in every run.

use azlin_proto::units::Days;

use super::*;
use crate::sim::{Faults, Registry, Rig};
use crate::{LedgerError, OutboxConfig};

const TIERS: [&str; 5] = ["P1", "P2", "F2", "T5", "B10"];

/// Drives `events` random events on `accounts` accounts through the rig, with a few ticks of the network between them:
/// payments, refunds (of a payment that was made, or one that has not arrived yet), tier changes, invites, the daily
/// pass, a clock that moves, and events delivered a second time.
pub(super) fn drive(
    rig: &mut Rig<'_>,
    rng: &mut Rng,
    accounts: u8,
    events: usize,
) -> Result<(), String> {
    let mut done: Vec<Event> = Vec::new();
    let mut held_first: Vec<(u8, EventId)> = Vec::new();
    for id in (1_001u64..).take(events) {
        let a = 1 + u8::try_from(rng.below(u64::from(accounts))).unwrap();
        let plan_tier = TIERS[usize::try_from(rng.below(5)).unwrap()];
        let event: Option<Event> = match rng.below(12) {
            0..=3 => Some(grant(a, plan_tier, rng.between(1, 60), id)),
            4 | 5 => {
                let known = done.iter().rev().find_map(|e| match e {
                    Event::PeriodGranted {
                        account, source, ..
                    } if *account == acct(a) => Some(source.id),
                    _ => None,
                });
                let days = Days::new(rng.between(1, 45));
                let source = Source {
                    id: eid(id),
                    kind: SourceKind::Refund,
                };
                match known {
                    Some(of) if rng.chance(60) => Some(Event::PeriodReduced {
                        account: acct(a),
                        days,
                        source,
                        of,
                    }),
                    _ => {
                        // the refund of a payment that has not arrived yet
                        let chain = eid(id + 50_000);
                        held_first.push((a, chain));
                        Some(Event::PeriodReduced {
                            account: acct(a),
                            days,
                            source,
                            of: chain,
                        })
                    }
                }
            }
            6 => Some(change(a, plan_tier, id)),
            7 => Some(invite(a, plan_tier, Some(rig.today + rng.between(5, 200)))),
            8 => {
                rig.today += rng.between(1, 90);
                rig.pass();
                None
            }
            9 => held_first
                .pop()
                .map(|(account, chain)| Event::PeriodGranted {
                    account: acct(account),
                    tier: tier(plan_tier),
                    days: Days::new(rng.between(1, 60)),
                    source: Source {
                        id: chain,
                        kind: SourceKind::Token,
                    },
                }),
            10 if !done.is_empty() => {
                let at = usize::try_from(rng.below(done.len() as u64)).unwrap();
                done.get(at).cloned()
            }
            10 => None,
            _ => {
                rig.today += rng.between(0, 30);
                None
            }
        };
        if let Some(event) = event {
            match rig.event(event.clone()) {
                Ok(_) => done.push(event),
                Err(LedgerError::UnknownAccount) => {}
                Err(error) => return Err(format!("{error}")),
            }
        }
        for _ in 0..rng.below(4) {
            rig.tick();
        }
    }
    Ok(())
}

fn one_run(seed: u64, faults: Faults) -> (usize, u64) {
    let book = book();
    let mut rng = Rng(seed);
    let accounts = 1 + u8::try_from(rng.below(5)).unwrap();
    let events = 1 + usize::try_from(rng.below(20)).unwrap();
    let mut rig = Rig::new(
        &book,
        seed,
        Registry::fast(),
        faults,
        OutboxConfig::default(),
    );
    if let Err(error) = drive(&mut rig, &mut rng, accounts, events) {
        panic!("seed {seed}: {error}");
    }
    assert!(rig.drain(), "seed {seed}: the outbox did not drain");
    let problems = rig.diverged();
    assert!(problems.is_empty(), "seed {seed}: {problems:?}");
    let held = rig
        .ledger
        .store()
        .iter()
        .filter(|(_, s)| s.version > 0)
        .count();
    (held, rig.sink.reg.puts)
}

#[test]
fn n16_the_registry_converges_for_any_delivery_order() {
    let (mut accounts, mut puts) = (0usize, 0u64);
    for seed in 0..2_000u64 {
        let (held, sent) = one_run(seed, Faults::RANDOM);
        accounts += held;
        puts += sent;
    }
    // the faults did happen: far more submissions reached the registry than there are accounts with entitlements
    assert!(
        accounts > 1_000,
        "{accounts} accounts held an entitlement in 2,000 runs"
    );
    assert!(
        puts > accounts as u64 * 2,
        "{puts} submissions for {accounts} accounts: the network was too kind"
    );
}

#[test]
fn n16_the_same_runs_without_faults_need_no_retry_and_no_page() {
    for seed in 0..300u64 {
        let book = book();
        let mut rng = Rng(seed);
        let accounts = 1 + u8::try_from(rng.below(4)).unwrap();
        let mut rig = Rig::new(
            &book,
            seed,
            Registry::fast(),
            Faults::NONE,
            OutboxConfig::default(),
        );
        drive(&mut rig, &mut rng, accounts, 12).unwrap();
        assert!(rig.drain(), "seed {seed}");
        assert!(rig.diverged().is_empty(), "seed {seed}");
        assert_eq!(rig.pages, 0, "seed {seed}: no failure, no page");
    }
}

#[test]
fn n16_the_registry_may_answer_stale_to_an_exact_repeat_or_applied() {
    for equal_is_stale in [false, true] {
        for seed in 0..200u64 {
            let book = book();
            let mut rng = Rng(seed + 7_000);
            let mut reg = Registry::fast();
            reg.equal_is_stale = equal_is_stale;
            let mut rig = Rig::new(&book, seed, reg, Faults::RANDOM, OutboxConfig::default());
            drive(&mut rig, &mut rng, 3, 15).unwrap();
            assert!(rig.drain(), "seed {seed}");
            let problems = rig.diverged();
            assert!(
                problems.is_empty(),
                "seed {seed} equal_is_stale {equal_is_stale}: {problems:?}"
            );
        }
    }
}

#[test]
fn n16_a_registry_that_is_ahead_of_the_ledger_is_followed() {
    // the `accounts` database was restored: the registry holds versions the ledger lost. The service restarts over the
    // old database and submits its latest entitlements again (2.17); the registry answers `Stale` (it is ahead) or a
    // conflict (it holds the same version number with other bytes), the ledger moves its version past it, and after the
    // outbox drains the registry holds what the ledger now says
    let mut followed = 0usize;
    for seed in 0..300u64 {
        let book = book();
        let mut rng = Rng(seed + 90_000);
        let mut rig = Rig::new(
            &book,
            seed,
            Registry::fast(),
            Faults::RANDOM,
            OutboxConfig::default(),
        );
        drive(&mut rig, &mut rng, 3, 10).unwrap();
        assert!(rig.drain(), "seed {seed}");
        assert!(rig.diverged().is_empty(), "seed {seed}");
        let before = rig.ledger.store().clone();
        drive(&mut rig, &mut rng, 3, 10).unwrap();
        assert!(rig.drain(), "seed {seed}");
        let behind = before
            .iter()
            .filter(|(id, old)| {
                rig.ledger
                    .state(id)
                    .unwrap()
                    .is_some_and(|now| now.version > old.version)
            })
            .count();
        *rig.ledger.store_mut() = before;
        // the restart: the latest entitlement of every account the restored ledger knows goes out again
        let known: Vec<AccountId> = rig.ledger.store().iter().map(|(id, _)| *id).collect();
        let latest: Vec<crate::SignedEntitlement> = known
            .iter()
            .filter_map(|id| rig.latest_signed(id))
            .collect();
        rig.outbox
            .resubmit_since(UnixSecs::new(0), &mut latest.into_iter())
            .unwrap();
        // and events keep coming
        drive(&mut rig, &mut rng, 3, 10).unwrap();
        assert!(
            rig.drain(),
            "seed {seed}: the outbox did not drain after the restore"
        );
        let problems = rig.diverged_from_ledger();
        assert!(problems.is_empty(), "seed {seed}: {problems:?}");
        followed += behind;
    }
    assert!(
        followed > 100,
        "the restore left the registry ahead of the ledger in only {followed} accounts"
    );
}

#[test]
fn n16_a_few_runs_with_the_real_key_and_the_real_directory() {
    let map = signer(9);
    let pay = signer(1);
    for seed in 0..12u64 {
        let book = book();
        let dir = directory(
            &map,
            vec![statement(Role::Payments, 1, &pay, 0, None, "payments-1")],
            vec![],
        );
        let mut rng = Rng(seed + 555);
        let reg = Registry::with_directory(dir, at(1_000));
        let mut rig = Rig::new(&book, seed, reg, Faults::RANDOM, OutboxConfig::default());
        rig.signer = Box::new(signer(1));
        drive(&mut rig, &mut rng, 2, 8).unwrap();
        assert!(rig.drain(), "seed {seed}");
        let problems = rig.diverged();
        assert!(problems.is_empty(), "seed {seed}: {problems:?}");
        assert_eq!(rig.pages, 0, "the real key verifies: nothing is refused");
    }
    // an entitlement signed by a key the directory does not vouch for is refused, kept and paged, never dropped
    let book = book();
    let dir = directory(
        &map,
        vec![statement(Role::Payments, 1, &pay, 0, None, "payments-1")],
        vec![],
    );
    let mut rig = Rig::new(
        &book,
        1,
        Registry::with_directory(dir, at(1_000)),
        Faults::NONE,
        OutboxConfig::default(),
    );
    rig.signer = Box::new(signer(5));
    rig.event(grant(1, "P1", 30, 1)).unwrap();
    for _ in 0..3 {
        rig.tick();
    }
    assert!(rig.pages >= 1, "a refusal pages");
    assert_eq!(
        rig.outbox.len().unwrap(),
        1,
        "and the entitlement stays queued"
    );
    assert!(rig.sink.reg.held(&acct(1)).is_none());
}

//! N23: 2,000 seeded random event streams (grants, reductions, tier changes, passes, duplicates, out-of-order reversals,
//! a clock that moves both ways) equal a reference model of period arithmetic written from section 4's rules only, for
//! `period_until`, the state word, the version and the number of drafts.
//!
//! The model below is the 4.1 / PRICES 12.8 rules as sentences, over plain integers and hash sets, sharing no code with the
//! ledger: it has no ring (the runs keep each account's ids under the ring's bound), no store, no plan book and no draft.

use std::collections::{HashMap, HashSet};

use azlin_proto::units::Days;

use super::*;
use crate::{daily_pass, Effect, LedgerError, PageToken};

#[derive(Default)]
struct Acct {
    tier: Option<String>,
    /// The day the paid period ends; none: no period.
    period: Option<i64>,
    /// How many entitlements were issued: the version.
    version: u64,
    /// Whether the latest entitlement said Lapsed.
    lapsed: bool,
    /// Every once-only id applied.
    applied: HashSet<EventId>,
    /// The ids of the grants applied.
    granted: HashSet<EventId>,
    /// Reversals that arrived before their grant: chain -> days.
    held: HashMap<EventId, i64>,
}

#[derive(Default)]
struct Model {
    accounts: HashMap<AccountId, Acct>,
}

impl Acct {
    /// An entitlement is issued today: the version moves and the state word is read.
    fn issue(&mut self, today: i64) {
        self.version += 1;
        self.lapsed = matches!(self.period, Some(p) if p < today);
    }

    /// Whether what the registry reads would change: the plan, the period or the state word.
    fn would_change(&self, tier: Option<&str>, period: Option<i64>, today: i64) -> bool {
        self.version == 0
            || self.tier.as_deref() != tier
            || self.period != period
            || self.lapsed != matches!(period, Some(p) if p < today)
    }
}

impl Model {
    /// Applies an event; `Ok(true)` when it issues an entitlement, `Err` when the account has none to change.
    fn apply(&mut self, event: &Event, today: i64) -> Result<bool, ()> {
        match event {
            Event::PeriodGranted {
                account,
                tier,
                days,
                rest: _,
                source,
            } => {
                let m = self.accounts.entry(*account).or_default();
                if !m.applied.insert(source.id) {
                    return Ok(false);
                }
                m.granted.insert(source.id);
                let owed = m.held.remove(&source.id).unwrap_or(0);
                let net = (i64::from(days.get()) - owed).max(0);
                if net == 0 {
                    return Ok(false);
                }
                // 4.1: a payment extends from the later of today and the old end
                let base = match m.period {
                    Some(p) if p > today => p,
                    _ => today,
                };
                m.period = Some(base + net);
                m.tier = Some(tier.as_str().to_owned());
                m.issue(today);
                Ok(true)
            }
            Event::PeriodReduced {
                account,
                days,
                source,
                of,
            } => {
                let m = self.accounts.entry(*account).or_default();
                if !m.applied.insert(source.id) {
                    return Ok(false);
                }
                if !m.granted.contains(of) {
                    // PRICES 12.8: a reversal before the paid event is remembered and blocks the period
                    *m.held.entry(*of).or_insert(0) += i64::from(days.get());
                    return Ok(false);
                }
                if m.version == 0 {
                    return Ok(false);
                }
                // 4.1: the period is shortened, never below today, and an ended one is left as it is
                let shortened = match m.period {
                    Some(p) if p > today => Some((p - i64::from(days.get())).max(today)),
                    other => other,
                };
                let tier = m.tier.clone();
                if m.would_change(tier.as_deref(), shortened, today) {
                    m.period = shortened;
                    m.issue(today);
                    return Ok(true);
                }
                Ok(false)
            }
            Event::TierChanged {
                account,
                tier,
                source,
            } => {
                let Some(m) = self.accounts.get_mut(account) else {
                    return Err(());
                };
                if m.applied.contains(&source.id) {
                    return Ok(false);
                }
                if m.version == 0 {
                    return Err(());
                }
                m.applied.insert(source.id);
                if m.would_change(Some(tier.as_str()), m.period, today) {
                    m.tier = Some(tier.as_str().to_owned());
                    m.issue(today);
                    return Ok(true);
                }
                Ok(false)
            }
            Event::Invited { .. } | Event::TakenBack { .. } => {
                unreachable!(
                    "the streams have no invites, and gift_tests.rs has days that are taken back"
                )
            }
        }
    }

    /// 4.1 "a period ends unpaid": one entitlement per account whose period ended and whose latest entitlement does not
    /// say so. Returns how many.
    fn pass(&mut self, today: i64) -> usize {
        let mut issued = 0;
        for m in self.accounts.values_mut() {
            if m.version > 0 && matches!(m.period, Some(p) if p < today) && !m.lapsed {
                m.issue(today);
                issued += 1;
            }
        }
        issued
    }
}

fn compare(l: &Ledger<'_, MemStore, PlanTable>, m: &Model, seed: u64, step: usize) {
    for (account, acct) in &m.accounts {
        let state = l.state(account).unwrap();
        let Some(state) = state else {
            panic!("seed {seed} step {step}: the ledger has no state of {account:?}")
        };
        let what = format!("seed {seed} step {step} {account:?}");
        assert_eq!(
            state.period_until.map(|d| i64::from(d.get())),
            acct.period,
            "{what}: period_until"
        );
        assert_eq!(state.version, acct.version, "{what}: the number of drafts");
        assert_eq!(
            state.tier.as_ref().map(|t| t.as_str().to_owned()),
            acct.tier,
            "{what}: tier"
        );
        assert_eq!(
            state.pending.len(),
            acct.held.len(),
            "{what}: held reversals"
        );
        if acct.version > 0 {
            assert_eq!(
                state.registry_state() == EntitlementState::Lapsed,
                acct.lapsed,
                "{what}: state"
            );
        }
    }
    for (id, _) in l.store().iter() {
        assert!(
            m.accounts.contains_key(id),
            "seed {seed} step {step}: the ledger knows {id:?} and the model does not"
        );
    }
}

fn stream(seed: u64) {
    let book = book();
    let mut l = ledger(&book);
    let mut m = Model::default();
    let mut rng = Rng(seed);
    let accounts = 1 + u8::try_from(rng.below(3)).unwrap();
    let mut today: i64 = 800 + i64::from(rng.between(0, 400));
    let mut done: Vec<Event> = Vec::new();
    let mut held_first: Vec<(u8, EventId)> = Vec::new();
    let tiers = ["P1", "P2", "F2", "T5", "B10"];
    let mut ledger_drafts = 0usize;
    let mut model_drafts = 0usize;

    for (id, step) in (2u64..).zip(0..60usize) {
        let a = 1 + u8::try_from(rng.below(u64::from(accounts))).unwrap();
        let plan_tier = tiers[usize::try_from(rng.below(5)).unwrap()];
        let event: Option<Event> = match rng.below(100) {
            0..=29 => Some(grant(a, plan_tier, rng.between(1, 60), id)),
            30..=41 => {
                if done.is_empty() {
                    None
                } else {
                    let at = usize::try_from(rng.below(done.len() as u64)).unwrap();
                    done.get(at).cloned()
                }
            }
            42..=56 => {
                let known = done.iter().rev().find_map(|e| match e {
                    Event::PeriodGranted {
                        account, source, ..
                    } if *account == acct(a) => Some(source.id),
                    _ => None,
                });
                known.map(|of| Event::PeriodReduced {
                    account: acct(a),
                    days: Days::new(rng.between(1, 60)),
                    source: Source {
                        id: eid(id),
                        kind: SourceKind::Refund,
                    },
                    of,
                })
            }
            57..=63 if held_first.len() < 6 => {
                let chain = eid(id + 100_000);
                held_first.push((a, chain));
                Some(Event::PeriodReduced {
                    account: acct(a),
                    days: Days::new(rng.between(1, 60)),
                    source: Source {
                        id: eid(id),
                        kind: SourceKind::Chargeback,
                    },
                    of: chain,
                })
            }
            64..=70 => held_first
                .pop()
                .map(|(account, chain)| Event::PeriodGranted {
                    account: acct(account),
                    tier: tier(plan_tier),
                    days: Days::new(rng.between(1, 60)),
                    rest: Rest::DayForDay,
                    source: Source {
                        id: chain,
                        kind: SourceKind::Operator,
                    },
                }),
            71..=82 => Some(change(a, plan_tier, id)),
            83..=92 => {
                let issued_model = m.pass(today);
                let mut issued_ledger = 0;
                let mut page = PageToken::START;
                loop {
                    let done =
                        daily_pass(&mut l, day(u32::try_from(today).unwrap()), page).unwrap();
                    for draft in &done.drafts {
                        l.handed_over(&draft.account, draft.version).unwrap();
                        issued_ledger += 1;
                    }
                    match done.next {
                        Some(next) => page = next,
                        None => break,
                    }
                }
                assert_eq!(
                    issued_ledger, issued_model,
                    "seed {seed} step {step}: drafts of the pass"
                );
                ledger_drafts += issued_ledger;
                model_drafts += issued_model;
                None
            }
            _ => {
                // the clock moves, and sometimes goes back
                today = (today + i64::try_from(rng.below(90)).unwrap() - 25).max(1);
                None
            }
        };
        if let Some(event) = event {
            let expected = m.apply(&event, today);
            let got = l.apply(day(u32::try_from(today).unwrap()), event.clone());
            match (expected, got) {
                (Ok(issued), Ok(applied)) => {
                    assert_eq!(applied.draft.is_some(), issued, "seed {seed} step {step}: {event:?} issues a draft or not");
                    if let Some(draft) = &applied.draft {
                        l.handed_over(&draft.account, draft.version).unwrap();
                        ledger_drafts += 1;
                    }
                    model_drafts += usize::from(issued);
                    if applied.effect != Effect::Duplicate {
                        done.push(event);
                    }
                }
                (Err(()), Err(LedgerError::UnknownAccount)) => {}
                (want, got) => panic!("seed {seed} step {step}: {event:?}: the model says {want:?}, the ledger {got:?}"),
            }
        }
        compare(&l, &m, seed, step);
    }
    assert_eq!(
        ledger_drafts, model_drafts,
        "seed {seed}: the number of drafts"
    );
    let versions: u64 = m.accounts.values().map(|a| a.version).sum();
    assert_eq!(
        versions as usize, model_drafts,
        "seed {seed}: every draft is one version"
    );
}

#[test]
fn n23_property_against_a_reference_model() {
    for seed in 0..2_000u64 {
        stream(seed);
    }
}

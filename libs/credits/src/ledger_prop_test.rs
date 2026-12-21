//! Random movements over many seeds: after each one the journal adds up to the ledger, nothing is
//! below zero, every hold is covered, and the holds are exactly the open ones.

use std::collections::BTreeMap;

use super::*;
use crate::audit::{Line, Sum};

/// xorshift64*: the same seed gives the same run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// The money that crossed the account's border, added up beside the ledger.
#[derive(Default)]
struct Outside {
    came_in: u128,
    went_out: u128,
    used: u128,
}

fn event(rng: &mut Rng, i: u32, l: &Ledger) -> Event {
    // an old source now and then: a replay
    let source = Source(if i > 10 && rng.below(12) == 0 { format!("e{}", rng.below(u64::from(i))) } else { format!("e{i}") });
    let project = format!("p{}", rng.below(4));
    let member = (rng.below(2) == 0).then(|| format!("m{}", rng.below(3)));
    let amount = Micros(rng.below(3_000_001));
    let open: Vec<HoldId> = l.holds().map(|h| h.id).collect();
    let hold = if open.is_empty() || rng.below(20) == 0 { HoldId(rng.below(500)) } else { open[rng.below(open.len() as u64) as usize] };
    let by = if rng.below(2) == 0 { Actor::Owner } else { Actor::Grant };
    match rng.below(20) {
        0..=2 => Event::Deposit { source, amount },
        3..=8 => Event::Hold { source, job: format!("j{i}"), project, member, estimate: amount, factor: 1500, min: Micros(360) },
        9..=12 => Event::Settle { source, hold, cost: amount },
        13 => Event::Release { source, hold },
        14 => Event::StorageDay { source, namespace: "ns".into(), project, cost: amount },
        15 => {
            let scope = match rng.below(3) {
                0 => Scope::Account,
                1 => Scope::Project(project),
                _ => Scope::Member("m1".into()),
            };
            Event::SetLimit { source, scope, limit: Limit { monthly: Micros(rng.below(9_000_000)), on: rng.below(5) != 0 }, by }
        }
        16 if rng.below(3) == 0 => Event::Returned { source, amount },
        16 => Event::Refund { source, amount },
        17 => Event::Reversal { source, amount },
        18 => Event::SetAuto { source, auto: AutoRule { on: rng.below(2) == 0, below: amount, amount: Micros(1_000_000), month_max: Micros(3_000_000) }, by },
        _ => match l.auto().pending.clone() {
            Some(p) => Event::AutoEnd { source, charge: p.source, end: [ChargeEnd::Paid, ChargeEnd::Failed, ChargeEnd::Dropped][rng.below(3) as usize] },
            None => Event::AutoStart { source },
        },
    }
}

fn run(seed: u64, steps: u32) -> (Ledger, Outside) {
    let mut rng = Rng(seed | 1);
    let mut l = Ledger::new(Currency::parse("EUR").expect("EUR"));
    let mut sum = Sum::default();
    let mut out = Outside::default();
    let mut caps: BTreeMap<HoldId, u64> = BTreeMap::new();
    let mut day = Day(20_806);
    for i in 0..steps {
        // the clock mostly walks, and now and then jumps either way
        day = match rng.below(60) {
            0 => Day(day.0 + rng.below(400) as u32),
            1 => Day(day.0.saturating_sub(rng.below(400) as u32)),
            2..=6 => day.plus(1),
            _ => day,
        };
        let e = event(&mut rng, i, &l);
        let before = l.clone();
        let repeat = l.is_repeat(e.source());
        match l.apply(e.clone(), day) {
            Outcome::Repeat => assert!(repeat && l == before, "seed {seed} step {i}: a repeat changed something"),
            Outcome::Refused(_) => assert_eq!(l, before, "seed {seed} step {i}: a refusal changed something: {e:?}"),
            Outcome::Applied(rows) => {
                assert!(!repeat);
                for row in &rows {
                    sum = sum.add(&Line::of(row)).unwrap_or_else(|w| panic!("seed {seed} step {i}: {w}"));
                    let amount = u128::from(row.amount.0);
                    match &row.kind {
                        RowKind::Deposit { .. } | RowKind::Returned => out.came_in += amount,
                        RowKind::Refund | RowKind::Reversal { .. } => out.went_out += amount,
                        RowKind::StorageDay { .. } => out.used += amount,
                        RowKind::Hold { hold, .. } => {
                            assert!(caps.insert(*hold, row.amount.0).is_none());
                        }
                        RowKind::Settle { hold, .. } => {
                            let cap = caps.remove(hold).expect("an open hold");
                            assert!(row.amount.0 <= cap, "seed {seed} step {i}: a settle above its hold");
                            out.used += amount;
                        }
                        RowKind::Release { hold, .. } => {
                            caps.remove(hold).expect("an open hold");
                        }
                        _ => {}
                    }
                }
            }
        }
        assert_eq!((sum.balance, sum.held, sum.owed), (i128::from(l.balance.0), i128::from(l.held.0), i128::from(l.owed.0)));
        assert!(l.balance >= l.held, "seed {seed} step {i}: a hold without cover");
        assert_eq!(u128::from(l.held.0), caps.values().map(|c| u128::from(*c)).sum::<u128>(), "seed {seed} step {i}: a hold leaked");
        assert_eq!(l.holds.len(), l.open.len());
        assert!(l.owed == Micros::ZERO || l.balance == l.held, "seed {seed} step {i}: owed beside a free balance");
        // what came in is in the balance, was used, or went out again; what is owed is the rest
        assert_eq!(out.came_in + u128::from(l.owed.0), u128::from(l.balance.0) + out.used + out.went_out, "seed {seed} step {i}: money appeared or vanished");
    }
    (l, out)
}

#[test]
fn random_movements_add_up_and_no_hold_leaks() {
    let mut moved = 0;
    for seed in 1..=300 {
        let (mut l, out) = run(seed * 7919, 400);
        moved += u64::from(out.used > 0);
        for id in l.holds().map(|h| h.id).collect::<Vec<_>>() {
            let source = Source(format!("end-{}", id.0));
            assert!(matches!(l.apply(Event::Release { source, hold: id }, Day(20_806)), Outcome::Applied(_)));
        }
        assert_eq!((l.held, l.holds.len(), l.open.len()), (Micros::ZERO, 0, 0));
    }
    assert!(moved > 250, "only {moved} of 300 runs used any credit: the generator is too tame");
}

#[test]
fn no_month_spends_more_than_a_limit_that_never_changed() {
    for seed in 1..=100u64 {
        let mut rng = Rng(seed);
        let mut l = Ledger::new(Currency::parse("EUR").expect("EUR"));
        l.apply(Event::Deposit { source: Source("d".into()), amount: Micros(900_000_000) }, Day(20_806));
        let mut settled = 0u64;
        for i in 0..200u32 {
            let hold = Event::Hold { source: Source(format!("h{i}")), job: format!("j{i}"), project: format!("p{}", rng.below(5)), member: None, estimate: Micros(rng.below(2_000_000)), factor: 1500, min: Micros(1) };
            let ids: Vec<HoldId> = l.holds().map(|h| h.id).collect();
            l.apply(hold, Day(20_806));
            if let Some(id) = ids.get(rng.below(3) as usize) {
                if let Outcome::Applied(rows) = l.apply(Event::Settle { source: Source(format!("s{i}")), hold: *id, cost: Micros(rng.below(4_000_000)) }, Day(20_806)) {
                    settled += rows[0].amount.0;
                }
            }
            assert!(settled + l.held.0 <= DEFAULT_LIMIT.0, "seed {seed}: {settled} spent and {} held", l.held.0);
        }
        assert!(settled > 0);
    }
}

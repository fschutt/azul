use std::collections::BTreeMap;

use azlin_proto::units::ByteSize;

use crate::{
    Background, BackgroundShare, Config, ConfigError, Drr, Limit, Refused, Served, Weight,
};

const KIB: u64 = 1 << 10;
const MIB: u64 = 1 << 20;

/// Numbers from a seed (SplitMix64), so that a red test can be run again.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// A disk: 1 MiB in each round, and room for everybody in these tests.
fn disk() -> Config {
    Config {
        quantum: ByteSize::mib(1),
        least_cost: ByteSize::kib(4),
        per_key_cap: 2_000_000,
        total_cap: 4_000_000,
        max_keys: 10_000,
    }
}

/// The leader of a metadata group: each request costs 1.
fn leader() -> Config {
    Config {
        quantum: ByteSize::new(1),
        least_cost: ByteSize::new(1),
        ..disk()
    }
}

fn weight(n: u32) -> Weight {
    Weight::new(n).unwrap()
}

fn percent(n: u16) -> BackgroundShare {
    BackgroundShare::new(n * 10).unwrap()
}

/// The bytes that each account got in the next `pops` pieces. `None` is the server's own work.
fn bytes_of<T>(line: &mut Drr<u32, T>, pops: usize) -> BTreeMap<Option<u32>, u64> {
    let mut got = BTreeMap::new();
    for _ in 0..pops {
        let work = line.pop().expect("somebody waits");
        *got.entry(work.key).or_default() += work.cost.get();
    }
    got
}

#[test]
fn one_customer_does_not_starve_another() {
    let mut line = Drr::new(disk(), None).unwrap();
    for part in 0..100_000 {
        line.push("heavy", Weight::EQUAL, ByteSize::mib(4), part)
            .unwrap();
    }
    // the disk is busy with the first customer for a while already
    for _ in 0..500 {
        assert_eq!(line.pop().unwrap().key, Some("heavy"));
    }
    line.push("light", Weight::EQUAL, ByteSize::kib(64), 0)
        .unwrap();
    let before = (0..).find(|_| line.pop().unwrap().key == Some("light"));
    assert_eq!(
        before,
        Some(0),
        "99,500 pieces wait, and at most the one that has begun goes before the light customer"
    );
    // and the heavy one gets the disk for himself again
    assert_eq!(line.pop().unwrap().key, Some("heavy"));
}

#[test]
fn whoever_opens_a_hundred_connections_gets_no_more_than_somebody_with_one() {
    let mut line = Drr::new(disk(), None).unwrap();
    for part in 0..1000 {
        for connection in 0..100 {
            line.push(1, Weight::EQUAL, ByteSize::kib(256), (connection, part))
                .unwrap();
        }
        line.push(2, Weight::EQUAL, ByteSize::kib(256), (0, part))
            .unwrap();
    }
    let got = bytes_of(&mut line, 1600);
    let (many, one) = (got[&Some(1)], got[&Some(2)]);
    assert!(many.abs_diff(one) <= MIB, "{many} against {one}");
}

#[test]
fn d1_everybody_gets_the_same_when_the_weights_are_equal() {
    let mut line = Drr::new(disk(), None).unwrap();
    for part in 0..2000 {
        for key in 0..10 {
            line.push(key, Weight::EQUAL, ByteSize::kib(300), part)
                .unwrap();
        }
    }
    let got = bytes_of(&mut line, 10_000);
    let least = got.values().min().unwrap();
    let most = got.values().max().unwrap();
    assert_eq!(got.len(), 10);
    assert!(most - least <= MIB + 300 * KIB, "{got:?}");
}

#[test]
fn d2_a_weight_of_four_gets_four_times_as_much() {
    let mut line = Drr::new(disk(), None).unwrap();
    for part in 0..20_000 {
        for key in [1, 2, 4] {
            line.push(key, weight(key), ByteSize::kib(256), part)
                .unwrap();
        }
    }
    let got = bytes_of(&mut line, 28_000);
    let whole = 28_000 * 256 * KIB;
    for key in [1, 2, 4] {
        let share = whole / 7 * u64::from(key);
        let off = got[&Some(key)].abs_diff(share);
        assert!(off <= u64::from(key) * MIB + 256 * KIB, "{key}: {got:?}");
    }
}

#[test]
fn d3_bytes_are_shared_and_not_pieces() {
    let mut line = Drr::new(disk(), None).unwrap();
    for part in 0..500 {
        line.push(1, Weight::EQUAL, ByteSize::mib(1), part).unwrap();
    }
    for part in 0..100_000 {
        line.push(2, Weight::EQUAL, ByteSize::kib(4), part).unwrap();
    }
    // 100 rounds: one big piece and 256 small ones in each
    let got = bytes_of(&mut line, 100 * 257);
    assert_eq!(got[&Some(1)], 100 * MIB);
    assert_eq!(got[&Some(2)], 100 * MIB);
}

#[test]
fn d4_whoever_was_quiet_has_saved_up_no_credit() {
    let mut line = Drr::new(disk(), None).unwrap();
    // he takes less than his turn has, a hundred times
    for _ in 0..100 {
        line.push(1, weight(4), ByteSize::kib(4), 0).unwrap();
        assert_eq!(line.pop().unwrap().key, Some(1));
    }
    for part in 0..1000 {
        line.push(2, Weight::EQUAL, ByteSize::kib(512), part)
            .unwrap();
        line.push(1, Weight::EQUAL, ByteSize::kib(512), part)
            .unwrap();
    }
    let got = bytes_of(&mut line, 8);
    assert_eq!(got[&Some(1)], 2 * MIB);
    assert_eq!(got[&Some(2)], 2 * MIB);
}

#[test]
fn d5_a_million_waiting_pieces_delay_a_thousand_small_accounts_by_one_round() {
    let mut line = Drr::new(leader(), None).unwrap();
    for part in 0..1_000_000 {
        line.push(0, Weight::EQUAL, ByteSize::new(1), part).unwrap();
    }
    for key in 1..=1000 {
        line.push(key, Weight::EQUAL, ByteSize::new(1), 0).unwrap();
    }
    let got = bytes_of(&mut line, 1001);
    assert_eq!(got.len(), 1001, "each account had one turn");
}

#[test]
fn d6_a_disk_never_stands_still_while_somebody_waits() {
    let mut line = Drr::new(disk(), None).unwrap();
    // each of them costs more than one round gives
    for key in 0..5 {
        for part in 0..10 {
            line.push(key, Weight::EQUAL, ByteSize::mib(8), part)
                .unwrap();
        }
    }
    for left in (0..50).rev() {
        assert!(line.pop().is_some());
        assert_eq!(line.len(), left);
    }
    assert!(line.pop().is_none());
    assert!(line.is_empty());
    assert_eq!(line.accounts(), 0);
}

fn small() -> Config {
    Config {
        per_key_cap: 5,
        total_cap: 12,
        max_keys: 4,
        ..disk()
    }
}

fn limit_of<T>(answer: Result<(), Refused<T>>) -> Limit {
    match answer {
        Ok(()) => panic!("it was taken"),
        Err(refused) => refused.limit,
    }
}

#[test]
fn d7_each_limit_is_told_and_the_work_comes_back() {
    let cost = ByteSize::mib(1);
    let mut line = Drr::new(small(), None).unwrap();
    for part in 0..5 {
        line.push(1, Weight::EQUAL, cost, part).unwrap();
    }
    assert_eq!(
        line.push(1, Weight::EQUAL, cost, 77),
        Err(Refused {
            limit: Limit::AccountFull { cap: 5 },
            item: 77
        })
    );
    // 12 places, and two of them are kept for the two accounts that could still come
    for part in 0..5 {
        line.push(2, Weight::EQUAL, cost, part).unwrap();
    }
    line.push(3, Weight::EQUAL, cost, 0).unwrap();
    assert_eq!(
        limit_of(line.push(3, Weight::EQUAL, cost, 1)),
        Limit::LineFull { cap: 12 }
    );
    line.push(4, Weight::EQUAL, cost, 0).unwrap();
    assert_eq!(
        limit_of(line.push(5, Weight::EQUAL, cost, 0)),
        Limit::TooManyAccounts { cap: 4 }
    );
    let refused = line.stats().refused;
    assert_eq!(
        (
            refused.account_full,
            refused.line_full,
            refused.too_many_accounts
        ),
        (1, 1, 1)
    );
    assert_eq!(line.len(), 12);
}

/// RED when the smallest line that is let through has no room for all that one account may bring.
#[test]
fn d7_an_account_that_is_alone_gets_all_its_places() {
    let config = Config {
        total_cap: 8,
        ..small()
    };
    let mut line = Drr::new(config, None).unwrap();
    for part in 0..5 {
        line.push(1, Weight::EQUAL, ByteSize::mib(1), part).unwrap();
    }
    // and there is still one for each of the others
    for key in 2..=4 {
        line.push(key, Weight::EQUAL, ByteSize::mib(1), 0).unwrap();
    }
}

#[test]
fn d7_a_refused_piece_changes_no_turn() {
    let script = |disturb: bool| {
        let mut line = Drr::new(small(), None).unwrap();
        for part in 0..5 {
            for key in 1..=2 {
                line.push(key, Weight::EQUAL, ByteSize::kib(700), part)
                    .unwrap();
            }
        }
        let mut order = Vec::new();
        while let Some(work) = line.pop() {
            order.push((work.key, work.item));
            if disturb {
                let _ = limit_of(line.push(1, weight(9), ByteSize::mib(9), 99));
                let _ = limit_of(line.push(3, weight(9), ByteSize::mib(9), 99));
            }
        }
        order
    };
    assert_eq!(script(true), script(false));
}

#[test]
fn d7_a_few_accounts_that_fill_the_line_lock_nobody_out() {
    let mut line = Drr::new(small(), None).unwrap();
    for part in 0..100 {
        for key in 1..=3 {
            // most of these are refused
            let _ = line.push(key, Weight::EQUAL, ByteSize::mib(1), part);
        }
    }
    line.push(4, Weight::EQUAL, ByteSize::mib(1), 0).unwrap();
    // and so it stays after any number of turns
    for round in 0..100 {
        while line.accounts() == 4 {
            line.pop().unwrap();
        }
        for key in 1..=4 {
            line.push(key, Weight::EQUAL, ByteSize::mib(1), round)
                .unwrap_or_else(|refused| {
                    assert_ne!(
                        refused.limit,
                        Limit::TooManyAccounts { cap: 4 },
                        "there are only four"
                    );
                });
        }
        assert_eq!(line.accounts(), 4, "round {round}");
    }
}

#[test]
fn d8_the_servers_own_work_gets_its_share_and_no_more() {
    let own = Background {
        share: percent(10),
        cap: 100_000,
    };
    let mut line = Drr::new(disk(), Some(own)).unwrap();
    for part in 0..10_000 {
        for key in 0..3 {
            line.push(key, Weight::EQUAL, ByteSize::kib(256), part)
                .unwrap();
        }
        line.push_background(ByteSize::kib(256), part).unwrap();
    }
    let mut all = 0;
    let mut its = 0;
    for _ in 0..20_000 {
        let work = line.pop().unwrap();
        all += work.cost.get();
        if work.key.is_none() {
            its += work.cost.get();
        }
        assert!(its * 10 <= all, "{its} of {all}");
        assert!(all / 10 - its <= 256 * KIB, "{its} of {all}");
    }
}

#[test]
fn d8_with_a_share_of_zero_it_waits_until_no_customer_does() {
    let own = Background {
        share: BackgroundShare::ONLY_WHEN_IDLE,
        cap: 10,
    };
    let mut line = Drr::new(disk(), Some(own)).unwrap();
    line.push_background(ByteSize::kib(4), 0).unwrap();
    for part in 0..1000 {
        line.push(1, Weight::EQUAL, ByteSize::mib(1), part).unwrap();
    }
    for _ in 0..1000 {
        assert_eq!(line.pop().unwrap().key, Some(1));
    }
    assert_eq!(line.pop().unwrap().key, None);
    assert_eq!(line.pop(), None);
}

#[test]
fn d8_work_that_was_not_there_earned_no_share_for_later() {
    let own = Background {
        share: percent(50),
        cap: 10_000,
    };
    let mut line = Drr::new(disk(), Some(own)).unwrap();
    for part in 0..2000 {
        line.push(1, Weight::EQUAL, ByteSize::mib(1), part).unwrap();
    }
    let got = bytes_of(&mut line, 1000);
    assert_eq!(got.len(), 1);
    for part in 0..1000 {
        line.push_background(ByteSize::mib(1), part).unwrap();
    }
    let got = bytes_of(&mut line, 100);
    assert_eq!(got[&None], 50 * MIB);
}

#[test]
fn d8_customers_and_the_server_take_no_places_from_each_other() {
    let own = Background {
        share: percent(10),
        cap: 2,
    };
    let mut line = Drr::new(small(), Some(own)).unwrap();
    for part in 0..100 {
        for key in 1..=4 {
            let _ = line.push(key, Weight::EQUAL, ByteSize::mib(1), part);
        }
    }
    line.push_background(ByteSize::mib(1), 0).unwrap();
    line.push_background(ByteSize::mib(1), 1).unwrap();
    assert_eq!(
        limit_of(line.push_background(ByteSize::mib(1), 2)),
        Limit::ServerFull { cap: 2 }
    );
    assert_eq!(line.len(), 14);

    let mut without = Drr::<u32, u32>::new(small(), None).unwrap();
    assert_eq!(
        limit_of(without.push_background(ByteSize::mib(1), 0)),
        Limit::NoBackground
    );
}

#[test]
fn d9_a_piece_above_eight_quanta_has_to_be_cut_first() {
    let mut line = Drr::new(disk(), None).unwrap();
    let most = ByteSize::mib(8);
    let cost = ByteSize::new(most.get() + 1);
    assert_eq!(
        line.push(1, Weight::EQUAL, cost, "x"),
        Err(Refused {
            limit: Limit::TooBig { cost, most },
            item: "x"
        })
    );
    assert_eq!((line.len(), line.accounts()), (0, 0));
    line.push(1, Weight::EQUAL, most, "y").unwrap();
    assert_eq!(line.pop().unwrap().item, "y");
}

#[test]
fn d9_work_without_bytes_costs_something_too() {
    let mut line = Drr::new(disk(), None).unwrap();
    for part in 0..100_000 {
        line.push(1, Weight::EQUAL, ByteSize::ZERO, part).unwrap();
    }
    line.push(2, Weight::EQUAL, ByteSize::ZERO, 0).unwrap();
    let before = (0..).find(|_| line.pop().unwrap().key == Some(2));
    assert_eq!(before, Some(256), "one round of 4 KiB each");
}

#[test]
fn d10_the_same_calls_give_the_same_order() {
    let own = Background {
        share: percent(20),
        cap: 10,
    };
    let mut line = Drr::new(disk(), Some(own)).unwrap();
    for (key, n, kib, count) in [
        ("carl", 1, 1024, 3),
        ("anna", 2, 512, 5),
        ("ben", 1, 1536, 2),
    ] {
        for part in 0..count {
            line.push(key, weight(n), ByteSize::kib(kib), part).unwrap();
        }
    }
    line.push_background(ByteSize::mib(1), 0).unwrap();
    let mut order = Vec::new();
    while let Some(work) = line.pop() {
        order.push((work.key.unwrap_or("-"), work.item));
    }
    assert_eq!(
        order,
        [
            ("carl", 0),
            // anna has twice the weight: 2 MiB in one turn
            ("anna", 0),
            ("anna", 1),
            ("anna", 2),
            ("anna", 3),
            // ben's piece costs 1.5 MiB, so he waits for his second turn
            ("carl", 1),
            // 4 MiB of customers, so the server's own MiB is due
            ("-", 0),
            ("anna", 4),
            ("ben", 0),
            ("carl", 2),
            ("ben", 1),
        ]
    );
}

#[test]
fn d11_the_work_of_one_account_keeps_its_order() {
    let mut rng = Rng(11);
    let mut line = Drr::new(disk(), None).unwrap();
    for part in 0..5000_u64 {
        let key = rng.below(7) as u32;
        let cost = ByteSize::new(rng.below(4 * MIB));
        line.push(key, weight(1 + key), cost, part).unwrap();
    }
    let mut last = BTreeMap::new();
    while let Some(work) = line.pop() {
        if let Some(before) = last.insert(work.key, work.item) {
            assert!(before < work.item, "{:?}: {before} first", work.key);
        }
    }
    assert_eq!(last.len(), 7);
}

/// A second line, written only from the rules at the head of `drr.rs`. It looks through a list for each step.
struct Slow {
    config: Config,
    share: u128,
    cap: usize,
    /// The ring: account, weight, deficit, whether its turn has begun, what waits.
    ring: Vec<(u32, u128, u128, bool, Vec<(u128, u64)>)>,
    own: Vec<(u128, u64)>,
    earned: u128,
}

impl Slow {
    fn cost(&self, cost: ByteSize) -> u128 {
        u128::from(cost.get().max(self.config.least_cost.get()))
    }

    fn push(&mut self, key: u32, weight: Weight, cost: ByteSize, item: u64) -> bool {
        let cost = self.cost(cost);
        let waiting: usize = self.ring.iter().map(|line| line.4.len()).sum();
        let could_come = self.config.max_keys - self.ring.len();
        let place = self.ring.iter().position(|line| line.0 == key);
        let free = match place {
            Some(at) => {
                self.ring[at].4.len() < self.config.per_key_cap
                    && waiting + could_come < self.config.total_cap
            }
            None => could_come > 0,
        };
        if cost > 8 * u128::from(self.config.quantum.get()) || !free {
            return false;
        }
        let at = place.unwrap_or_else(|| {
            self.ring.push((key, 0, 0, false, Vec::new()));
            self.ring.len() - 1
        });
        self.ring[at].1 = u128::from(weight.get());
        self.ring[at].4.push((cost, item));
        true
    }

    fn push_own(&mut self, cost: ByteSize, item: u64) -> bool {
        let cost = self.cost(cost);
        let free = self.own.len() < self.cap;
        if cost > 8 * u128::from(self.config.quantum.get()) || !free {
            return false;
        }
        self.own.push((cost, item));
        true
    }

    fn pop(&mut self) -> Option<(Option<u32>, u128, u64)> {
        let due = matches!(self.own.first(), Some((cost, _)) if self.earned >= cost * (1000 - self.share));
        while !due && !self.ring.is_empty() {
            let mut line = self.ring.remove(0);
            if !line.3 {
                line.2 += line.1 * u128::from(self.config.quantum.get());
                line.3 = true;
            }
            let (cost, item) = line.4[0];
            if cost > line.2 {
                line.3 = false;
                self.ring.push(line);
                continue;
            }
            line.2 -= cost;
            line.4.remove(0);
            let key = line.0;
            if !line.4.is_empty() {
                self.ring.insert(0, line);
            }
            if !self.own.is_empty() {
                self.earned += cost * self.share;
            }
            return Some((Some(key), cost, item));
        }
        if self.own.is_empty() {
            return None;
        }
        let (cost, item) = self.own.remove(0);
        self.earned = self.earned.saturating_sub(cost * (1000 - self.share));
        if self.own.is_empty() {
            self.earned = 0;
        }
        Some((None, cost, item))
    }
}

#[test]
fn d12_it_does_what_the_rules_say() {
    for seed in 0..2000 {
        let mut rng = Rng(seed);
        let max_keys = 1 + rng.below(8) as usize;
        let per_key_cap = 1 + rng.below(12) as usize;
        let quantum = 1 + rng.below(40);
        let config = Config {
            quantum: ByteSize::new(quantum),
            least_cost: ByteSize::new(1 + rng.below(quantum)),
            per_key_cap,
            total_cap: per_key_cap + max_keys - 1 + rng.below(30) as usize,
            max_keys,
        };
        let share = rng.below(901) as u16;
        let cap = 1 + rng.below(6) as usize;
        let own = Background {
            share: BackgroundShare::new(share).unwrap(),
            cap,
        };
        let mut line = Drr::new(config, Some(own)).unwrap();
        let mut slow = Slow {
            config,
            share: u128::from(share),
            cap,
            ring: Vec::new(),
            own: Vec::new(),
            earned: 0,
        };
        for step in 0..300_u64 {
            let cost = ByteSize::new(rng.below(9 * quantum + 1));
            match rng.below(5) {
                0..=2 => {
                    let key = rng.below(10) as u32;
                    let weight = weight(1 + rng.below(5) as u32);
                    assert_eq!(
                        line.push(key, weight, cost, step).is_ok(),
                        slow.push(key, weight, cost, step),
                        "seed {seed}, step {step}"
                    );
                }
                3 => assert_eq!(
                    line.push_background(cost, step).is_ok(),
                    slow.push_own(cost, step),
                    "seed {seed}, step {step}"
                ),
                _ => assert_eq!(
                    line.pop()
                        .map(|w| (w.key, u128::from(w.cost.get()), w.item)),
                    slow.pop(),
                    "seed {seed}, step {step}"
                ),
            }
        }
        while let Some(expected) = slow.pop() {
            let work = line
                .pop()
                .map(|w| (w.key, u128::from(w.cost.get()), w.item));
            assert_eq!(work, Some(expected), "seed {seed}, at the end");
        }
        assert_eq!(line.pop(), None, "seed {seed}");
    }
}

#[test]
fn d13_a_commit_of_20000_small_files_delays_the_others_by_one_round() {
    let mut line = Drr::new(leader(), None).unwrap();
    for file in 0..20_000 {
        line.push(0, Weight::EQUAL, ByteSize::new(1), file).unwrap();
    }
    let mut heavy = 0;
    for round in 0..20 {
        for key in 1..=1000 {
            line.push(key, Weight::EQUAL, ByteSize::new(1), round)
                .unwrap();
        }
        // one round: everybody once
        let got = bytes_of(&mut line, 1001);
        assert_eq!(got.len(), 1001, "round {round}");
        heavy += got[&Some(0)];
    }
    assert_eq!(heavy, 20);
    // when the others are quiet, the rest goes through without a break
    let got = bytes_of(&mut line, 19_980);
    assert_eq!(got[&Some(0)], 19_980);
}

#[test]
fn d14_a_bot_that_writes_as_fast_as_it_can_delays_nobody_by_more_than_one_turn() {
    let mut line = Drr::new(leader(), None).unwrap();
    let mut wait = BTreeMap::new();
    for part in 0..10 {
        line.push(0, Weight::EQUAL, ByteSize::new(1), part).unwrap();
    }
    for step in 0..50_000_u64 {
        // the bot fills its line again after each turn, and one of 50 others writes now and then
        line.push(0, Weight::EQUAL, ByteSize::new(1), step).unwrap();
        let person = 1 + (step % 50) as u32;
        if step % 3 == 0 && !wait.contains_key(&person) {
            line.push(person, Weight::EQUAL, ByteSize::new(1), step)
                .unwrap();
            wait.insert(person, step);
        }
        if let Some(Served { key: Some(key), .. }) = line.pop() {
            if let Some(since) = wait.remove(&key) {
                assert!(step - since <= 51, "{key} waited for {}", step - since);
            }
        }
    }
}

#[test]
fn numbers_that_cannot_work_stop_the_start() {
    let fails = |config, own| match Drr::<u32, u32>::new(config, own) {
        Ok(_) => panic!("it was taken"),
        Err(why) => why,
    };
    let zero = ByteSize::ZERO;
    let with = |change: fn(&mut Config)| {
        let mut config = small();
        change(&mut config);
        config
    };
    assert_eq!(
        fails(with(|c| c.quantum = ByteSize::ZERO), None),
        ConfigError::Quantum { asked: zero }
    );
    assert_eq!(
        fails(with(|c| c.quantum = ByteSize::MAX), None),
        ConfigError::Quantum {
            asked: ByteSize::MAX
        }
    );
    assert_eq!(
        fails(with(|c| c.least_cost = ByteSize::ZERO), None),
        ConfigError::LeastCost { asked: zero }
    );
    assert_eq!(
        fails(with(|c| c.least_cost = ByteSize::mib(2)), None),
        ConfigError::LeastCost {
            asked: ByteSize::mib(2)
        }
    );
    assert_eq!(
        fails(with(|c| c.per_key_cap = 0), None),
        ConfigError::NoPlaceForAPiece
    );
    assert_eq!(
        fails(with(|c| c.max_keys = 0), None),
        ConfigError::NoPlaceForAnAccount
    );
    assert_eq!(
        fails(with(|c| c.total_cap = 3), None),
        ConfigError::FewerPlacesThanAccounts {
            total_cap: 3,
            max_keys: 4
        }
    );
    // five of one account, and a place for each of the three others
    assert_eq!(
        fails(with(|c| c.total_cap = 7), None),
        ConfigError::AnAccountAloneFindsNoPlace {
            per_key_cap: 5,
            total_cap: 7,
            needs: 8
        }
    );
    let own = Background {
        share: BackgroundShare::ONLY_WHEN_IDLE,
        cap: 0,
    };
    assert_eq!(fails(small(), Some(own)), ConfigError::NoPlaceForTheServer);
    assert!(Weight::new(0).is_err() && Weight::new(65).is_err());
    assert!(BackgroundShare::new(901).is_err());
}

#[test]
fn the_highest_numbers_do_not_wrap() {
    let config = Config {
        quantum: ByteSize::tib(1),
        least_cost: ByteSize::new(1),
        ..small()
    };
    let own = Background {
        share: percent(90),
        cap: 5,
    };
    let mut line = Drr::new(config, Some(own)).unwrap();
    for part in 0..5 {
        line.push(1, weight(64), ByteSize::tib(8), part).unwrap();
        line.push(2, weight(1), ByteSize::tib(8), part).unwrap();
        line.push_background(ByteSize::tib(8), part).unwrap();
    }
    let got = bytes_of(&mut line, 15);
    for key in [None, Some(1), Some(2)] {
        assert_eq!(got[&key], 40 * 1024 * 1024 * MIB, "{key:?}");
    }
    assert!(line.is_empty());
}

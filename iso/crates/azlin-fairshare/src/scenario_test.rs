//! A server with a line of 10 Gbit/s and a thousand customers, second by second. Everything is computed, so two minutes
//! take a moment, and the same seed gives the same run.

use std::collections::BTreeMap;

use azlin_proto::units::{ByteSize, Millis, Throughput};

use crate::test_rng::Rng;
use crate::{Admit, Config, Direction, FairShare, LinkSample, Observed, Pacer, Reading, Weight};

const CAPACITY: u64 = 1_250_000_000;
const STEP: u64 = 100;
const HEAVY: u32 = 0;

/// The line, the decision each second, and the pacer that holds the accounts to it.
struct Server {
    share: FairShare<u32>,
    pacer: Pacer<u32>,
    now: u64,
}

impl Server {
    fn new() -> Server {
        Server {
            share: FairShare::new(Config::STANDARD).unwrap(),
            pacer: Pacer::new(Config::STANDARD.tick),
            now: 0,
        }
    }

    /// One second in which each account sends as many bytes as it says, if it can. When they send more than the line
    /// carries, everybody loses the same part, as in a network that knows no accounts. The answer is what arrived.
    fn second(&mut self, wants: &BTreeMap<u32, u64>) -> BTreeMap<u32, u64> {
        let mut arrived = BTreeMap::new();
        for _ in 0..1000 / STEP {
            self.now += STEP;
            let now = Millis::new(self.now);
            let sent: Vec<(u32, u64)> = wants
                .iter()
                .map(|(account, want)| {
                    let want = ByteSize::new(want * STEP / 1000);
                    match self.pacer.admit(account, Direction::Upload, want, now) {
                        Admit::Go(bytes) => (*account, bytes.get()),
                        Admit::Wait(_) => (*account, 0),
                    }
                })
                .collect();
            let all: u64 = sent.iter().map(|(_, bytes)| bytes).sum();
            let room = CAPACITY * STEP / 1000;
            for (account, bytes) in sent {
                let bytes = if all <= room {
                    bytes
                } else {
                    (u128::from(bytes) * u128::from(room) / u128::from(all)) as u64
                };
                let seen = self
                    .share
                    .observe(account, Direction::Upload, ByteSize::new(bytes));
                assert_eq!(seen, Observed::Counted);
                *arrived.entry(account).or_default() += bytes;
            }
        }
        let sample = |used| {
            Reading::Known(LinkSample {
                capacity: Throughput::bytes_per_sec(CAPACITY),
                used: Throughput::bytes_per_sec(used),
            })
        };
        let used = arrived.values().sum();
        let plan = self.share.tick(
            Millis::new(self.now),
            sample(1),
            sample(used),
            &|_: &u32| Weight::EQUAL,
        );
        self.pacer.follow(plan);
        arrived
    }
}

/// A thousand customers with 2 to 8 Mbit/s each. Together they need about half of the line.
fn light(seed: u64) -> BTreeMap<u32, u64> {
    let mut rng = Rng(seed);
    (1..=1000)
        .map(|account| (account, 250_000 + rng.below(750_000)))
        .collect()
}

fn with_heavy(mut wants: BTreeMap<u32, u64>) -> BTreeMap<u32, u64> {
    wants.insert(HEAVY, 2 * CAPACITY);
    wants
}

/// Whether each of the thousand got at least 99 % of what he wanted.
fn light_users_are_well(wants: &BTreeMap<u32, u64>, got: &BTreeMap<u32, u64>) -> bool {
    wants
        .iter()
        .filter(|(account, _)| **account != HEAVY)
        .all(|(account, want)| got[account] * 100 >= want * 99)
}

#[test]
fn f21_a_backup_as_fast_as_it_can_does_not_slow_a_thousand_others() {
    for seed in 0..5 {
        let few = light(seed);
        let needed: u64 = few.values().sum();
        let wants = with_heavy(few);
        let mut server = Server::new();
        for second in 0..120 {
            let got = server.second(&wants);
            if second < 6 {
                // the first seconds until the numbers are known
                continue;
            }
            assert!(
                light_users_are_well(&wants, &got),
                "seed {seed}, second {second}"
            );
            // He gets what they leave: they have a quarter more than they use, so that they can grow.
            let left = CAPACITY - needed;
            let least = CAPACITY - needed * 5 / 4;
            assert!(
                (least * 99 / 100..=left).contains(&got[&HEAVY]),
                "seed {seed}, second {second}: {} of {left}",
                got[&HEAVY]
            );
        }
    }
}

#[test]
fn f22_500_gb_go_at_full_speed_until_others_come_and_again_when_they_left() {
    let few = light(22);
    let alone = BTreeMap::from([(HEAVY, 2 * CAPACITY)]);
    let mut server = Server::new();

    for second in 0..30 {
        let got = server.second(&alone);
        assert!(got[&HEAVY] * 1000 >= CAPACITY * 999, "second {second}");
    }

    let all = with_heavy(few.clone());
    for second in 0..60 {
        let got = server.second(&all);
        if second >= 6 {
            assert!(light_users_are_well(&all, &got), "second {second}");
            let needed: u64 = few.values().sum();
            assert!(got[&HEAVY] <= CAPACITY - needed, "second {second}");
        }
    }

    let mut before = 0;
    for second in 0..30 {
        let got = server.second(&alone)[&HEAVY];
        // from second to second a little faster, and never slower again; the first second still has the old pace
        assert!(
            got * 1000 >= before * 999,
            "second {second}: {got} after {before}"
        );
        before = got;
        if second >= 10 {
            assert!(got * 10 >= CAPACITY * 9, "second {second}: {got}");
        }
    }
    assert!(before * 100 >= CAPACITY * 99, "{before}");
}

/// Ten accounts that all send as fast as they can, one of them over a hundred times as many bytes in flight. Everybody
/// ends with a tenth.
#[test]
fn whoever_pushes_harder_gets_no_more() {
    let mut wants: BTreeMap<u32, u64> = (0..10).map(|account| (account, CAPACITY)).collect();
    wants.insert(HEAVY, 100 * CAPACITY);
    let mut server = Server::new();
    let mut sums = BTreeMap::<u32, u64>::new();
    for second in 0..60 {
        let got = server.second(&wants);
        if second >= 10 {
            for (account, bytes) in got {
                *sums.entry(account).or_default() += bytes;
            }
        }
    }
    let least = *sums.values().min().unwrap();
    let most = *sums.values().max().unwrap();
    assert!(most * 100 <= least * 101, "{sums:?}");
}

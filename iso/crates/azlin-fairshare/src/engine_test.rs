use std::collections::BTreeMap;

use azlin_proto::units::{ByteSize, Millis, Secs, Throughput};

use super::{Config, ConfigError, FairShare, LinkSample, Observed, Reading};
use crate::plan::{Direction, Pace, Plan, SlowRate, Standing};
use crate::test_rng::Rng;
use crate::weight::{Permille, PlanWeights, Weight};

const MB: u64 = 1_000_000;
/// The account that uses the most in these tests.
const HEAVY: u32 = 0;

fn equal(_: &u32) -> Weight {
    Weight::EQUAL
}

fn sample(capacity: u64, used: u64) -> Reading {
    Reading::Known(LinkSample {
        capacity: Throughput::bytes_per_sec(capacity),
        used: Throughput::bytes_per_sec(used),
    })
}

fn at_most(rate: u64) -> Pace {
    Pace::AtMost(SlowRate::new(Throughput::bytes_per_sec(rate)).unwrap())
}

/// A line of `capacity` bytes per second, one second after the other. Uploads stay at zero.
struct Line {
    share: FairShare<u32>,
    capacity: u64,
    seconds: u64,
}

impl Line {
    fn new(capacity: u64, config: Config) -> Line {
        Line {
            share: FairShare::new(config).unwrap(),
            capacity,
            seconds: 0,
        }
    }

    fn see(&mut self, account: u32, bytes: u64) {
        let seen = self
            .share
            .observe(account, Direction::Download, ByteSize::new(bytes));
        assert_eq!(seen, Observed::Counted, "{account}");
    }

    /// One second in which these accounts got so many bytes, and the servers among themselves `others`.
    fn second_with(&mut self, moved: &[(u32, u64)], others: u64) -> Plan<u32> {
        for (account, bytes) in moved {
            self.see(*account, *bytes);
        }
        let used = moved.iter().map(|(_, bytes)| bytes).sum::<u64>() + others;
        self.tick(sample(self.capacity, used))
    }

    fn second(&mut self, moved: &[(u32, u64)]) -> Plan<u32> {
        self.second_with(moved, 0)
    }

    fn tick(&mut self, download: Reading) -> Plan<u32> {
        self.seconds += 1;
        self.share.tick(
            Millis::new(self.seconds * 1000),
            download,
            sample(self.capacity, 1),
            &equal,
        )
    }
}

/// `capacity` bytes per second, with one that uses half of it and a thousand who use the other half.
fn crowd(capacity: u64) -> Vec<(u32, u64)> {
    let mut moved = vec![(HEAVY, capacity / 2)];
    moved.extend((1..=1000).map(|light| (light, capacity / 2000)));
    moved
}

#[test]
fn one_customer_does_not_starve_another() {
    let mut line = Line::new(1000 * MB, Config::STANDARD);
    let plan = line.second(&[(HEAVY, 990 * MB), (1, 10 * MB)]);
    // the light one needs 10 MB/s and gets room to grow by a quarter
    assert_eq!(plan.slowed.len(), 1);
    assert_eq!(
        plan.pace(&HEAVY, Direction::Download),
        at_most(1000 * MB - 12_500_000)
    );
    assert_eq!(plan.pace(&1, Direction::Download), Pace::Free);
}

#[test]
fn f1_whoever_is_alone_is_not_slowed() {
    let mut line = Line::new(1000 * MB, Config::STANDARD);
    for _ in 0..10 {
        let plan = line.second(&[(HEAVY, 1000 * MB)]);
        assert_eq!(plan.download, Standing::Full);
        assert!(plan.slowed.is_empty());
    }
}

#[test]
fn f2_up_to_80_percent_nobody_is_slowed() {
    let mut line = Line::new(1000 * MB, Config::STANDARD);
    for _ in 0..5 {
        let plan = line.second(&[(HEAVY, 700 * MB), (1, 100 * MB)]);
        assert_eq!(plan, Plan::free());
    }
    let plan = line.second(&[(HEAVY, 700 * MB), (1, 100 * MB + 1)]);
    assert_eq!(plan.download, Standing::Full);
}

#[test]
fn f3_a_thousand_light_users_are_not_touched() {
    let mut line = Line::new(1000 * MB, Config::STANDARD);
    let plan = line.second(&crowd(1000 * MB));
    assert!(plan.slowed.keys().eq([&HEAVY]));
    assert_eq!(
        plan.pace(&HEAVY, Direction::Download),
        at_most(1000 * MB - 625 * MB)
    );
}

#[test]
fn f6_weights_shift_the_parts_and_a_plan_without_one_has_the_weight_of_everybody() {
    let weights = PlanWeights::new(BTreeMap::from([("big", Weight::new(3000).unwrap())]));
    assert_eq!(weights.of(&"big").get(), 3 * weights.of(&"new").get());
    assert_eq!(weights.of(&"new"), Weight::EQUAL);

    let by_plan = |account: &u32| weights.of(if *account == 2 { &"big" } else { &"small" });
    let mut share = FairShare::new(Config::STANDARD).unwrap();
    let mut paces = [Pace::Free; 2];
    for second in 1..=10 {
        // both send as fast as they may, and the line gives them what fits
        let ask = paces.map(|pace| match pace {
            Pace::Free => 800 * MB,
            Pace::AtMost(rate) => rate.get(),
        });
        let all = (ask[0] + ask[1]).max(800 * MB);
        let got = ask.map(|bytes| bytes * 800 / (all / MB));
        for (account, bytes) in [1, 2].into_iter().zip(got) {
            assert_eq!(
                share.observe(account, Direction::Upload, ByteSize::new(bytes)),
                Observed::Counted
            );
        }
        let plan = share.tick(
            Millis::new(second * 1000),
            sample(800 * MB, 1),
            sample(800 * MB, got[0] + got[1]),
            &by_plan,
        );
        paces = [1, 2].map(|account| plan.pace(&account, Direction::Upload));
    }
    assert_eq!(paces, [at_most(200 * MB), at_most(600 * MB)]);
}

#[test]
fn f10_a_line_at_the_border_does_not_change_its_mind_every_second() {
    let mut line = Line::new(1000, Config::STANDARD);
    let mut said = Vec::new();
    for second in 0..20 {
        let used = if second % 2 == 0 { 790 } else { 810 };
        said.push(line.second(&[(1, used / 2), (2, used / 2)]).download);
    }
    assert_eq!(said[0], Standing::Room);
    assert!(said[1..].iter().all(|s| *s == Standing::Full), "{said:?}");
    assert_eq!(line.second(&[(1, 700)]).download, Standing::Full);
    assert_eq!(line.second(&[(1, 699)]).download, Standing::Room);
}

#[test]
fn f11_nobody_is_slowed_to_a_standstill() {
    let mut line = Line::new(MB, Config::STANDARD);
    let all: Vec<_> = (0..100).map(|account| (account, MB / 100)).collect();
    let plan = line.second(&all);
    // 10 kB/s for each would be the fair part
    assert_eq!(plan.slowed.len(), 100);
    for account in 0..100 {
        assert_eq!(
            plan.pace(&account, Direction::Download),
            Pace::AtMost(Config::STANDARD.least)
        );
    }
}

#[test]
fn f13_whoever_is_held_back_gets_faster_when_the_others_leave() {
    let mut line = Line::new(1000 * MB, Config::STANDARD);
    let mut plan = line.second(&crowd(1000 * MB));
    let mut before = 0;
    for _ in 0..20 {
        let Pace::AtMost(rate) = plan.pace(&HEAVY, Direction::Download) else {
            break;
        };
        assert!(rate.get() > before, "faster in each second");
        before = rate.get();
        plan = line.second(&[(HEAVY, rate.get())]);
    }
    assert!(before > 980 * MB, "{before}");
}

#[test]
fn f13_whoever_uses_less_than_he_may_is_not_taken_for_one_who_wants_more() {
    let mut line = Line::new(1000 * MB, Config::STANDARD);
    let plan = line.second(&crowd(1000 * MB));
    assert_eq!(plan.slowed.len(), 1);
    // he may have 375 MB/s and uses 180, so nobody is held back and the line has room
    let mut moved = crowd(1000 * MB);
    moved[0].1 = 180 * MB;
    assert_eq!(line.second(&moved), Plan::free());
}

#[test]
fn f14_the_table_has_an_end_and_the_heavy_one_stays_in_it() {
    let config = Config {
        max_accounts: 1000,
        ..Config::STANDARD
    };
    let mut line = Line::new(1000 * MB, config);
    let mut next = 1;
    for _ in 0..200 {
        let mut moved = vec![(HEAVY, 900 * MB)];
        moved.extend((next..next + 100).map(|account| (account, MB)));
        next += 100;
        let plan = line.second(&moved);
        assert!(line.share.accounts() <= 1000);
        assert_ne!(plan.pace(&HEAVY, Direction::Download), Pace::Free);
    }
    assert!(line.share.stats().forgotten_for_others > 18_000);
    assert_eq!(line.share.stats().no_place, 0);
}

#[test]
fn f14_a_flood_of_new_accounts_does_not_push_out_the_one_that_is_slowed() {
    let config = Config {
        max_accounts: 1000,
        ..Config::STANDARD
    };
    let mut line = Line::new(1000 * MB, config);
    line.second(&crowd(1000 * MB)[..500]);
    let told = (5000..15_000)
        .filter(|account| {
            line.share
                .observe(*account, Direction::Download, ByteSize::new(1000))
                == Observed::NoPlace
        })
        .count();
    assert_eq!(told, 9500, "500 places were free");
    assert_eq!(line.share.stats().no_place, 9500);
    assert_eq!(line.share.accounts(), 1000);
    let plan = line.second(&[(HEAVY, 990 * MB)]);
    assert_ne!(plan.pace(&HEAVY, Direction::Download), Pace::Free);
}

#[test]
fn whoever_is_quiet_for_a_minute_is_forgotten() {
    let mut line = Line::new(1000 * MB, Config::STANDARD);
    line.second(&crowd(1000 * MB));
    assert_eq!(line.share.accounts(), 1001);
    for _ in 0..59 {
        line.second(&[(1, MB)]);
    }
    assert_eq!(line.share.accounts(), 1001);
    line.second(&[(1, MB)]);
    assert_eq!(line.share.accounts(), 1);
}

#[test]
fn f17_downloads_and_uploads_are_shared_separately() {
    let mut share = FairShare::new(Config::STANDARD).unwrap();
    for (account, bytes) in [(HEAVY, 900 * MB), (1, 100 * MB)] {
        for direction in [Direction::Download, Direction::Upload] {
            // of the uploads only a tenth
            let bytes = match direction {
                Direction::Download => bytes,
                Direction::Upload => bytes / 10,
            };
            assert_eq!(
                share.observe(account, direction, ByteSize::new(bytes)),
                Observed::Counted
            );
        }
    }
    let plan = share.tick(
        Millis::new(1000),
        sample(1000 * MB, 1000 * MB),
        sample(1000 * MB, 100 * MB),
        &equal,
    );
    assert_eq!(
        (plan.download, plan.upload),
        (Standing::Full, Standing::Room)
    );
    assert_eq!(plan.pace(&HEAVY, Direction::Download), at_most(875 * MB));
    assert_eq!(plan.pace(&HEAVY, Direction::Upload), Pace::Free);
}

#[test]
fn a_counter_that_cannot_be_read_is_not_an_empty_line() {
    let mut line = Line::new(1000 * MB, Config::STANDARD);
    let before = line.second(&crowd(1000 * MB));
    // a network card that does not say how fast it is says 0
    for unread in [Reading::NotKnown, sample(0, 750 * MB), sample(0, 0)] {
        for (account, bytes) in crowd(750 * MB) {
            line.see(account, bytes);
        }
        let plan = line.tick(unread);
        assert_eq!(plan.download, Standing::NotKnown);
        assert_eq!(plan.slowed, before.slowed, "it stays as it was decided");
    }
    assert_eq!(line.share.stats().not_known, 3);
    // and with the counter back it goes on from there
    assert_eq!(line.second(&crowd(750 * MB)).download, Standing::Full);

    let mut line = Line::new(1000 * MB, Config::STANDARD);
    line.see(HEAVY, 1000 * MB);
    line.see(1, 1000 * MB);
    let plan = line.tick(Reading::NotKnown);
    assert!(plan.slowed.is_empty(), "nobody is slowed without a reason");
}

#[test]
fn what_the_servers_send_to_each_other_takes_room_but_at_most_half_of_the_line() {
    let mut line = Line::new(1000 * MB, Config::STANDARD);
    let plan = line.second_with(&[(HEAVY, 600 * MB), (1, 100 * MB)], 300 * MB);
    assert_eq!(plan.pace(&HEAVY, Direction::Download), at_most(575 * MB));

    let mut line = Line::new(1000 * MB, Config::STANDARD);
    let plan = line.second_with(&[(HEAVY, 200 * MB), (1, 8 * MB)], 792 * MB);
    // he would like 250 MB/s, and there are 500 for the customers
    assert_eq!(plan.download, Standing::Full);
    assert!(plan.slowed.is_empty());
}

#[test]
fn a_tick_that_comes_too_early_decides_about_no_one() {
    let mut line = Line::new(1000 * MB, Config::STANDARD);
    let before = line.second(&crowd(1000 * MB));
    line.see(HEAVY, 5 * MB);
    for ms in [0, 500, 1000, 1010, 1499] {
        let early = line.share.tick(
            Millis::new(ms),
            sample(1000 * MB, 1),
            sample(1000 * MB, 1),
            &equal,
        );
        assert_eq!(early, before, "{ms}");
    }
    assert_eq!(line.share.stats().early, 5);
    // the bytes were not lost: with them it is 375 MB in this second, all that he may have
    let mut moved = crowd(1000 * MB);
    moved[0].1 = 370 * MB;
    assert_eq!(line.second(&moved).slowed, before.slowed);
}

#[test]
fn f20_the_same_calls_give_the_same_plans() {
    let run = || {
        let mut rng = Rng(20);
        let mut line = Line::new(100 * MB, Config::STANDARD);
        (0..300)
            .map(|_| {
                let moved: Vec<(u32, u64)> = (0..rng.below(40))
                    .map(|_| (rng.below(60) as u32, rng.below(8 * MB)))
                    .collect();
                line.second(&moved)
            })
            .collect::<Vec<_>>()
    };
    let plans = run();
    assert_eq!(plans, run());
    assert!(plans.iter().any(|plan| !plan.slowed.is_empty()));
    assert!(plans.iter().any(|plan| plan.download == Standing::Room));
}

#[test]
fn numbers_that_cannot_work_stop_the_start() {
    let standard = Config::STANDARD;
    let fails = |config| FairShare::<u32>::new(config).map(|_| ()).unwrap_err();
    let same = Permille::new(800).unwrap();
    assert_eq!(
        fails(Config {
            room_below: same,
            ..standard
        }),
        ConfigError::Borders {
            full_above: same,
            room_below: same
        }
    );
    assert_eq!(
        fails(Config {
            tick: Millis::ZERO,
            ..standard
        }),
        ConfigError::NoTick
    );
    assert_eq!(
        fails(Config {
            max_accounts: 0,
            ..standard
        }),
        ConfigError::NoAccounts
    );
    assert_eq!(
        fails(Config {
            wants_more_from: Permille::new(0).unwrap(),
            ..standard
        }),
        ConfigError::EverybodyWantsMore
    );
    assert!(Permille::new(1001).is_err());
    assert!(Weight::new(0).is_err() && Weight::new(Weight::MOST + 1).is_err());
    assert_eq!(standard.idle_after, Secs::mins(1));
}

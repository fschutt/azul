use std::collections::BTreeMap;

use azlin_proto::units::{ByteSize, Millis, Throughput};

use super::{Admit, Pacer};
use crate::plan::{Direction, Grant, Pace, Plan, SlowRate, Standing, Standstill};
use crate::test_rng::Rng;

const SECOND: Millis = Millis::new(1000);

fn plan(slowed: &[(u32, u64)]) -> Plan<u32> {
    Plan {
        download: Standing::Full,
        upload: Standing::Room,
        slowed: slowed
            .iter()
            .map(|(account, rate)| {
                let grant = Grant {
                    download: Pace::AtMost(
                        SlowRate::new(Throughput::bytes_per_sec(*rate)).unwrap(),
                    ),
                    upload: Pace::Free,
                };
                (*account, grant)
            })
            .collect::<BTreeMap<_, _>>(),
    }
}

/// The slowest rate there is still ends every wait. RED when somebody can be slowed to 0.
#[test]
fn nobody_is_slowed_to_zero() {
    assert_eq!(SlowRate::new(Throughput::bytes_per_sec(0)), Err(Standstill));
    let mut pacer = pacer(&[(1, 1)]);
    assert_eq!(asks(&mut pacer, 1, 1, 0), 0);
    assert_eq!(asks(&mut pacer, 1, 1, 1000), 1);
}

fn pacer(slowed: &[(u32, u64)]) -> Pacer<u32> {
    let mut pacer = Pacer::new(SECOND);
    pacer.follow(plan(slowed));
    pacer
}

/// The bytes that go, 0 while it waits.
fn asks(pacer: &mut Pacer<u32>, account: u32, want: u64, ms: u64) -> u64 {
    match pacer.admit(
        &account,
        Direction::Download,
        ByteSize::new(want),
        Millis::new(ms),
    ) {
        Admit::Go(bytes) => {
            assert!(bytes.get() <= want);
            bytes.get()
        }
        Admit::Wait(time) => {
            assert!(time > Millis::ZERO);
            0
        }
    }
}

#[test]
fn f15_nobody_gets_more_than_his_rate_and_one_burst_in_any_second() {
    for seed in 0..50 {
        let mut rng = Rng(seed);
        let rate = 1000 + rng.below(1_000_000);
        let mut pacer = pacer(&[(1, rate)]);
        let mut went = Vec::new();
        let mut now = 0;
        while now < 10_000 {
            let want = rng.below(3 * rate);
            went.push((now, asks(&mut pacer, 1, want, now)));
            // now and then he is quiet for a while and saves up
            now += if rng.below(200) == 0 {
                2500
            } else {
                rng.below(50)
            };
        }
        for (at, _) in &went {
            let second: u64 = went
                .iter()
                .filter(|(ms, _)| (*at..at + 1000).contains(ms))
                .map(|(_, bytes)| bytes)
                .sum();
            assert!(second <= 2 * rate, "seed {seed}, {at} ms: {second}");
        }
        let all: u64 = went.iter().map(|(_, bytes)| bytes).sum();
        assert!(all > rate * 5, "seed {seed}: he gets his rate, {all}");
    }
}

#[test]
fn f16_whoever_is_not_slowed_never_waits() {
    let mut pacer = pacer(&[(1, 1000)]);
    for ms in 0..100 {
        assert_eq!(asks(&mut pacer, 2, u64::MAX, ms), u64::MAX);
        let upload = pacer.admit(&1, Direction::Upload, ByteSize::gib(1), Millis::new(ms));
        assert_eq!(
            upload,
            Admit::Go(ByteSize::gib(1)),
            "only his downloads are slowed"
        );
    }
}

#[test]
fn whoever_opens_a_hundred_connections_gets_no_more_than_somebody_with_one() {
    let mut pacer = pacer(&[(1, 1_000_000), (2, 1_000_000)]);
    let mut many = 0;
    let mut one = 0;
    for ms in 0..20_000 {
        for _connection in 0..100 {
            many += asks(&mut pacer, 1, 50_000, ms);
        }
        one += asks(&mut pacer, 2, 50_000, ms);
    }
    assert!(many.abs_diff(one) <= 50_000, "{many} against {one}");
    assert!((19_900_000..=20_000_000).contains(&many), "{many}");
}

#[test]
fn after_the_time_that_was_told_it_goes_on() {
    for rate in [1, 7, 999, 65_536, 1_250_000_000] {
        let mut pacer = pacer(&[(1, rate)]);
        let mut now = 5;
        for step in 0..100 {
            let ask = |pacer: &mut Pacer<u32>, now| {
                pacer.admit(&1, Direction::Download, ByteSize::mib(4), Millis::new(now))
            };
            if let Admit::Wait(time) = ask(&mut pacer, now) {
                if time > Millis::new(1) {
                    let early = ask(&mut pacer, now + time.get() - 1);
                    assert_eq!(early, Admit::Wait(Millis::new(1)), "{rate}, step {step}");
                }
                now += time.get();
                assert!(
                    matches!(ask(&mut pacer, now), Admit::Go(bytes) if !bytes.is_zero()),
                    "{rate}, step {step}"
                );
            }
        }
    }
}

#[test]
fn an_hour_of_silence_saves_up_one_burst() {
    let mut pacer = pacer(&[(1, 1000)]);
    assert_eq!(asks(&mut pacer, 1, 1, 0), 0, "the bucket begins empty");
    assert_eq!(asks(&mut pacer, 1, 1_000_000, 3_600_000), 1000);
    assert_eq!(asks(&mut pacer, 1, 1_000_000, 3_600_000), 0);
}

#[test]
fn a_new_rate_counts_from_the_moment_it_comes() {
    let mut pacer = pacer(&[(1, 1000)]);
    assert_eq!(asks(&mut pacer, 1, 100, 0), 0);
    pacer.follow(plan(&[(1, 100)]));
    // 500 ms with the old rate, and the smaller bucket holds 100
    assert_eq!(asks(&mut pacer, 1, 1000, 500), 100);
    assert_eq!(asks(&mut pacer, 1, 1000, 1000), 50);
}

#[test]
fn a_clock_that_goes_back_brings_no_bytes() {
    let mut pacer = pacer(&[(1, 1000)]);
    assert_eq!(asks(&mut pacer, 1, 1, 5000), 0);
    for _ in 0..100 {
        assert_eq!(asks(&mut pacer, 1, 100, 1000), 0);
        assert_eq!(asks(&mut pacer, 1, 100, 5000), 0);
    }
    assert_eq!(asks(&mut pacer, 1, 1000, 6000), 1000);
}

#[test]
fn there_is_a_bucket_only_for_whoever_is_slowed() {
    let mut pacer = pacer(&[(1, 1000), (2, 1000)]);
    for account in 0..1000 {
        asks(&mut pacer, account, 10, 1);
    }
    assert_eq!(pacer.buckets.len(), 2);
    pacer.follow(plan(&[(2, 500)]));
    assert_eq!(pacer.buckets.len(), 1);
    pacer.follow(Plan::free());
    assert_eq!(pacer.buckets.len(), 0);
}

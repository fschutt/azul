//! S34A-10: what the capacity page shows is exact and fixed in size.

use azlin_proto::units::Millis;

use super::support::{acct, limits, req, t, SeededRng};
use crate::batcher::{BatchLimits, Batcher};
use crate::stats::{PeakMeter, WaitHistogram, PEAK_SLOTS, PEAK_WINDOW, WAIT_BUCKETS};

#[test]
fn s34a_10_stats_for_the_capacity_page() {
    let mut b: Batcher<u64> = Batcher::new(limits(2, 4, 1 << 20, 100, 1_000));
    assert_eq!(b.stats().batches, 0);
    assert_eq!(b.stats().requests, 0);
    assert_eq!(b.stats().max_queued, 0);
    assert_eq!(b.stats().waits.total(), 0);
    assert_eq!(b.stats().peak_per_second.peak(), 0);

    // 10 requests, one cancelled: 9 leave, in batches of 4, 4 and 1
    for i in 0..10u64 {
        b.push(req((i % 3) as u8, i, 10, i), t(0)).unwrap();
    }
    assert_eq!(b.stats().max_queued, 10);
    assert!(b.cancel(&acct(0), &super::support::rid(0)));
    let mut batches = 0;
    let mut requests = 0;
    while let Some(batch) = b.poll(t(2)) {
        batches += 1;
        requests += batch.requests.len();
    }
    assert_eq!((batches, requests), (3, 9));
    assert_eq!(b.stats().batches, 3);
    assert_eq!(b.stats().requests, 9);
    assert_eq!(
        b.stats().max_queued,
        10,
        "the most queued at once is a high-water mark"
    );
    assert_eq!(b.stats().waits.total(), 9);
    assert_eq!(b.stats().peak_per_second.peak(), 9);

    // pushes refused or cancelled are not counted as anything polled
    assert!(b.push(req(1, 1_000, 10, 0), t(5)).is_ok());
    assert!(!b.cancel(&acct(1), &super::support::rid(77)));
    assert_eq!(b.stats().requests, 9);
}

/// A request's wait (the poll time minus its arrival) lands in its log2 bucket: 0 ms in bucket 0, 1 ms in bucket 1,
/// 2 and 3 ms in bucket 2, 4 to 7 ms in bucket 3, and so on.
#[test]
fn s34a_10_the_wait_histogram_puts_a_wait_in_its_log2_bucket() {
    for (wait, bucket) in [
        (0u64, 0usize),
        (1, 1),
        (2, 2),
        (3, 2),
        (4, 3),
        (7, 3),
        (8, 4),
        (100, 7),
        (500, 9),
        (511, 9),
        (512, 10),
        (1_000, 10),
        (1_023, 10),
        (1_024, 11),
        (1 << 21, 22),
        ((1 << 22) - 1, 22),
        (1 << 22, 23),
        (u64::MAX, 23),
    ] {
        assert_eq!(
            WaitHistogram::bucket_of(Millis::new(wait)),
            bucket,
            "a wait of {wait} ms"
        );
    }
    assert_eq!(WAIT_BUCKETS, 24);

    // through the batcher: six requests that waited 1,000, 500, 100, 4, 1 and 0 ms at the poll of t = 1,000
    let mut b: Batcher<u64> = Batcher::new(BatchLimits::default());
    for (i, arrival) in [0u64, 500, 900, 996, 999, 1_000].into_iter().enumerate() {
        b.push(req(1, i as u64, 10, i as u64), t(arrival)).unwrap();
    }
    let batch = b
        .poll(t(1_000))
        .expect("the oldest has waited far past the deadline");
    assert_eq!(batch.requests.len(), 6);
    let waits = &b.stats().waits;
    for bucket in 0..WAIT_BUCKETS {
        let expected = u64::from([0usize, 1, 3, 7, 9, 10].contains(&bucket));
        assert_eq!(waits.count(bucket), expected, "bucket {bucket}");
    }
    assert_eq!(waits.total(), 6);
    assert_eq!(
        waits.count(WAIT_BUCKETS + 5),
        0,
        "no such bucket, no requests"
    );

    // a wait past the last bucket saturates into it
    let mut b: Batcher<u64> = Batcher::new(BatchLimits::default());
    b.push(req(1, 1, 10, 1), t(0)).unwrap();
    b.poll(t(1 << 40)).expect("deadline");
    assert_eq!(b.stats().waits.count(WAIT_BUCKETS - 1), 1);
}

/// The highest count of requests polled inside any 1,000 ms window, against a brute-force computation.
fn brute_peak(events: &[(u64, u32)]) -> u32 {
    let window = PEAK_WINDOW.get();
    events
        .iter()
        .enumerate()
        .map(|(i, (start, _))| {
            events
                .iter()
                .skip(i)
                .take_while(|(at, _)| at - start < window)
                .map(|(_, count)| *count)
                .sum::<u32>()
        })
        .max()
        .unwrap_or(0)
}

#[test]
fn s34a_10_peak_per_second_matches_a_brute_force_computation() {
    for seed in 0..60 {
        let mut rng = SeededRng::new(seed);
        let k = 2 + rng.below(19) as u32;
        let mut b: Batcher<u64> = Batcher::new(limits(2, k, 1 << 20, 1_000, 100_000));
        let mut events = Vec::new();
        let mut now = 0u64;
        let mut id = 0u64;
        for _ in 0..1_500 {
            now += 10 + rng.below(31);
            for _ in 0..rng.below(11) {
                id += 1;
                b.push(req(rng.below(5) as u8, id, 10, id), t(now)).unwrap();
            }
            while let Some(batch) = b.poll(t(now)) {
                events.push((now, batch.requests.len() as u32));
            }
        }
        assert!(
            events.len() > 100,
            "seed {seed}: the stream polled {} batches",
            events.len()
        );
        assert_eq!(
            b.stats().peak_per_second.peak(),
            brute_peak(&events),
            "seed {seed}"
        );
    }
}

/// The window is `[a, a + 1,000)`: polls 999 ms apart share a window, polls 1,000 ms apart do not.
#[test]
fn s34a_10_the_window_boundary_is_exact() {
    let mut m = PeakMeter::default();
    m.record(t(0), 5);
    m.record(t(999), 7);
    m.record(t(1_000), 3);
    assert_eq!(
        m.peak(),
        12,
        "0 and 999 share a window, 999 and 1,000 share one holding 10"
    );

    let mut m = PeakMeter::default();
    m.record(t(0), 5);
    m.record(t(1_000), 7);
    assert_eq!(m.peak(), 7, "0 and 1,000 are 1,000 ms apart: two windows");

    // a poll of no requests (a batch of the leader's own entries) adds nothing and expires what is old
    let mut m = PeakMeter::default();
    m.record(t(0), 5);
    m.record(t(500), 0);
    m.record(t(1_200), 4);
    assert_eq!(m.peak(), 5);
}

/// Everything is fixed in size: the histogram is an array, and the peak meter never keeps more than `PEAK_SLOTS` records,
/// however many batches one window sees; past that its two oldest records merge, which never understates the peak.
#[test]
fn s34a_10_everything_is_fixed_in_size() {
    assert_eq!(
        std::mem::size_of::<WaitHistogram>(),
        WAIT_BUCKETS * std::mem::size_of::<u64>()
    );

    // a long run: no growth with time
    let mut b: Batcher<u64> = Batcher::new(limits(2, 3, 1 << 20, 1_000, 100_000));
    for round in 0..2_000u64 {
        for i in 0..3 {
            b.push(req(1, round * 3 + i, 10, i), t(round * 7)).unwrap();
        }
        b.poll(t(round * 7)).expect("a full batch");
    }
    assert!(b.stats().peak_per_second.slots() <= PEAK_SLOTS);
    assert_eq!(b.stats().batches, 2_000);

    // 3,000 batches inside one millisecond: the records merge, the sum does not change
    let mut b: Batcher<u64> = Batcher::new(limits(2, 1, 1 << 20, 10_000, 100_000));
    for i in 0..3_000u64 {
        b.push(req(1, i, 10, i), t(0)).unwrap();
    }
    for _ in 0..3_000 {
        b.poll(t(0)).expect("a full batch of one");
    }
    assert!(b.stats().peak_per_second.slots() <= PEAK_SLOTS);
    assert_eq!(
        b.stats().peak_per_second.peak(),
        3_000,
        "merging never understates the peak"
    );
}

//! The monitoring rules: what makes a disk suspect, what drains it, what takes it out at once.

use crate::disklife::monitor::*;
use crate::inventory::age_weight_milli;

const HOUR: i64 = 3600;
const T0: i64 = 1_800_000_000;

/// A healthy disk sampled every 10 minutes for `n` samples, ending at `T0`.
fn week(n: usize) -> Vec<Sample> {
    (0..n)
        .map(|i| Sample {
            at: T0 - (n - 1 - i) as i64 * 600,
            reallocated: Some(2),
            pending: Some(0),
            offline_uncorrectable: Some(0),
            io_errors: 0,
            io_errors_raw: 0,
            scrub_bad: 0,
            read_ms: Some(12),
            siblings_read_ms: Some(11),
            temp_c: Some(38),
            power_on_hours: Some(20_000),
            smart_failed: false,
        })
        .collect()
}

fn run(h: &[Sample]) -> Assessment {
    assess(h, &Faults::default(), &Limits::default())
}

#[test]
fn a_quiet_week_is_ok_at_the_weight_of_its_age() {
    let a = run(&week(1008));
    assert_eq!(a.level, Level::Ok, "{:?}", a.reasons);
    assert!(a.reasons.is_empty());
    assert_eq!(a.weight_milli, age_weight_milli(20_000));
    assert!(!a.hot);
    assert_eq!(run(&[]).level, Level::Ok);
}

#[test]
fn any_growth_of_a_counter_in_a_week_makes_a_disk_suspect_and_lowers_its_weight() {
    let mut h = week(1008);
    h.last_mut().unwrap().pending = Some(1);
    let a = run(&h);
    assert_eq!(a.level, Level::Suspect);
    assert!(
        a.reasons.iter().any(|r| r.contains("197")),
        "{:?}",
        a.reasons
    );
    assert_eq!(a.weight_milli, 500);
}

#[test]
fn growth_past_a_limit_drains_each_of_the_five_counters() {
    let l = Limits::default();
    let cases: Vec<(&str, Box<dyn Fn(&mut Sample, u64)>, u64)> = vec![
        (
            "5",
            Box::new(|s: &mut Sample, g: u64| s.reallocated = Some(2 + g)),
            l.reallocated_week,
        ),
        (
            "197",
            Box::new(|s: &mut Sample, g: u64| s.pending = Some(g)),
            l.pending_week,
        ),
        (
            "198",
            Box::new(|s: &mut Sample, g: u64| s.offline_uncorrectable = Some(g)),
            l.offline_uncorrectable_week,
        ),
        (
            "I/O errors",
            Box::new(|s: &mut Sample, g: u64| s.io_errors = g),
            l.io_errors_week,
        ),
        (
            "scrub",
            Box::new(|s: &mut Sample, g: u64| s.scrub_bad = g),
            l.scrub_bad_week,
        ),
    ];
    for (name, set, limit) in cases {
        let mut h = week(1008);
        set(h.last_mut().unwrap(), limit);
        let a = run(&h);
        assert_eq!(a.level, Level::Suspect, "{name} at its limit");
        set(h.last_mut().unwrap(), limit + 1);
        let a = run(&h);
        assert_eq!(a.level, Level::Drain, "{name} past its limit");
        assert!(
            a.reasons.iter().any(|r| r.contains(name)),
            "{name}: {:?}",
            a.reasons
        );
    }
}

#[test]
fn growth_older_than_a_week_no_longer_counts() {
    // pending sectors jumped eight days ago and stayed there
    let mut h: Vec<Sample> = week(1300);
    for s in h.iter_mut() {
        s.pending = Some(if s.at < T0 - 8 * 24 * HOUR { 0 } else { 5 });
    }
    assert_eq!(run(&h).level, Level::Ok);
    // the same jump two days ago drains
    for s in h.iter_mut() {
        s.pending = Some(if s.at < T0 - 2 * 24 * HOUR { 0 } else { 9 });
    }
    assert_eq!(run(&h).level, Level::Drain);
}

#[test]
fn a_counter_the_disk_stopped_reporting_is_not_a_finding() {
    let mut h = week(100);
    h.last_mut().unwrap().pending = None;
    assert_eq!(run(&h).level, Level::Ok);
}

#[test]
fn reads_much_slower_than_the_siblings_make_a_disk_suspect_then_drain_it() {
    let l = Limits::default();
    let slow = |h: &mut Vec<Sample>, n: usize| {
        let len = h.len();
        for s in h[len - n..].iter_mut() {
            s.read_ms = Some(200);
            s.siblings_read_ms = Some(40);
        }
    };
    let mut h = week(1008);
    slow(&mut h, l.latency_suspect_run - 1);
    assert_eq!(run(&h).level, Level::Ok, "a short burst is not a pattern");
    let mut h = week(1008);
    slow(&mut h, l.latency_suspect_run);
    let a = run(&h);
    assert_eq!(a.level, Level::Suspect);
    assert!(
        a.reasons.iter().any(|r| r.contains("slower")),
        "{:?}",
        a.reasons
    );
    let mut h = week(1008);
    slow(&mut h, l.latency_drain_run);
    assert_eq!(run(&h).level, Level::Drain);
    // four times the siblings, but under the floor: nobody waits
    let mut h = week(1008);
    for s in h.iter_mut() {
        s.read_ms = Some(40);
        s.siblings_read_ms = Some(10);
    }
    assert_eq!(run(&h).level, Level::Ok);
    // an idle interval breaks the run
    let mut h = week(1008);
    slow(&mut h, l.latency_suspect_run);
    let n = h.len();
    h[n - 3].read_ms = None;
    assert_eq!(run(&h).level, Level::Ok);
}

#[test]
fn failed_writes_a_vanished_disk_and_read_timeouts_take_it_out_at_once() {
    let h = week(10);
    let l = Limits::default();
    let out = |f: Faults| assess(&h, &f, &l).level;
    assert_eq!(
        out(Faults {
            write_failed: true,
            ..Faults::default()
        }),
        Level::OutNow
    );
    assert_eq!(
        out(Faults {
            vanished: true,
            ..Faults::default()
        }),
        Level::OutNow
    );
    assert_eq!(
        out(Faults {
            read_timeouts: l.read_timeouts_out,
            ..Faults::default()
        }),
        Level::OutNow
    );
    assert_eq!(
        out(Faults {
            read_timeouts: l.read_timeouts_out - 1,
            ..Faults::default()
        }),
        Level::Ok
    );
}

#[test]
fn a_failed_smart_verdict_drains_and_heat_only_alerts() {
    let mut h = week(10);
    h.last_mut().unwrap().smart_failed = true;
    assert_eq!(run(&h).level, Level::Drain);
    let mut h = week(10);
    h.last_mut().unwrap().temp_c = Some(56);
    let a = run(&h);
    assert_eq!(a.level, Level::Ok);
    assert!(a.hot);
}

#[test]
fn an_old_suspect_disk_keeps_the_lower_of_both_weights() {
    let mut h = week(10);
    for s in h.iter_mut() {
        s.power_on_hours = Some(70_000);
    }
    assert_eq!(run(&h).weight_milli, 500);
    h.last_mut().unwrap().pending = Some(1);
    assert_eq!(run(&h).weight_milli, 500);
    let mut h = week(10);
    for s in h.iter_mut() {
        s.power_on_hours = Some(0);
    }
    h.last_mut().unwrap().pending = Some(1);
    assert_eq!(run(&h).weight_milli, 500, "suspect caps a new disk too");
}

#[test]
fn a_counter_that_restarts_at_boot_keeps_its_running_total() {
    assert_eq!(advance(10, 5, 7), 12);
    assert_eq!(advance(10, 5, 5), 10);
    assert_eq!(
        advance(10, 5, 2),
        12,
        "the kernel's count restarted at boot"
    );
    assert_eq!(advance(u64::MAX - 1, 0, 5), u64::MAX, "saturates");
}

#[test]
fn the_history_keeps_a_week_and_a_bounded_number_of_samples() {
    let mut h = Vec::new();
    for i in 0..2000i64 {
        keep(
            &mut h,
            Sample {
                at: T0 + i * 600,
                ..Sample::default()
            },
        );
    }
    assert!(h.len() <= MAX_SAMPLES);
    let newest = h.last().unwrap().at;
    assert!(h.first().unwrap().at >= newest - WEEK - HOUR);
    assert!(h.windows(2).all(|w| w[0].at < w[1].at), "oldest first");
    // the next sample keeps the whole week
    let mut h = week(1008);
    let n = h.len();
    keep(
        &mut h,
        Sample {
            at: T0 + 600,
            ..Sample::default()
        },
    );
    assert_eq!(h.len(), n + 1);
}

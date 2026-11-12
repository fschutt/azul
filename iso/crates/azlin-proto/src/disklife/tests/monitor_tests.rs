//! The monitoring rules: what makes a disk suspect, what drains it, what takes it out at once.

use crate::disklife::monitor::*;
use crate::inventory::age_weight_milli;
use crate::units::UnixSecs;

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
            smart_seen: 0,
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

/// The verdict at the newest sample's time (T0 with none).
fn run(h: &[Sample]) -> Assessment {
    let now = h.last().map_or(T0, |s| s.at);
    assess(
        h,
        &Faults::default(),
        &Limits::default(),
        UnixSecs::new(now),
    )
}

#[test]
fn a_quiet_week_is_ok_at_the_weight_of_its_age() {
    let a = run(&week(1008));
    assert_eq!(a.level, Level::Ok, "{:?}", a.reasons);
    assert!(a.reasons.is_empty());
    assert_eq!(a.weight_milli, age_weight_milli(20_000));
    assert!(!a.hot);
}

/// TESTREVIEW27 monitor_tests.rs:40 (pins-bug): no observation was "healthy" - an empty history
/// was Ok, and `assess` took no `now`, so a history whose last sample was days old was judged as
/// if current. No reading is a finding: suspect (a lower weight, the reason shown), never Ok.
#[test]
fn a_disk_without_a_reading_for_a_day_is_not_ok() {
    let none = run(&[]);
    assert_eq!(none.level, Level::Suspect, "{:?}", none.reasons);
    assert!(
        none.reasons.iter().any(|r| r.contains("not been read")),
        "{:?}",
        none.reasons
    );
    let h = week(1008);
    let fresh = assess(
        &h,
        &Faults::default(),
        &Limits::default(),
        UnixSecs::new(T0 + 23 * HOUR),
    );
    assert_eq!(fresh.level, Level::Ok, "{:?}", fresh.reasons);
    let stale = assess(
        &h,
        &Faults::default(),
        &Limits::default(),
        UnixSecs::new(T0 + 3 * 24 * HOUR),
    );
    assert_eq!(stale.level, Level::Suspect, "{:?}", stale.reasons);
    assert!(
        stale
            .reasons
            .iter()
            .any(|r| r.contains("no reading of the disk for 72 h")),
        "{:?}",
        stale.reasons
    );
    assert_eq!(stale.weight_milli, 500);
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

/// X-DELTA-NODE3-1: the scrubs' weekly count takes the shards the disk would not hand over (a scrub
/// unlists them and their group rebuilds them) next to the ones whose bytes failed their check: it
/// is the counter `Step::bad_needles` feeds. One to four of them in a week make the disk suspect (a
/// lower weight in the next map) and the reason says what is counted; five drain it. Before the
/// shards that could not be read were kept for good, counted at every round and rebuilt by nobody.
#[test]
fn x_delta_node3_1_one_to_four_unreadable_needles_in_a_week_make_a_disk_suspect_and_five_drain_it()
{
    let limit = Limits::default().scrub_bad_week;
    assert_eq!(limit, 4, "the limit the doc of the counter names");
    for n in 1..=limit {
        let mut h = week(1008);
        h.last_mut().unwrap().scrub_bad = n;
        let a = run(&h);
        assert_eq!(a.level, Level::Suspect, "{n} in a week: {:?}", a.reasons);
        assert!(
            a.reasons.iter().any(|r| r.contains("unreadable needles")),
            "{n}: the reason does not say what is counted: {:?}",
            a.reasons
        );
        assert_eq!(a.weight_milli, 500, "{n}: a lower weight");
    }
    let mut h = week(1008);
    h.last_mut().unwrap().scrub_bad = limit + 1;
    assert_eq!(run(&h).level, Level::Drain);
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
fn one_sample_without_a_counter_is_not_a_finding() {
    let mut h = week(100);
    h.last_mut().unwrap().pending = None;
    assert_eq!(run(&h).level, Level::Ok, "one failed read is no sign");
}

/// K5 (TESTREVIEW27): a SMART counter the disk reported for days and then stops reporting for
/// a day is a finding (its SMART reads may be failing), never "nothing grew". Before the fix such a
/// disk stayed Ok and was never suspect.
#[test]
fn a_counter_that_stops_reporting_after_reporting_is_a_finding() {
    let mut h = week(1008);
    let newest = h.last().unwrap().at;
    for s in h.iter_mut() {
        s.pending = if s.at <= newest - 25 * HOUR {
            Some(2)
        } else {
            None
        };
    }
    let a = run(&h);
    assert_eq!(
        a.level,
        Level::Suspect,
        "K5: a silent counter reads as Ok: {:?}",
        a.reasons
    );
    assert!(
        a.reasons
            .iter()
            .any(|r| r.contains("197") && r.contains("stopped reporting")),
        "{:?}",
        a.reasons
    );
}

/// REVIEW28 P2-6: the finding looked for the counter's last reading inside the week the history holds,
/// so on day 8 after SMART broke it found none and the disk was Ok again. The history remembers which
/// counters the disk ever reported (`smart_seen`, carried by `keep`), so a counter that stopped is a
/// finding for as long as it stays silent; one that never reported is not.
#[test]
fn p2_6_a_counter_silent_for_longer_than_the_week_is_still_a_finding() {
    // ten days of a look every 3 hours, through `keep` as the node keeps its history
    let history = |pending: &dyn Fn(i64) -> Option<u64>, offline: Option<u64>| {
        let mut h = Vec::new();
        for i in 0..80i64 {
            let at = T0 - (79 - i) * 3 * HOUR;
            keep(
                &mut h,
                Sample {
                    at,
                    reallocated: Some(2),
                    pending: pending(at),
                    offline_uncorrectable: offline,
                    ..Sample::default()
                },
            );
        }
        h
    };
    // SMART 197 is read for the first two days and never again
    let h = history(&|at| (at <= T0 - 8 * 24 * HOUR).then_some(2), Some(0));
    assert!(
        h.iter().all(|s| s.pending.is_none()),
        "no reading of 197 is left in the week the history holds"
    );
    assert!(h.first().unwrap().at >= T0 - WEEK - HOUR);
    let a = run(&h);
    assert_eq!(a.level, Level::Suspect, "{:?}", a.reasons);
    assert!(
        a.reasons
            .iter()
            .any(|r| r.contains("197") && r.contains("stopped reporting")),
        "{:?}",
        a.reasons
    );
    // a counter the disk reports to the end is no finding, and neither is one it never reported
    // (a SAS drive without 198, a dev disk)
    let quiet = history(&|_| Some(2), None);
    assert_eq!(run(&quiet).level, Level::Ok, "{:?}", run(&quiet).reasons);
    let never = history(&|_| None, None);
    assert_eq!(run(&never).level, Level::Ok, "{:?}", run(&never).reasons);
    let mut none = Vec::new();
    for i in 0..80i64 {
        keep(
            &mut none,
            Sample {
                at: T0 - (79 - i) * 3 * HOUR,
                ..Sample::default()
            },
        );
    }
    assert_eq!(run(&none).level, Level::Ok, "{:?}", run(&none).reasons);
    assert_eq!(none.last().unwrap().smart_seen, 0);
    assert_eq!(h.last().unwrap().smart_seen, 1 | 2 | 4);
    // a history file from before the field reads, with nothing remembered
    let old: Sample = serde_json::from_str(r#"{"at":1,"pending":2}"#).unwrap();
    assert_eq!((old.pending, old.smart_seen), (Some(2), 0));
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
    let out = |f: Faults| assess(&h, &f, &l, UnixSecs::new(T0)).level;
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

// ---- the bound across a server's disks ----------------------------------------------------

/// A server of `n` quiet disks.
fn server(n: usize) -> Vec<ServerDisk> {
    (0..n).map(|_| ServerDisk::default()).collect()
}

fn drains(d: &mut ServerDisk, symptom: Symptom) {
    d.findings.push(Finding {
        level: Level::Drain,
        symptom,
        reason: format!("{symptom:?} grew past its limit"),
    });
}

fn level(d: &ServerDisk) -> Level {
    verdict(d.findings.clone(), None, &Limits::default()).level
}

fn draining(disks: &[ServerDisk]) -> Vec<usize> {
    (0..disks.len())
        .filter(|i| level(&disks[*i]) >= Level::Drain)
        .collect()
}

/// The same symptom on most of a server's disks at the same time is the server's: a controller,
/// a backplane, a cable or the kernel, not ten disks failing together (the kernel's I/O error
/// counter once grew on every disk alike, and ten of eleven disks were advised to drain). No
/// disk drains for it; the bound names it, so the node pages instead.
#[test]
fn the_same_symptom_on_most_disks_at_once_is_the_server_s_and_drains_none() {
    let mut disks = server(11);
    for d in disks.iter_mut().take(10) {
        drains(d, Symptom::IoErrors);
    }
    let b = bound_server(&mut disks, 2);
    assert_eq!(
        b.server_wide,
        vec![ServerWide {
            symptom: Symptom::IoErrors,
            disks: 10,
            of: 11
        }]
    );
    assert!(draining(&disks).is_empty(), "{:?}", draining(&disks));
    assert!(b.held.is_empty());
    let reasons = verdict(disks[0].findings.clone(), None, &Limits::default()).reasons;
    assert!(
        reasons.iter().any(|r| r.contains("10 of 11")),
        "the disk's row says why it does not drain: {reasons:?}"
    );
}

/// No more disks of a server are advised to drain at once than the layout's parity can lose:
/// with 4+2 two. The worst go first; the rest wait (suspect, with the reason) for the next
/// look after a drain is done.
#[test]
fn at_most_the_parity_s_disks_of_a_server_are_advised_to_drain_at_once() {
    let mut disks = server(12);
    drains(&mut disks[3], Symptom::Pending);
    drains(&mut disks[5], Symptom::Reallocated);
    drains(&mut disks[5], Symptom::ScrubBad);
    drains(&mut disks[8], Symptom::ScrubBad);
    let b = bound_server(&mut disks, 2);
    assert!(b.server_wide.is_empty(), "{:?}", b.server_wide);
    assert_eq!(
        draining(&disks),
        vec![3, 5],
        "the disk with two findings first, then by bay"
    );
    assert_eq!(b.held, vec![8]);
    assert_eq!(level(&disks[8]), Level::Suspect);
    let reasons = verdict(disks[8].findings.clone(), None, &Limits::default()).reasons;
    assert!(reasons.iter().any(|r| r.contains("waits")), "{reasons:?}");
}

/// A disk out already (its writes failed) and one the map drains count against the cap.
#[test]
fn disks_out_or_draining_already_count_against_the_cap() {
    let mut disks = server(12);
    disks[0].findings.push(Finding {
        level: Level::OutNow,
        symptom: Symptom::WriteFailed,
        reason: "writes to it failed".into(),
    });
    drains(&mut disks[4], Symptom::Pending);
    drains(&mut disks[7], Symptom::Pending);
    let b = bound_server(&mut disks, 2);
    assert_eq!(draining(&disks), vec![0, 4]);
    assert_eq!(b.held, vec![7]);
    let mut disks = server(12);
    disks[1].draining = true;
    disks[2].draining = true;
    drains(&mut disks[4], Symptom::Pending);
    let b = bound_server(&mut disks, 2);
    assert!(draining(&disks).is_empty());
    assert_eq!(b.held, vec![4]);
}

/// An advice given at an earlier look keeps its place: a worse disk found later waits, so the
/// drains under way are not swapped around every ten minutes.
#[test]
fn an_advice_given_before_keeps_its_place_under_the_cap() {
    let mut disks = server(12);
    drains(&mut disks[2], Symptom::Pending);
    drains(&mut disks[2], Symptom::Reallocated);
    drains(&mut disks[6], Symptom::Pending);
    drains(&mut disks[9], Symptom::Pending);
    disks[9].advised_before = true;
    disks[6].advised_before = true;
    let b = bound_server(&mut disks, 2);
    assert_eq!(draining(&disks), vec![6, 9]);
    assert_eq!(b.held, vec![2]);
}

/// A symptom a few disks share is theirs: two of twelve with I/O errors both drain.
#[test]
fn a_symptom_a_few_disks_share_is_still_theirs() {
    let mut disks = server(12);
    drains(&mut disks[1], Symptom::IoErrors);
    drains(&mut disks[2], Symptom::IoErrors);
    let b = bound_server(&mut disks, 2);
    assert!(b.server_wide.is_empty());
    assert_eq!(draining(&disks), vec![1, 2]);
    assert!(b.held.is_empty());
}

// ---- TR27-T5: no reading of a disk is a finding that ends with a reading, not with a day count --------------

/// The looks the node makes: one sample every 10 minutes from `from` to `to`, kept as the node keeps them
/// (`keep`: a week and an hour, the SMART counters ever reported carried), each with a SMART reading while
/// `smart` holds for its time and none otherwise (smartctl broke, init's health file is a day old).
fn looks(h: &mut Vec<Sample>, from: i64, to: i64, smart: impl Fn(i64) -> bool) {
    let mut at = from;
    while at <= to {
        let read = smart(at);
        keep(
            h,
            Sample {
                at,
                reallocated: read.then_some(2),
                pending: read.then_some(0),
                offline_uncorrectable: read.then_some(0),
                temp_c: read.then_some(38),
                power_on_hours: read.then_some(20_000),
                read_ms: Some(12),
                siblings_read_ms: Some(11),
                ..Default::default()
            },
        );
        at += 600;
    }
}

/// The verdict at the newest look, the way `look` judges: at the time of the sample it just took.
fn judged(h: &[Sample]) -> Assessment {
    let now = h.last().map_or(T0, |s| s.at);
    assess(
        h,
        &Faults::default(),
        &Limits::default(),
        UnixSecs::new(now),
    )
}

/// TR27-T5 (the dead rule): `look` takes the sample at `now` and judges at `now`, so "the newest sample is
/// over a day old" never held where the monitor runs, and a disk whose SMART reads fail for days was judged
/// Ok on its other counters. A disk that gave a reading and then gives none is suspect from a day on, at day
/// 8 as at day 2 - the 7-day history no longer forgets it - and it is Ok again the look a reading returns.
#[test]
fn tr27_t5_a_disk_whose_smart_stays_silent_for_eight_days_stays_suspect_until_a_reading_returns() {
    let mut h = Vec::new();
    let dead_from = T0 + DAY_SECS;
    let reads = |at: i64| at <= dead_from;
    looks(&mut h, T0, dead_from, reads);
    assert_eq!(judged(&h).level, Level::Ok, "a day of readings");
    // 23 hours without a reading: one failed read is no sign
    looks(&mut h, dead_from + 600, dead_from + 23 * HOUR, reads);
    assert_eq!(judged(&h).level, Level::Ok, "{:?}", judged(&h).reasons);
    // 25 hours: a finding
    looks(
        &mut h,
        dead_from + 23 * HOUR + 600,
        dead_from + 25 * HOUR,
        reads,
    );
    let a = judged(&h);
    assert_eq!(a.level, Level::Suspect, "{:?}", a.reasons);
    assert!(
        a.reasons
            .iter()
            .any(|r| r.contains("no reading of the disk")),
        "{:?}",
        a.reasons
    );
    // day 2 .. day 8 after the first look: still suspect at each, however long it lasts
    for day in 2..=9 {
        let to = dead_from + day * DAY_SECS;
        let from = h.last().map_or(T0, |s| s.at) + 600;
        looks(&mut h, from, to, reads);
        let a = judged(&h);
        assert_eq!(a.level, Level::Suspect, "day {day}: {:?}", a.reasons);
        assert!(
            a.reasons.iter().any(|r| r.contains("no reading")),
            "day {day}: {:?}",
            a.reasons
        );
    }
    // the history holds a week: the last reading is long out of it, the finding stays
    assert!(
        h.iter().all(|s| s.reallocated.is_none()),
        "no reading is left in the kept week"
    );
    // a reading returns: Ok at that look
    let back = h.last().map_or(T0, |s| s.at) + 600;
    looks(&mut h, back, back, |_| true);
    let a = judged(&h);
    assert_eq!(a.level, Level::Ok, "{:?}", a.reasons);
}

/// TR27-T5: a disk that never gave a SMART reading (a virtual machine's, a directory in process mode, a SAS
/// drive that reports none of these counters) has no reading to lose: it stays Ok for as long as it looks the
/// same, whatever the week.
#[test]
fn tr27_t5_a_disk_that_never_gave_a_reading_is_not_suspect_for_its_silence() {
    let mut h = Vec::new();
    looks(&mut h, T0, T0 + 9 * DAY_SECS, |_| false);
    let a = judged(&h);
    assert_eq!(a.level, Level::Ok, "{:?}", a.reasons);
}

/// The seconds of a day, for the loops above.
const DAY_SECS: i64 = 86_400;

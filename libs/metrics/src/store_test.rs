use crate::{
    model::{Key, Kind, Refusal},
    retention::{Retention, KEEP_BOUNDS, TIERS},
    store::{Bucket, Point, Store, TierId},
    Limits,
};

fn key(name: &str) -> Key {
    Key::new(name, &[], &Limits::default()).unwrap()
}

const T0: u64 = 1_800_000_000 - 1_800_000_000 % 86_400;

#[test]
fn the_tiers_are_one_static_table() {
    assert_eq!(TIERS[0].step, 60);
    assert_eq!(TIERS[0].keep, 48 * 3600);
    assert_eq!(TIERS[1].step, 900);
    assert_eq!(TIERS[1].keep, 30 * 86_400);
    assert_eq!(TIERS[2].step, 86_400);
    assert_eq!(TIERS[2].keep, 2 * 365 * 86_400);
    for pair in TIERS.windows(2) {
        assert_eq!(pair[1].step % pair[0].step, 0, "a bucket is made of whole buckets");
    }
    let r = Retention::default();
    assert_eq!((r.raw_keep, r.mid_keep, r.long_keep), (TIERS[0].keep, TIERS[1].keep, TIERS[2].keep));
}

#[test]
fn a_setting_is_held_to_its_bounds() {
    let (r, moved) = Retention::checked(10, 400 * 86_400 * 2, 1);
    assert_eq!(r.raw_keep, KEEP_BOUNDS[0].0);
    assert_eq!(r.mid_keep, KEEP_BOUNDS[1].1);
    assert!(r.long_keep >= r.mid_keep, "a tier never keeps less than the one under it");
    assert!(moved.contains(&"raw") && moved.contains(&"middle") && moved.contains(&"long"));
    let (same, none) = Retention::checked(TIERS[0].keep, TIERS[1].keep, TIERS[2].keep);
    assert_eq!(same, Retention::default());
    assert!(none.is_empty());
}

#[test]
fn a_point_is_cut_to_the_minute_and_a_second_one_replaces_it() {
    let mut store = Store::standard();
    let k = key("a");
    store.push(&k, Kind::Gauge, T0 + 61, 1.0).unwrap();
    store.push(&k, Kind::Gauge, T0 + 100, 2.0).unwrap();
    let series = store.get(&k).unwrap();
    assert_eq!(series.raw, vec![Point { t: T0 + 60, v: 2.0 }]);
}

#[test]
fn points_arriving_out_of_order_are_sorted() {
    let mut store = Store::standard();
    let k = key("a");
    for t in [300, 60, 180, 120] {
        store.push(&k, Kind::Gauge, T0 + t, t as f64).unwrap();
    }
    let ts: Vec<u64> = store.get(&k).unwrap().raw.iter().map(|p| p.t - T0).collect();
    assert_eq!(ts, vec![60, 120, 180, 300]);
}

#[test]
fn old_raw_points_fold_into_quarter_hour_buckets() {
    let mut store = Store::standard();
    let k = key("a");
    // three days of minutes, value = the minute of the day / 100
    for minute in 0..(3 * 24 * 60) {
        store.push(&k, Kind::Gauge, T0 + minute * 60, (minute % 100) as f64).unwrap();
    }
    store.compact(T0 + 3 * 86_400);
    let series = store.get(&k).unwrap();
    assert!(!series.mid.is_empty());
    let newest = series.raw.last().unwrap().t;
    let oldest_raw = series.raw.first().unwrap().t;
    assert!(newest - oldest_raw >= TIERS[0].keep - TIERS[1].step * 2, "at least the raw keep stays raw");
    assert!(newest - oldest_raw <= TIERS[0].keep + TIERS[1].step);
    // no time is in two tiers
    let last_mid = series.mid.last().unwrap();
    assert!(last_mid.t + TIERS[1].step <= oldest_raw);
    // the buckets hold 15 points each, but the first one may be a part
    assert!(series.mid.iter().skip(1).all(|b| b.count == 15));
}

#[test]
fn a_bucket_keeps_mean_min_max_last_and_count() {
    let mut store = Store::standard();
    let k = key("a");
    // 15 minutes of one bucket: values 1..=15
    for i in 0..15u64 {
        store.push(&k, Kind::Gauge, T0 + i * 60, (i + 1) as f64).unwrap();
    }
    // then enough later time to fold it
    store.push(&k, Kind::Gauge, T0 + 4 * 86_400, 0.0).unwrap();
    store.compact(T0 + 4 * 86_400);
    let b = store.get(&k).unwrap().mid[0];
    assert_eq!((b.t, b.count), (T0, 15));
    assert!((b.mean - 8.0).abs() < 1e-9);
    assert_eq!((b.min, b.max, b.last), (1.0, 15.0, 15.0));
    assert_eq!(b.last_t, T0 + 14 * 60);
}

#[test]
fn old_middle_buckets_fold_into_days_and_the_oldest_are_dropped() {
    let mut store = Store::standard();
    let k = key("a");
    // one point per day for 800 days
    for day in 0..800u64 {
        store.push(&k, Kind::Gauge, T0 + day * 86_400, day as f64).unwrap();
    }
    let now = T0 + 800 * 86_400;
    store.compact(now);
    let s = store.get(&k).unwrap();
    assert!(s.raw.len() <= 3, "only the last days are raw");
    assert!(s.mid.len() >= 28 && s.mid.len() <= 32, "about 30 days of middle buckets: {}", s.mid.len());
    // two years of days: nothing older than 730 days is kept
    let oldest = s.long.first().unwrap().t;
    assert!(now - oldest <= TIERS[2].keep + 86_400, "{}", (now - oldest) / 86_400);
    assert!(s.long.len() >= 690, "{}", s.long.len());
}

#[test]
fn a_late_point_goes_straight_into_its_bucket() {
    let mut store = Store::standard();
    let k = key("a");
    store.push(&k, Kind::Gauge, T0 + 10 * 86_400, 1.0).unwrap();
    // five days older than the raw keep: belongs to a middle bucket
    store.push(&k, Kind::Gauge, T0 + 5 * 86_400, 7.0).unwrap();
    let s = store.get(&k).unwrap();
    assert_eq!(s.raw.len(), 1);
    assert_eq!(s.mid.len(), 1);
    assert_eq!(s.mid[0].mean, 7.0);
    // and a point older than the middle tier's keep goes to a day bucket
    store.push(&k, Kind::Gauge, T0 - 30 * 86_400, 9.0).unwrap();
    assert_eq!(store.get(&k).unwrap().long.len(), 1);
}

#[test]
fn a_counter_bucket_keeps_its_last_value() {
    let mut store = Store::standard();
    let k = key("c");
    for i in 0..15u64 {
        store.push(&k, Kind::Counter, T0 + i * 60, 100.0 + i as f64 * 10.0).unwrap();
    }
    store.push(&k, Kind::Counter, T0 + 5 * 86_400, 1000.0).unwrap();
    store.compact(T0 + 5 * 86_400);
    let b = store.get(&k).unwrap().mid[0];
    assert_eq!(b.last, 240.0);
}

#[test]
fn the_number_of_series_is_capped_with_a_diagnostic() {
    let limits = Limits { series: 3, ..Limits::default() };
    let mut store = Store::new(limits.clone(), Retention::default());
    for i in 0..3 {
        store.push(&key(&format!("m{i}")), Kind::Gauge, T0, 1.0).unwrap();
    }
    let refusal = store.push(&key("m3"), Kind::Gauge, T0, 1.0).unwrap_err();
    assert_eq!(refusal, Refusal::TooManySeries { max: 3 });
    // a series that is there takes points as before
    store.push(&key("m0"), Kind::Gauge, T0 + 60, 2.0).unwrap();
    assert_eq!(store.len(), 3);
}

#[test]
fn a_number_that_is_not_finite_is_refused() {
    let mut store = Store::standard();
    assert_eq!(store.push(&key("a"), Kind::Gauge, T0, f64::NAN), Err(Refusal::NotFinite));
    assert!(store.is_empty());
}

#[test]
fn a_bucket_read_twice_does_not_count_twice() {
    let mut store = Store::standard();
    let k = key("a");
    let bucket = Bucket { t: T0, mean: 5.0, min: 1.0, max: 9.0, last: 6.0, last_t: T0 + 800, count: 15 };
    store.merge_bucket(&k, Kind::Gauge, TierId::Middle, bucket).unwrap();
    store.merge_bucket(&k, Kind::Gauge, TierId::Middle, bucket).unwrap();
    let s = store.get(&k).unwrap();
    assert_eq!(s.mid.len(), 1);
    assert_eq!(s.mid[0].count, 15);
}

#[test]
fn compaction_reports_whether_it_has_work() {
    let mut store = Store::standard();
    let k = key("a");
    store.push(&k, Kind::Gauge, T0, 1.0).unwrap();
    assert!(!store.needs_compaction(T0 + 3600));
    assert!(store.needs_compaction(T0 + 4 * 86_400));
    store.compact(T0 + 4 * 86_400);
    assert!(!store.needs_compaction(T0 + 4 * 86_400));
}

#[test]
fn a_series_with_nothing_left_is_removed() {
    let mut store = Store::standard();
    store.push(&key("a"), Kind::Gauge, T0, 1.0).unwrap();
    store.compact(T0 + 3 * 365 * 86_400);
    assert!(store.is_empty());
}

/// 1 January 2100.
const FAR: u64 = 4_102_444_800;

#[test]
fn a_point_with_a_time_in_the_future_changes_nothing_about_another_series() {
    let mut store = Store::standard();
    let (wrong, right) = (key("wrong"), key("right"));
    store.push(&right, Kind::Gauge, T0, 1.0).unwrap();
    store.push(&wrong, Kind::Gauge, FAR, 1.0).unwrap();
    store.push(&right, Kind::Gauge, T0 + 60, 2.0).unwrap();
    assert!(!store.needs_compaction(T0 + 60));
    store.compact(T0 + 60);
    assert_eq!(store.get(&right).unwrap().raw, vec![Point { t: T0, v: 1.0 }, Point { t: T0 + 60, v: 2.0 }]);
    assert_eq!(store.newest(T0 + 60), T0 + 60);
}

#[test]
fn with_a_clock_a_series_goes_on_after_a_point_in_the_future() {
    let mut store = Store::standard();
    let k = key("a");
    store.push(&k, Kind::Gauge, FAR, 1.0).unwrap();
    store.set_clock(T0);
    store.push(&k, Kind::Gauge, T0, 2.0).unwrap();
    let series = store.get(&k).unwrap();
    assert_eq!((series.raw_until(T0), series.last_until(T0)), (&[Point { t: T0, v: 2.0 }][..], Some(Point { t: T0, v: 2.0 })));
}

/// One server that sends names without end does not keep the numbers of the others out: their alarms would have nothing to look at.
#[test]
fn a_server_that_sends_names_without_end_takes_no_place_from_the_others() {
    let mut store = Store::new(Limits { series: 12, ..Limits::default() }, Retention::default());
    let of = |server: &str, name: &str| Key::new(name, &[("server", server)], &Limits::default()).unwrap();
    for minute in 0..5 {
        store.push(&of("loud", "server.cpu.pct"), Kind::Gauge, T0 + minute * 60, 1.0).unwrap();
    }
    let flood = |store: &mut Store, from: usize| (from..from + 50).filter(|n| store.push(&of("loud", &format!("made.up.{n}")), Kind::Gauge, T0 + 300, 1.0).is_ok()).count();
    assert_eq!(flood(&mut store, 0), 11, "alone it has the whole store");
    // Two servers that are new: each gets what it has, up to its share.
    for (server, names) in [("new", 3), ("second", 4)] {
        for n in 0..names {
            store.push(&of(server, &format!("server.n{n}")), Kind::Gauge, T0 + 300, 1.0).unwrap_or_else(|why| panic!("{server} {n}: {why}"));
        }
    }
    assert_eq!(flood(&mut store, 100), 0);
    let count = |server: &str| store.iter().filter(|(key, _)| key.label("server") == Some(server)).count();
    assert_eq!((count("loud"), count("new"), count("second"), store.len()), (5, 3, 4, 12));
    assert!(store.get(&of("loud", "server.cpu.pct")).is_some(), "the numbers of a while stay, a name that was made up goes");
    // And still so after the old points were folded.
    store.compact(T0 + 300);
    assert!(store.push(&of("loud", "one.more"), Kind::Gauge, T0 + 300, 1.0).is_err());
    store.push(&of("new", "server.n9"), Kind::Gauge, T0 + 300, 1.0).unwrap();
}

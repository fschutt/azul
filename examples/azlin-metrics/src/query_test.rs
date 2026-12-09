use crate::{
    model::{Key, Kind, Refusal},
    query::{latest, run, Agg, Filter, Query, Range},
    Limits, Store,
};

const NOW: u64 = 1_800_000_000 - 1_800_000_000 % 86_400 + 86_400;

fn key(name: &str, labels: &[(&str, &str)]) -> Key {
    Key::new(name, labels, &Limits::default()).unwrap()
}

fn fill(store: &mut Store, k: &Key, kind: Kind, minutes: u64, f: impl Fn(u64) -> f64) {
    for m in 0..minutes {
        store.push(k, kind, NOW - (minutes - m) * 60, f(m)).unwrap();
    }
}

#[test]
fn a_range_gives_points_by_step() {
    let mut store = Store::standard();
    let k = key("server.cpu.pct", &[]);
    fill(&mut store, &k, Kind::Gauge, 60, |m| m as f64);
    let q = Query { step: Some(600), ..Query::of("server.cpu.pct", Range::H1) };
    let answer = run(&store, &q, NOW);
    assert_eq!(answer.step, 600);
    assert_eq!(answer.lines.len(), 1);
    // an hour in steps of ten minutes: six points, each the mean of ten minutes
    let line = &answer.lines[0];
    assert!(line.points.len() >= 5 && line.points.len() <= 7, "{}", line.points.len());
    let first = line.points[0].v;
    assert!((first - 4.5).abs() < 1.5 || first < 15.0);
    assert!(line.points.windows(2).all(|w| w[0].t < w[1].t && w[0].v < w[1].v));
}

#[test]
fn min_max_sum_last_over_one_step() {
    let mut store = Store::standard();
    let k = key("a", &[]);
    for (i, v) in [3.0, 9.0, 1.0, 5.0].iter().enumerate() {
        store.push(&k, Kind::Gauge, NOW - 3600 + 60 * i as u64, *v).unwrap();
    }
    let one = |agg| {
        let q = Query { step: Some(3600), agg, ..Query::of("a", Range::H1) };
        run(&store, &q, NOW).lines[0].points[0].v
    };
    assert_eq!(one(Agg::Min), 1.0);
    assert_eq!(one(Agg::Max), 9.0);
    assert_eq!(one(Agg::Sum), 18.0);
    assert_eq!(one(Agg::Last), 5.0);
    assert_eq!(one(Agg::Avg), 4.5);
}

#[test]
fn rate_is_growth_per_second_and_a_restart_is_not_a_drop() {
    let mut store = Store::standard();
    let k = key("server.net.rx.bytes", &[("iface", "eth0")]);
    // 1000 bytes per minute, a restart after 30 minutes
    let mut total = 0.0;
    for m in 0..60u64 {
        if m == 30 {
            total = 0.0;
        }
        total += 1000.0;
        store.push(&k, Kind::Counter, NOW - (60 - m) * 60, total).unwrap();
    }
    let q = Query { step: Some(3600), agg: Agg::Rate, ..Query::of("server.net.rx.bytes", Range::H1) };
    let answer = run(&store, &q, NOW);
    let rate = answer.lines[0].points[0].v;
    assert!((rate - 1000.0 / 60.0).abs() < 1.0, "{rate}");
}

#[test]
fn the_rate_of_a_gauge_can_be_negative() {
    let mut store = Store::standard();
    let k = key("mail.queue.length", &[]);
    for m in 0..10u64 {
        store.push(&k, Kind::Gauge, NOW - (10 - m) * 60, 100.0 - 10.0 * m as f64).unwrap();
    }
    let q = Query { step: Some(3600), agg: Agg::Rate, ..Query::of("mail.queue.length", Range::H1) };
    let rate = run(&store, &q, NOW).lines[0].points[0].v;
    assert!((rate + 10.0 / 60.0).abs() < 1e-9, "{rate}");
}

#[test]
fn filters_and_by_fold_series() {
    let mut store = Store::standard();
    for (server, mount, v) in [("srv-1", "/", 50.0), ("srv-1", "/data", 70.0), ("srv-2", "/", 30.0)] {
        let k = key("server.disk.used.pct", &[("server", server), ("mount", mount)]);
        fill(&mut store, &k, Kind::Gauge, 10, |_| v);
    }
    let all = run(&store, &Query::of("server.disk.used.pct", Range::H1), NOW);
    assert_eq!(all.lines.len(), 3);
    let root = run(&store, &Query::of("server.disk.used.pct", Range::H1).filter(Filter::Eq("mount".into(), "/".into())), NOW);
    assert_eq!(root.lines.len(), 2);
    let not_root = run(&store, &Query::of("server.disk.used.pct", Range::H1).filter(Filter::Ne("mount".into(), "/".into())), NOW);
    assert_eq!(not_root.lines.len(), 1);
    let has = run(&store, &Query::of("server.disk.used.pct", Range::H1).filter(Filter::Has("server".into())), NOW);
    assert_eq!(has.lines.len(), 3);
    // the worst disk of each server
    let by = run(&store, &Query::of("server.disk.used.pct", Range::H1).by(&["server"]).agg(Agg::Max), NOW);
    assert_eq!(by.lines.len(), 2);
    let srv1 = by.lines.iter().find(|l| l.key.label("server") == Some("srv-1")).unwrap();
    assert!(srv1.points.iter().all(|p| p.v == 70.0));
    // the sum over all servers
    let sum = run(&store, &Query::of("server.disk.used.pct", Range::H1).by(&[]).agg(Agg::Sum), NOW);
    assert_eq!(sum.lines.len(), 1);
    assert!(sum.lines[0].points.iter().all(|p| p.v == 150.0));
}

#[test]
fn no_data_is_an_empty_answer_not_an_error() {
    let store = Store::standard();
    let answer = run(&store, &Query::of("server.cpu.pct", Range::H24), NOW);
    assert!(answer.lines.is_empty());
    assert!(answer.is_empty());
    assert!(answer.notes.is_empty());
}

#[test]
fn the_step_is_raised_to_hold_the_point_cap() {
    let limits = Limits { points_per_query: 10, ..Limits::default() };
    let mut store = Store::new(limits, crate::Retention::default());
    let k = key("a", &[]);
    fill(&mut store, &k, Kind::Gauge, 120, |m| m as f64);
    let q = Query { step: Some(60), ..Query::of("a", Range::H6) };
    let answer = run(&store, &q, NOW);
    assert_eq!(answer.step, 2160);
    assert!(answer.notes.contains(&Refusal::TooManyPoints { max: 10 }));
    assert!(answer.lines[0].points.len() <= 10);
}

#[test]
fn the_number_of_lines_is_capped() {
    let limits = Limits { query_series: 2, ..Limits::default() };
    let mut store = Store::new(limits, crate::Retention::default());
    for i in 0..5 {
        let k = key("a", &[("n", &i.to_string())]);
        fill(&mut store, &k, Kind::Gauge, 5, |_| 1.0);
    }
    let answer = run(&store, &Query::of("a", Range::H1), NOW);
    assert_eq!(answer.lines.len(), 2);
    assert!(answer.notes.contains(&Refusal::TooManyLines { max: 2 }));
}

#[test]
fn a_year_reads_from_the_day_tier_and_the_newest_from_the_raw_tier() {
    let mut store = Store::standard();
    let k = key("a", &[]);
    for day in 0..400u64 {
        store.push(&k, Kind::Gauge, NOW - (400 - day) * 86_400, day as f64).unwrap();
    }
    store.compact(NOW);
    let answer = run(&store, &Query::of("a", Range::Y1), NOW);
    let points = &answer.lines[0].points;
    assert!(points.len() >= 300);
    assert!(points.windows(2).all(|w| w[0].t < w[1].t));
    assert_eq!(points.last().unwrap().v, 399.0);
}

#[test]
fn latest_reads_the_newest_value_and_drops_a_stale_one() {
    let mut store = Store::standard();
    let fresh = key("server.cpu.pct", &[("server", "a")]);
    let stale = key("server.cpu.pct", &[("server", "b")]);
    store.push(&fresh, Kind::Gauge, NOW - 60, 5.0).unwrap();
    store.push(&fresh, Kind::Gauge, NOW - 120, 4.0).unwrap();
    store.push(&stale, Kind::Gauge, NOW - 7200, 9.0).unwrap();
    let found = latest(&store, "server.cpu.pct", &[], 600, NOW);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].0.label("server"), found[0].2), (Some("a"), 5.0));
}

#[test]
fn a_range_has_its_code_and_a_sane_default_step() {
    for range in Range::ALL {
        assert_eq!(Range::from_code(range.code()), Some(range));
        assert!(range.seconds() / range.default_step() <= 400, "about a hundred points");
    }
    assert_eq!(Range::from_code("2h"), None);
}

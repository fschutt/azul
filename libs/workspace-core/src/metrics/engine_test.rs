//! The engine with two servers, one of which sends wrong times.

use azlin_metrics::{Kind, Limits};
use azul_storage::testing::TempDir;

use super::{
    alerts::EventKind,
    engine::Engine,
    saved::Monitor,
    source::Collected,
    source_server::{Fetched, Sampler},
    testkit::{key, NOW},
};

/// What the history timer of a server with a wrong clock says: one line of the year 2100.
const YEAR_2100: &str = "AZ-MONITOR=1\nAZ-NOW=4102444800\n{\"r\":\"p\",\"t\":4102444800,\"n\":\"server.cpu.pct\",\"l\":{},\"k\":\"g\",\"v\":1}\nAZ-COUNT=1\nAZ-TRUNCATED=0\n";

/// A look at both servers. The disk of `web-2` is `used` percent full.
fn look(used: f64) -> Collected {
    let mut seen = Collected::default();
    for (server, used) in [("web-1", 10.0), ("web-2", used)] {
        seen.put(&Limits::default(), "server.disk.used.pct", &[("server", server), ("mount", "/")], Kind::Gauge, used);
    }
    seen
}

#[test]
fn a_server_that_sends_a_time_in_the_future_stops_no_alarm_and_deletes_no_history_of_another() {
    let dir = TempDir::new("engine-future");
    let file = dir.path().join("metrics.azm");
    let monitor = Monitor::default();
    let mut engine = Engine::open(&file, &monitor);
    for minute in 0..30 {
        engine.record(look(20.0), NOW + minute * 60);
    }
    let report = engine.absorb("web-1", &Fetched { pages: vec![YEAR_2100.to_string()], sampler: None }, NOW + 30 * 60);
    assert_eq!((report.lines, report.skipped, report.ahead, report.newest), (0, 1, 1, 0));
    assert_eq!((engine.samplers.get("web-1"), engine.since("web-1")), (Some(&Sampler::ClockAhead), 0));
    assert_eq!(engine.sampler_gaps["web-1"].why.key, "azworkspace-gap-sampler-clock");
    // the disk of the other server fills up
    let mut fired = Vec::new();
    for minute in 30..60 {
        engine.record(look(97.0), NOW + minute * 60);
        fired.extend(engine.judge(NOW + minute * 60).into_iter().filter(|event| event.kind == EventKind::Fired));
    }
    assert!(fired.iter().any(|event| event.key.label("server") == Some("web-2")), "{fired:?}");
    assert!(fired.iter().all(|event| event.key.label("server") != Some("web-1")), "{fired:?}");
    // the history is there after a restart, and after old points were folded and the file was written again
    let points = |engine: &Engine| engine.store().get(&key("server.disk.used.pct", &[("server", "web-2"), ("mount", "/")])).map(|series| series.cells().iter().map(|cell| cell.count).sum::<u32>());
    drop(engine);
    let mut again = Engine::open(&file, &monitor);
    assert_eq!(points(&again), Some(60));
    again.record(look(20.0), NOW + 3 * 86_400);
    drop(again);
    assert_eq!(points(&Engine::open(&file, &monitor)), Some(61));
}

#[test]
fn a_timer_whose_clock_was_wrong_once_is_alive() {
    let (mut engine, _) = Engine::in_memory(&Monitor::default());
    let recent = format!("AZ-MONITOR=1\n{{\"r\":\"p\",\"t\":{},\"n\":\"server.cpu.pct\",\"l\":{{}},\"k\":\"g\",\"v\":1}}\n", NOW - 60);
    let report = engine.absorb("web-1", &Fetched { pages: vec![recent + YEAR_2100], sampler: None }, NOW);
    assert_eq!((report.lines, report.ahead, engine.since("web-1")), (1, 1, NOW - 60));
    assert_eq!(engine.samplers.get("web-1"), Some(&Sampler::Ok));
}

//! The monitoring from a machine to a line of the check list. A simulated server (see
//! [`crate::server_sim`]) changes over hours of simulated time; the history timer on it is the real
//! `azdrive monitor`; the app's sources look at it over the SSH seam; the engine keeps the history and
//! judges the alerts. Each test says what the user would see, and at which minute.
//!
//! The timelines are counted in "ticks": one tick is one minute, and a look at tick `i` is at the
//! minute mark `T0 + 60 * (i + 1)`. A condition that has to hold for N minutes fires at the first
//! look that is N minutes after its first point.

use std::sync::{Arc, Mutex};

use azul_storage::testing::TempDir;
use azworkspace_core::{
    admin_model::{sample, Workspace},
    checks::{Fix, Level},
    dns::{DnsLookup, Kind as Dns, StaticDns},
    dns_records::{Expected, Need, Role, State},
    metrics::{
        alerts::{About, AlertLine, Event, EventKind, Speech},
        condition::Subject,
        engine::Engine,
        saved::Monitor,
        source::{collect_parallel, Context, Source},
        source_domains::{DomainsSource, NoExpiry},
        source_drive::DriveSource,
        source_mail::MailSource,
        source_server::{self, Sampler, ServerSource},
        Filter, Query, Range,
    },
    ssh::{SshTransport, Target},
    words::Outcome,
};

use crate::server_sim::ServerSim;

// the start of an hour: 1_800_057_600 is 500_016 hours
const T0: u64 = 1_800_057_600;

fn target() -> Target {
    Target { host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), key_path: std::path::PathBuf::from("/k"), known_hosts: std::path::PathBuf::from("/h") }
}

fn sources(srv: &ServerSim) -> Vec<Arc<dyn Source>> {
    let ssh: Arc<dyn SshTransport> = Arc::new(srv.clone());
    vec![
        Arc::new(ServerSource::new("srv-1", ssh.clone(), target(), true)),
        Arc::new(MailSource { server: "srv-1".to_string(), ssh: ssh.clone(), target: target(), reach: Arc::new(srv.reach()), mail_host: "mail.example.org".to_string() }),
        Arc::new(DriveSource { server: "srv-1".to_string(), ssh, target: target() }),
    ]
}

fn engine() -> Engine {
    Engine::in_memory(&Monitor::default()).0
}

fn name_of(key: &str, value: &str) -> Option<String> {
    (key == "server" && value == "srv-1").then(|| "Mail server".to_string())
}

/// What is wrong now: the first line of each cause and the others below it.
fn lines(engine: &Engine, now: u64) -> Vec<AlertLine> {
    let causes = engine.incidents(now, Speech { name_of: &name_of, ..Speech::PLAIN });
    causes.into_iter().flat_map(|cause| std::iter::once(cause.first).chain(cause.more)).collect()
}

fn rules_of(lines: &[AlertLine]) -> Vec<String> {
    let mut rules: Vec<String> = lines.iter().map(|l| l.rule.clone()).collect();
    rules.sort();
    rules
}

/// One look at every source at the minute mark after `srv` has changed and time has passed.
fn look(srv: &ServerSim, engine: &mut Engine, sources: &[Arc<dyn Source>]) -> Vec<Event> {
    srv.advance_to((srv.now() / 60 + 1) * 60);
    let now = srv.now();
    let got = collect_parallel(sources, &Context::at(now));
    engine.record(got, now);
    engine.judge(now)
}

/// `ticks` looks, one a minute. `before(i, srv)` changes the world before the look of tick `i`;
/// `after(i, engine, events)` reads what the look did.
fn run(srv: &ServerSim, engine: &mut Engine, sources: &[Arc<dyn Source>], ticks: u64, mut before: impl FnMut(u64, &ServerSim), mut after: impl FnMut(u64, &Engine, &[Event])) {
    for i in 0..ticks {
        before(i, srv);
        let events = look(srv, engine, sources);
        after(i, engine, &events);
    }
}

fn fired(events: &[Event], rule: &str) -> bool {
    events.iter().any(|e| e.kind == EventKind::Fired && e.rule == rule)
}

fn resolved(events: &[Event], rule: &str) -> bool {
    events.iter().any(|e| e.kind == EventKind::Resolved && e.rule == rule)
}

#[test]
fn a_quiet_server_raises_nothing_in_an_hour() {
    let dir = TempDir::create();
    let srv = ServerSim::new(&dir.0, T0);
    let src = sources(&srv);
    let mut engine = engine();
    run(&srv, &mut engine, &src, 60, |_, _| {}, |i, e, events| {
        assert!(events.is_empty(), "tick {i}: {events:?}");
        assert!(lines(e, srv.now()).is_empty(), "tick {i}");
    });
    assert!(engine.gaps.is_empty(), "{:?}", engine.gaps);
    assert!(engine.notes.is_empty(), "{:?}", engine.notes);
    // the numbers are there for the graphs
    let answer = engine.answer(&Query::of("server.cpu.pct", Range::H1), srv.now());
    assert_eq!(answer.lines.len(), 1);
    assert!(answer.lines[0].points.len() >= 55, "{}", answer.lines[0].points.len());
}

#[test]
fn a_disk_that_filled_while_the_app_was_closed_fires_from_the_servers_own_history() {
    let dir = TempDir::create();
    let srv = ServerSim::new(&dir.0, T0).with_timer();
    // three hours with nobody looking: the disk goes from 70 % to 91 %
    srv.minutes(180, |s, i| {
        s.machine(|m| {
            let d = &mut m.disks[0];
            d.used_kb = d.total_kb / 10_000 * (7000 + 2100 * i / 180);
        });
    });
    let now = srv.now();
    let mut engine = engine();
    let report = engine.backfill(&srv, &target(), "srv-1", now).expect("the server answers");
    assert!(report.lines > 180 * 10, "{report:?}");
    assert!(engine.sampler_gaps.is_empty(), "the timer is alive: {:?}", engine.sampler_gaps);
    let events = engine.judge(now);
    assert!(fired(&events, "disk-85"), "{events:?}");
    assert!(!fired(&events, "disk-95"));
    assert!(events.iter().all(|e| e.notify), "the first firing tells the user");
    let lines = lines(&engine, now);
    assert_eq!(rules_of(&lines), vec!["disk-85"]);
    let line = &lines[0];
    assert_eq!(line.subject, Subject::Server);
    assert_eq!(line.check.level, Level::Warn);
    assert_eq!(line.check.words.key, "azworkspace-alert-disk-85");
    assert_eq!(line.check.words.get("server"), Some("Mail server"));
    assert_eq!(line.check.words.get("mount"), Some("/"));
    assert_eq!(line.check.words.get("value"), Some("91 %"));
    assert_eq!(line.check.words.get("limit"), Some("85 %"));
    // the graph of the six hours: the disk only ever grows
    let query = Query::of("server.disk.used.pct", Range::H6).filter(Filter::Eq("mount".to_string(), "/".to_string()));
    let answer = engine.answer(&query, now);
    assert_eq!(answer.lines.len(), 1);
    assert_eq!(answer.step, 300);
    let points = &answer.lines[0].points;
    assert!(points.len() >= 30, "{}", points.len());
    assert!(points.windows(2).all(|w| w[1].v >= w[0].v - 1e-9), "the disk fills, it never empties");
    assert!(points[0].v < 72.0 && points[points.len() - 1].v > 90.0);
}

#[test]
fn a_server_without_the_timer_has_no_history_and_the_page_says_so_until_the_timer_is_installed() {
    let dir = TempDir::create();
    let srv = ServerSim::new(&dir.0, T0);
    srv.advance_to(T0 + 3 * 3600);
    let mut engine = engine();
    let report = engine.backfill(&srv, &target(), "srv-1", srv.now()).expect("the server answers");
    assert_eq!(report.sampler, Some(Sampler::None));
    assert_eq!(report.lines, 0);
    let gap = engine.sampler_gaps.get("srv-1").expect("a gap that says there is no history");
    assert_eq!(gap.why.key, "azworkspace-gap-sampler-none");
    assert!(engine.store().is_empty());
    // the app installs the timer, one script, and an hour later the history is there
    let out = srv.run(&target(), &source_server::install_script(), std::time::Duration::from_secs(5)).expect("install");
    assert_eq!(out.code, 0);
    srv.advance_to(srv.now() + 3600);
    let report = engine.backfill(&srv, &target(), "srv-1", srv.now()).expect("the server answers");
    assert!(report.lines > 50 * 10, "{report:?}");
    assert!(engine.sampler_gaps.is_empty());
    // a server that is not on the list of the app is never asked: the page says "only while the app runs" by its gaps
    assert!(!engine.all_gaps().iter().any(|g| g.what == "history"));
}

#[test]
fn a_service_that_fails_is_a_line_with_its_fix_after_three_minutes_and_goes_when_it_runs_again_for_five() {
    let dir = TempDir::create();
    let srv = ServerSim::new(&dir.0, T0);
    let src = sources(&srv);
    let mut engine = engine();
    let mut fired_at = Vec::new();
    let mut resolved_at = Vec::new();
    run(
        &srv,
        &mut engine,
        &src,
        40,
        |i, s| match i {
            10 => s.machine(|m| {
                m.units.insert("stalwart.service".to_string(), crate::host_sim::Unit::Failed);
            }),
            20 => s.machine(|m| {
                m.units.insert("stalwart.service".to_string(), crate::host_sim::Unit::Active);
            }),
            _ => {}
        },
        |i, e, events| {
            if fired(events, "unit-failed") {
                fired_at.push(i);
            }
            if resolved(events, "unit-failed") {
                resolved_at.push(i);
            }
            let lines = lines(e, srv.now());
            match i {
                0..=12 => assert!(lines.is_empty(), "tick {i}"),
                13..=24 => {
                    // still a line while it clears: a service that wobbles must not flicker
                    assert_eq!(rules_of(&lines), vec!["unit-failed"], "tick {i}");
                    assert_eq!(lines[0].check.level, Level::Fail);
                    assert_eq!(lines[0].check.fix, Some(Fix::RestartService));
                    assert_eq!(lines[0].check.words.get("unit"), Some("stalwart.service"));
                }
                _ => assert!(lines.is_empty(), "tick {i}"),
            }
        },
    );
    assert_eq!(fired_at, vec![13]);
    assert_eq!(resolved_at, vec![25]);
    let history: Vec<_> = engine.alerts.log.iter().map(|c| (matches!(&c.about, About::Alert(alert) if alert.rule == "unit-failed"), format!("{:?}", c.what))).collect();
    assert_eq!(history, vec![(true, "Fired".to_string()), (true, "Resolved".to_string())]);
}

#[test]
fn the_mail_queue_the_certificate_and_the_ports_each_raise_their_own_line() {
    let dir = TempDir::create();
    let srv = ServerSim::new(&dir.0, T0);
    let src = sources(&srv);
    let mut engine = engine();
    let mut first = std::collections::BTreeMap::<String, u64>::new();
    run(
        &srv,
        &mut engine,
        &src,
        60,
        |i, s| {
            // the queue is 5 until tick 10 and then grows by two a minute
            s.mail(|m| m.queue = if i < 10 { 5 } else { u32::try_from(5 + 2 * (i - 9)).unwrap_or(u32::MAX) });
            let now = s.now();
            // the certificate has 12 days at the start and 2 from tick 20
            let days = if i < 20 { 12 } else { 2 };
            s.mail(|m| m.cert_end = now + days * 86_400);
            if i == 30 {
                s.block_port(25);
            }
            if i == 35 {
                s.machine(|m| {
                    m.listening.remove(&465);
                });
            }
        },
        |i, _, events| {
            for e in events.iter().filter(|e| e.kind == EventKind::Fired) {
                first.entry(e.rule.clone()).or_insert(i);
            }
        },
    );
    // cert-14 at once, cert-3 when it is under three days; the queue after ten minutes of growth by
    // more than ten over half an hour; the server's own view of port 465 after five minutes, the
    // app's view of 25 and of 465 after fifteen
    assert_eq!(first.get("cert-14"), Some(&0));
    assert_eq!(first.get("cert-3"), Some(&20));
    assert_eq!(first.get("queue-growing"), Some(&40));
    assert_eq!(first.get("port-closed-server"), Some(&40));
    assert_eq!(first.get("port-closed-app"), Some(&45));
    let lines = lines(&engine, srv.now());
    // of the two certificate rules only the worse shows
    assert_eq!(rules_of(&lines), vec!["cert-3", "port-closed-app", "port-closed-app", "port-closed-server", "queue-growing"]);
    let port = lines.iter().find(|l| l.rule == "port-closed-server").expect("the server's own line");
    assert_eq!(port.check.fix, Some(Fix::OpenPorts));
    assert_eq!(port.check.words.get("port"), Some("465"));
    assert_eq!(port.check.level, Level::Fail);
    let cert = lines.iter().find(|l| l.rule == "cert-3").expect("the certificate");
    assert_eq!(cert.check.fix, Some(Fix::GetCertificate));
    assert_eq!(cert.check.words.get("value"), Some("2 d"));
}

#[test]
fn a_server_that_goes_away_is_down_after_five_minutes_and_a_short_outage_raises_no_port_alarm() {
    let dir = TempDir::create();
    let srv = ServerSim::new(&dir.0, T0);
    let src = sources(&srv);
    let mut engine = engine();
    let mut first = std::collections::BTreeMap::<String, u64>::new();
    let mut gone = Vec::new();
    run(
        &srv,
        &mut engine,
        &src,
        40,
        |i, s| {
            if i == 5 {
                s.set_reachable(false);
            }
            if i == 20 {
                s.set_reachable(true);
            }
        },
        |i, e, events| {
            for ev in events.iter().filter(|ev| ev.kind == EventKind::Fired) {
                first.entry(ev.rule.clone()).or_insert(i);
            }
            if resolved(events, "server-down") {
                gone.push(i);
            }
            if i == 10 {
                let gap = e.gaps.iter().find(|g| g.part.code() == "servers").expect("the gap of the server that does not answer");
                assert_eq!(gap.kind, azworkspace_core::metrics::source::GapKind::Unreachable);
            }
        },
    );
    assert_eq!(first.get("server-down"), Some(&10));
    assert_eq!(first.len(), 1, "only the server is down: {first:?}");
    assert_eq!(gone, vec![25]);
    assert!(engine.gaps.is_empty(), "back again: {:?}", engine.gaps);
}

#[test]
fn the_mail_to_the_drive_raises_the_lag_the_stuck_files_and_the_storage_that_does_not_answer() {
    let dir = TempDir::create();
    let srv = ServerSim::new(&dir.0, T0);
    let src = sources(&srv);
    let mut engine = engine();
    let mut first = std::collections::BTreeMap::<String, u64>::new();
    run(
        &srv,
        &mut engine,
        &src,
        50,
        |i, s| {
            s.drive(|d| {
                d.status.oldest_pending_age = Some(if i < 12 { 7_200 } else { 100_000 });
                d.status.failed_files = if i >= 5 { 3 } else { 0 };
                d.status.unreachable_since = (i >= 5).then_some(T0 + 300);
            });
        },
        |i, _, events| {
            for ev in events.iter().filter(|ev| ev.kind == EventKind::Fired) {
                first.entry(ev.rule.clone()).or_insert(i);
            }
        },
    );
    assert_eq!(first.get("sync-lag-1h"), Some(&10));
    assert_eq!(first.get("sync-lag-1d"), Some(&22));
    assert_eq!(first.get("storage-down"), Some(&15));
    assert_eq!(first.get("failed-files"), Some(&35));
    let lines = lines(&engine, srv.now());
    // one line for the lag (the worse), one for the storage (the worse), one for the files
    assert_eq!(rules_of(&lines), vec!["failed-files", "storage-down", "sync-lag-1d"]);
    assert!(lines.iter().all(|l| l.subject == Subject::Mail));
}

struct SharedDns(Mutex<StaticDns>);

impl DnsLookup for SharedDns {
    fn lookup(&self, name: &str, kind: Dns) -> Outcome<Vec<String>> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).lookup(name, kind)
    }
}

#[test]
fn a_record_that_goes_missing_at_the_name_provider_is_a_line_with_the_fix_that_adds_it() {
    let dir = TempDir::create();
    let srv = ServerSim::new(&dir.0, T0);
    let mut domain = sample().domains[0].clone();
    let name = domain.name.clone();
    domain.records = vec![Expected {
        role: Role::MailExchanger,
        name: "@".to_string(),
        fqdn: name.clone(),
        kind: Dns::Mx,
        value: format!("10 mail.{name}"),
        need: Need::Required,
        ttl: 300,
        state: State::Waiting,
    }];
    let dns = Arc::new(SharedDns(Mutex::new(StaticDns::new().with(&name, Dns::Mx, &[&format!("10 mail.{name}")]))));
    let mut src = sources(&srv);
    src.push(Arc::new(DomainsSource { domains: vec![domain], dns: dns.clone(), expiry: Arc::new(NoExpiry) }));
    let mut engine = engine();
    let mut first = None;
    run(
        &srv,
        &mut engine,
        &src,
        30,
        |i, _| {
            if i == 5 {
                dns.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).set(&name, Dns::Mx, &[]);
            }
        },
        |i, _, events| {
            if fired(events, "drift-required") {
                first.get_or_insert(i);
            }
        },
    );
    assert_eq!(first, Some(15));
    let lines = lines(&engine, srv.now());
    assert_eq!(rules_of(&lines), vec!["drift-required"]);
    assert_eq!(lines[0].check.fix, Some(Fix::AddDnsRecords));
    assert_eq!(lines[0].check.words.get("check"), Some("mx"));
    assert_eq!(lines[0].check.words.get("domain"), Some(name.as_str()));
    assert_eq!(lines[0].subject, Subject::Domain);
    // the registry is not wired in this rig: the page says the end date is not known, in a gap
    assert!(engine.gaps.iter().any(|g| g.what == "expiry"));
}

#[test]
fn a_restart_of_the_server_is_a_new_start_of_its_counters_not_a_negative_rate() {
    let dir = TempDir::create();
    let srv = ServerSim::new(&dir.0, T0).with_timer();
    srv.minutes(60, |s, i| {
        if i == 30 {
            s.machine(|m| m.reboot());
        }
    });
    let mut engine = engine();
    let _ = engine.backfill(&srv, &target(), "srv-1", srv.now()).expect("backfill");
    let query = Query::of("server.net.rx.bytes", Range::H1).agg(azworkspace_core::metrics::Agg::Rate).by(&["server"]);
    let answer = engine.answer(&query, srv.now());
    let points = &answer.lines[0].points;
    assert!(!points.is_empty());
    assert!(points.iter().all(|p| p.v >= 0.0), "{points:?}");
    // 2000 bytes a second, before and after
    assert!(points.iter().filter(|p| p.v > 0.0).all(|p| (p.v - 2000.0).abs() < 400.0), "{points:?}");
}

#[test]
fn an_answer_that_is_not_what_the_script_prints_is_a_gap_and_a_look_not_a_crash() {
    let dir = TempDir::create();
    let srv = ServerSim::new(&dir.0, T0);
    let src = sources(&srv);
    let mut engine = engine();
    // three megabytes of noise, and then a printer that says nothing at all
    srv.garble(Some(&"AZ-BEGIN x\n".repeat(300_000)));
    let events = look(&srv, &mut engine, &src);
    assert!(events.is_empty());
    assert!(engine.gaps.iter().any(|g| g.why.key == "azworkspace-gap-script-unreadable"), "{:?}", engine.gaps);
    let down = engine.answer(&Query::of("server.reach.down", Range::H1), srv.now());
    assert_eq!(down.lines[0].points.last().map(|p| p.v), Some(1.0), "look at it, not broken");
    srv.garble(Some(""));
    let _ = look(&srv, &mut engine, &src);
    assert!(engine.gaps.iter().any(|g| g.why.key == "azworkspace-gap-script-unreadable"));
    srv.garble(None);
    let _ = look(&srv, &mut engine, &src);
    assert!(engine.gaps.is_empty());
}

#[test]
fn the_history_and_the_alerts_survive_a_restart_of_the_app_and_nobody_is_told_twice() {
    let dir = TempDir::create();
    let file = dir.0.join("app").join("metrics.azm");
    std::fs::create_dir_all(file.parent().expect("a folder")).expect("folder");
    let srv = ServerSim::new(&dir.0.join("srv"), T0);
    let src = sources(&srv);
    let mut monitor = Monitor::default();
    let mut engine = Engine::open(&file, &monitor);
    assert!(engine.is_kept());
    let mut told = 0;
    run(&srv, &mut engine, &src, 30, |i, s| {
        if i == 5 {
            s.machine(|m| m.disks[0].used_kb = m.disks[0].total_kb / 100 * 97);
        }
    }, |_, _, events| told += events.iter().filter(|e| e.notify && e.kind == EventKind::Fired).count());
    assert_eq!(told, 1, "disk-95 fires after 5 minutes and is told; disk-85 after 10 minutes, and says less about the same disk");
    let series = engine.store().len();
    let newest = engine.store().newest(srv.now());
    engine.save_into(&mut monitor);
    // the workspace file: the saved part goes through JSON and back
    let workspace = Workspace { monitor: monitor.clone(), ..Workspace::default() };
    let text = serde_json::to_string(&workspace).expect("json");
    let back: Workspace = serde_json::from_str(&text).expect("read back");
    assert_eq!(back.monitor, monitor);
    drop(engine);
    let mut again = Engine::open(&file, &back.monitor);
    assert_eq!(again.store().len(), series);
    assert_eq!(again.store().newest(srv.now()), newest);
    // the same minute is judged again: nothing new fires, nothing is told
    let events = again.judge(newest);
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(rules_of(&lines(&again, newest)), vec!["disk-95"]);
}

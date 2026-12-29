//! The scenes of the monitor, for the pictures and the scenarios: the window holds a week of
//! invented history, drawn from the waves of a day and a small fixed noise, ending at the moment
//! the scene is shown. Nothing is looked at and nothing is written: a scene works in memory, like
//! the other scenes of `ws_e2e`.
//!
//! The story of the history is the same in every scene. The mail server's disk climbs to 88 percent
//! four hours ago, its certificate has 12 days left, and its mail queue swelled to 61 messages
//! about eight hours ago and drained again. So the Alerts tab has two firing alerts and one that
//! fired and resolved, and the charts have something to show.
//!
//! Two scenes go on from what the window shows: an hour passes for the alerts (`monitor-hour-later`), and the disk is emptied and stays so
//! (`monitor-disk-mended`).

use std::f64::consts::TAU;

use azworkspace_core::{
    admin_model::{self, NewServer, ServerRole, Workspace},
    limits::Limits,
    metrics::{
        alerts::{End, What},
        dashboard::{Panel, PanelKind, Title},
        source::{Collected, Gap, Part},
        source_drive, source_mail,
        source_server::Sampler,
        Agg, Kind, Limits as MetricLimits, Query, Range, Time,
    },
    words::Words,
};

use crate::{
    ws::Ws,
    ws_e2e::{made_key, reset},
    ws_monitor::{now, open_dashboard, Editor, Export, Pane},
    ws_nav::{Section, View},
};

/// The scenes of the monitor.
pub(crate) static NAMES: [&str; 14] = [
    "monitor-overview",
    "monitor-servers",
    "monitor-mail",
    "monitor-domains",
    "monitor-empty",
    "monitor-alerts",
    "monitor-server-down",
    "monitor-no-alerts",
    "monitor-hour-later",
    "monitor-disk-mended",
    "monitor-editor",
    "monitor-export",
    "monitor-arrange",
    "monitor-fresh",
];

const DAY: u64 = 86_400;
const HOUR: u64 = 3_600;
/// The length of the invented history.
const SPAN: u64 = 7 * DAY;
/// The step of the invented history older than a day, and of the last day.
const COARSE: u64 = 1_800;
const FINE: u64 = 120;
/// Alerts are judged along the last half day of the history, as a window that runs would have.
const JUDGED: u64 = 12 * HOUR;

/// A number between 0 and 1 that does not change between runs.
fn noise(i: u64, salt: u64) -> f64 {
    let mut x = i.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ salt.wrapping_mul(0xD1B5_4A32_D192_ED03);
    x ^= x >> 29;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 32;
    (x % 10_000) as f64 / 10_000.0
}

/// A day's wave: -1 to 1, its low at the same hour every day.
fn wave(t: Time, period: f64) -> f64 {
    (TAU * t as f64 / period).sin()
}

/// What a counter has counted at `t`, when its rate swells and ebbs over the day.
fn counted(base: f64, rate: f64, t: Time, start: Time) -> f64 {
    let x = (t - start) as f64;
    let w = TAU / DAY as f64;
    base + rate * (x - 0.6 / w * ((w * t as f64).cos() - (w * start as f64).cos()))
}

/// One machine of the scene.
struct Host {
    id: String,
    mail: bool,
    /// The disk of this machine climbs to the end value four hours ago.
    hot: bool,
    salt: u64,
}

/// The shape of the history.
struct Shape {
    hosts: Vec<Host>,
    domains: Vec<String>,
    members: usize,
    disk_end: f64,
    cert_days: f64,
    /// For how many seconds before the end the mail server has not answered.
    down_for: u64,
}

/// What every source gave at `t`, `age` seconds before the end of the history.
#[allow(clippy::too_many_lines)] // one list: a number, its wave
fn collected_at(shape: &Shape, t: Time, start: Time, end: Time, index: u64) -> Collected {
    let limits = MetricLimits::default();
    let age = end.saturating_sub(t);
    let hours = age as f64 / HOUR as f64;
    let mut out = Collected::default();
    for host in &shape.hosts {
        let server = host.id.as_str();
        let at = |what: u64| noise(index, host.salt + what);
        let one = &[("server", server)];
        if host.hot && age < shape.down_for {
            // a server that does not answer gives no numbers: what is known is seen from here
            out.put(&limits, "server.reach.down", one, Kind::State, 2.0);
            for port in ["25", "465", "587", "993"] {
                out.put(&limits, "mail.port.closed", &[("server", server), ("port", port), ("from", "app")], Kind::State, 1.0);
            }
            continue;
        }
        let cpu = 14.0 + 9.0 * wave(t, DAY as f64) + 6.0 * at(1);
        out.put(&limits, "server.cpu.pct", one, Kind::Gauge, cpu);
        out.put(&limits, "server.load.1m", one, Kind::Gauge, cpu / 50.0 + 0.1 * at(2));
        out.put(&limits, "server.load.5m", one, Kind::Gauge, cpu / 50.0 + 0.05 * at(3));
        out.put(&limits, "server.load.15m", one, Kind::Gauge, cpu / 55.0);
        let mem = 52.0 + 4.0 * wave(t, 43_200.0) + 0.8 * at(4);
        out.put(&limits, "server.mem.used.pct", one, Kind::Gauge, mem);
        out.put(&limits, "server.mem.avail.bytes", one, Kind::Gauge, (100.0 - mem) / 100.0 * 4_294_967_296.0);
        out.put(&limits, "server.swap.used.pct", one, Kind::Gauge, 3.0 + 0.4 * at(5));
        let disk = if host.hot {
            let climb = (HOUR as f64 * 4.0 - age as f64) / 1_800.0;
            let base = 72.0 + 2.0 * (1.0 - age as f64 / SPAN as f64);
            if climb > 0.0 {
                base + (shape.disk_end - base) * climb.min(1.0)
            } else {
                base
            }
        } else {
            41.0 + 3.0 * (1.0 - age as f64 / SPAN as f64)
        };
        out.put(&limits, "server.disk.used.pct", &[("server", server), ("mount", "/")], Kind::Gauge, disk);
        out.put(&limits, "server.disk.inodes.pct", &[("server", server), ("mount", "/")], Kind::Gauge, 9.0 + 0.2 * at(6));
        out.put(&limits, "server.net.rx.bytes", &[("server", server), ("iface", "eth0")], Kind::Counter, counted(2.0e9, 40_000.0, t, start));
        out.put(&limits, "server.net.tx.bytes", &[("server", server), ("iface", "eth0")], Kind::Counter, counted(1.1e9, 22_000.0, t, start));
        out.put(&limits, "server.uptime.seconds", one, Kind::Gauge, (9 * DAY + (t - start)) as f64);
        out.put(&limits, "server.reboot.needed", one, Kind::State, 0.0);
        out.put(&limits, "server.units.failed", one, Kind::Gauge, 0.0);
        out.put(&limits, "server.unit.failed", &[("server", server), ("unit", "stalwart-mail.service")], Kind::State, 0.0);
        out.put(&limits, "server.journal.errors", one, Kind::Gauge, (at(7) * 3.0).floor());
        out.put(&limits, "server.reach.ms", one, Kind::Gauge, 24.0 + 8.0 * at(8));
        out.put(&limits, "server.reach.down", one, Kind::State, 0.0);
        if host.mail {
            let queue = if (7.2..8.5).contains(&hours) { 1.0 + 60.0 * (1.0 - (hours - 7.85).abs() / 0.65) } else { 1.0 + (at(9) * 3.0).floor() };
            out.put(&limits, "mail.queue.length", one, Kind::Gauge, queue.round());
            out.put(&limits, "mail.cert.days", one, Kind::Gauge, shape.cert_days + age as f64 / DAY as f64);
            out.put(&limits, "mail.delivered.count", one, Kind::Counter, counted(41_000.0, 0.02, t, start));
            out.put(&limits, "mail.failed.count", one, Kind::Gauge, (at(10) * 2.0).floor());
            for port in ["25", "465", "587", "993"] {
                out.put(&limits, "mail.port.closed", &[("server", server), ("port", port), ("from", "server")], Kind::State, 0.0);
                out.put(&limits, "mail.port.closed", &[("server", server), ("port", port), ("from", "app")], Kind::State, 0.0);
            }
            for domain in &shape.domains {
                let of = &[("server", server), ("domain", domain.as_str())];
                out.put(&limits, "mail.rep.rdns.failed", of, Kind::State, 0.0);
                out.put(&limits, "mail.rep.listed.count", of, Kind::Gauge, 0.0);
                out.put(&limits, "mail.rep.bounce.percent", of, Kind::Gauge, 0.4 + 0.5 * at(15));
                out.put(&limits, "mail.rep.dmarc.pass.percent", of, Kind::Gauge, 99.0 + 0.8 * at(16));
            }
            out.put(&limits, "drive.spool.bytes", one, Kind::Gauge, 14.0e6 + 6.0e6 * at(11));
            out.put(&limits, "drive.spool.files", one, Kind::Gauge, (3.0 + 5.0 * at(12)).floor());
            out.put(&limits, "drive.unsynced.oldest.seconds", one, Kind::Gauge, 40.0 + 260.0 * at(13));
            out.put(&limits, "drive.ack.age.seconds", one, Kind::Gauge, 20.0 + 70.0 * at(14));
            out.put(&limits, "drive.storage.down", one, Kind::State, 0.0);
            out.put(&limits, "drive.failed.files", one, Kind::Gauge, 0.0);
        }
    }
    for domain in &shape.domains {
        let one = &[("domain", domain.as_str())];
        out.put(&limits, "domain.records.drift", one, Kind::State, 0.0);
        out.put(&limits, "domain.records.missing", one, Kind::Gauge, 0.0);
        out.put(&limits, "domain.expiry.days", one, Kind::Gauge, 212.0 + age as f64 / DAY as f64);
        out.put(&limits, "domain.dns.ms", one, Kind::Gauge, 22.0 + 10.0 * noise(index, 77));
        for check in ["mx", "spf", "dkim", "dmarc"] {
            out.put(&limits, "mail.dns.drift", &[("domain", domain.as_str()), ("check", check)], Kind::State, 0.0);
        }
    }
    for (salt, page) in ["shop.example.org", "www.example.org"].iter().enumerate() {
        let one = &[("page", *page)];
        let busy = 0.6 + 0.4 * (hours / 24.0 * std::f64::consts::TAU).cos();
        out.put(&limits, "pages.down", one, Kind::State, 0.0);
        out.put(&limits, "pages.cert.days", one, Kind::Gauge, 61.0 + (age / DAY) as f64);
        out.put(&limits, "pages.response.ms", one, Kind::Gauge, 28.0 + 9.0 * noise(index, 90 + salt as u64));
        out.put(&limits, "pages.requests.minute", one, Kind::Gauge, busy * (40.0 + 12.0 * noise(index, 93 + salt as u64)) / (1 + salt) as f64);
    }
    for member in ["build-1", "web-1"] {
        out.put(&limits, "watch.alert", &[("member", member)], Kind::State, 0.0);
        out.put(&limits, "watch.silent", &[("member", member)], Kind::State, 0.0);
    }
    let one = &[("runner", "build-1")];
    out.put(&limits, "runner.offline", one, Kind::State, 0.0);
    out.put(&limits, "runner.queue.length", one, Kind::Gauge, (3.0 * noise(index, 96)).floor());
    out.put(&limits, "runner.job.seconds", one, Kind::Gauge, 240.0 + 90.0 * noise(index, 97));
    out.put(&limits, "runner.job.failed.day", one, Kind::Gauge, (2.0 * noise(index / 96, 98)).floor());
    out.put(&limits, "workspace.members.count", &[], Kind::Gauge, shape.members as f64);
    out.put(&limits, "workspace.servers.count", &[], Kind::Gauge, shape.hosts.len() as f64);
    out.put(&limits, "workspace.domains.count", &[], Kind::Gauge, shape.domains.len() as f64);
    out
}

/// The sample workspace with a second server, a build machine, that has a key and a confirmed code.
fn workspace() -> Workspace {
    let mut workspace = admin_model::sample();
    let limits = Limits::default();
    if let Ok(added) = workspace.add_server(NewServer { name: "Build server".to_string(), host: "203.0.113.9".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Runner] }, &limits) {
        if let Some(server) = workspace.server_mut(&added.id) {
            server.host_key = Some("SHA256:Wm4Qp8Lr1ZcV7yT3nB9xK2dH6sJ0eF5aU8gR4oN1iXb".to_string());
            server.ipv4 = Some("203.0.113.9".to_string());
        }
    }
    for server in &mut workspace.servers {
        server.key = Some(made_key());
    }
    workspace
}

/// Puts a week of invented history into the window, and the state the history timers and the parts
/// that are not set up would have left.
fn seed(ws: &mut Ws, down_for: u64) {
    let hosts: Vec<Host> = ws
        .workspace
        .servers
        .iter()
        .enumerate()
        .map(|(i, s)| Host { id: s.id.clone(), mail: s.roles.contains(&ServerRole::Mail), hot: i == 0, salt: 100 * (i as u64 + 1) })
        .collect();
    let shape = Shape { hosts, domains: ws.workspace.domains.iter().map(|d| d.name.clone()).collect(), members: ws.workspace.people.len(), disk_end: 88.0, cert_days: 12.0, down_for };
    let end = now();
    let start = end - SPAN;
    let mut t = start;
    let mut index = 0;
    while t < end {
        let engine = &mut ws.monitor.engine;
        engine.record(collected_at(&shape, t, start, end, index), t);
        if end - t < JUDGED {
            let _events = engine.judge(t);
        }
        t += if end - t > DAY { COARSE } else { FINE };
        index += 1;
    }
    ws.monitor.engine.record(collected_at(&shape, end, start, end, index), end);
    let _events = crate::ws_monitor::judge(ws, end);
    let engine = &mut ws.monitor.engine;
    engine.looked_at = end;
    for host in &shape.hosts {
        // the build server has no history timer yet: its numbers were taken while the window was open
        engine.note_sampler(&host.id, if host.mail { Sampler::Ok } else { Sampler::None });
        if host.mail {
            engine.gaps.extend(source_mail::app_only_gaps(&host.id));
            engine.gaps.extend(source_drive::app_only_gaps(&host.id));
        }
    }
    engine.gaps.push(Gap::not_available(Part::Storage, "storage", "all", Words::new("azworkspace-gap-storage-none")));
    ws.monitor.redrawn = end;
}

/// Opens `view` of `section`.
fn open(ws: &mut Ws, section: Section, view: View) {
    ws.open_section(section);
    ws.tab = ws.views().iter().position(|one| *one == view).unwrap_or(0);
}

/// A dashboard of the user's with one panel, open on the Overview.
fn own_dashboard(ws: &mut Ws) -> Option<String> {
    let id = ws.workspace.monitor.add_dashboard("Mail health").ok()?;
    let mut query = Query::of("mail.queue.length", Range::H24).agg(Agg::Max);
    query.by = None;
    let panel = Panel { id: String::new(), title: Title::Text("Queue".to_string()), query, kind: PanelKind::Area, thresholds: Vec::new(), unit: None };
    ws.workspace.monitor.add_panel(&id, None, panel).ok()?;
    ws.monitor.dashboard = id.clone();
    Some(id)
}

/// The history of somebody who began today: three numbers that are zero, a quarter of an hour old.
fn seed_fresh(ws: &mut Ws) {
    let limits = MetricLimits::default();
    let at = now() - 900;
    let mut out = Collected::default();
    for name in ["workspace.members.count", "workspace.servers.count", "workspace.domains.count"] {
        out.put(&limits, name, &[], Kind::Gauge, 0.0);
    }
    let engine = &mut ws.monitor.engine;
    engine.record(out, at);
    engine.looked_at = at;
}

/// Time passes for the alerts: all they remember is `seconds` older, and they are judged again.
fn later(ws: &mut Ws, seconds: u64) {
    let back = |t: &mut Time| *t = t.saturating_sub(seconds);
    let back_to = |end: &mut End| match end {
        End::At(at) => back(at),
        End::Mended => {}
    };
    let state = &mut ws.monitor.engine.alerts;
    for active in &mut state.active {
        back(&mut active.since);
        back(&mut active.fired_at);
        back(&mut active.last_seen);
    }
    for silence in &mut state.quiet {
        back(&mut silence.from);
        back_to(&mut silence.end);
    }
    for change in &mut state.log {
        back(&mut change.t);
        match &mut change.what {
            What::Silenced(end) => back_to(end),
            What::Fired | What::Returned | What::Resolved => {}
        }
    }
    for told in &mut state.notified {
        back(&mut told.at);
    }
    let _events = crate::ws_monitor::judge(ws, now());
}

/// The disk of the first server is emptied, and is so for long enough that its alert ends.
fn disk_mended(ws: &mut Ws) {
    let Some(server) = ws.workspace.servers.first().map(|server| server.id.clone()) else { return };
    let mut out = Collected::default();
    out.put(&MetricLimits::default(), "server.disk.used.pct", &[("server", server.as_str()), ("mount", "/")], Kind::Gauge, 41.0);
    let at = now();
    ws.monitor.engine.record_from(out, at, &["scene".to_string()]);
    let _events = crate::ws_monitor::judge(ws, at);
    later(ws, 2 * azworkspace_core::metrics::alerts::CLEAR_AFTER);
}

/// Puts the window into the scene `name`.
pub(crate) fn apply(ws: &mut Ws, name: &str) {
    match name {
        "monitor-hour-later" => return later(ws, HOUR),
        "monitor-disk-mended" => return disk_mended(ws),
        _ => {}
    }
    if name == "monitor-fresh" {
        reset(ws, Workspace::default());
        seed_fresh(ws);
        return open(ws, Section::Overview, View::Graphs);
    }
    reset(ws, workspace());
    if !["monitor-empty", "monitor-no-alerts"].contains(&name) {
        seed(ws, if name == "monitor-server-down" { 45 * 60 } else { 0 });
    }
    match name {
        "monitor-servers" | "monitor-mail" | "monitor-domains" => {
            open(ws, Section::Overview, View::Graphs);
            ws.monitor.dashboard = name.trim_start_matches("monitor-").to_string();
        }
        "monitor-alerts" | "monitor-server-down" | "monitor-no-alerts" => open(ws, Section::Overview, View::Alerts),
        "monitor-editor" => {
            open(ws, Section::Overview, View::Graphs);
            if let Some(id) = own_dashboard(ws) {
                let mut editor = Editor::new(&id);
                editor.title = "Mail queue".to_string();
                if let Some(at) = azworkspace_core::metrics::model::CATALOG.iter().position(|i| i.name == "mail.queue.length") {
                    editor.pick_metric(at);
                }
                editor.warn = "20".to_string();
                editor.fail = "100".to_string();
                ws.monitor.editor = Some(editor);
            }
        }
        "monitor-arrange" => {
            open(ws, Section::Overview, View::Graphs);
            ws.monitor.arranging = crate::ws_monitor::Arranging::On;
        }
        "monitor-export" => {
            open(ws, Section::Overview, View::Graphs);
            let panel = open_dashboard(ws).and_then(|d| d.rows.first().and_then(|r| r.panels.first().cloned()));
            if let Some(panel) = panel {
                crate::ws_monitor::reduce(ws, crate::ws_monitor::MonitorAct::Csv(panel.id), &mut Vec::new());
            }
            if ws.monitor.export.is_none() {
                ws.monitor.export = Some(Export { title: "azworkspace-graphs-export-csv", text: String::new(), file: "export.csv".to_string(), note: None });
            }
        }
        _ => open(ws, Section::Overview, View::Graphs),
    }
}

/// Puts the key `monitor` into the answer of the state op. The answer is built in pieces: one literal this long would pass the macro recursion limit.
pub(crate) fn add_state(into: &mut serde_json::Value, ws: &Ws) {
    if let Some(map) = into.as_object_mut() {
        map.insert("monitor".to_string(), state(ws));
    }
}

/// What the state op adds for the monitor.
pub(crate) fn state(ws: &Ws) -> serde_json::Value {
    let m = &ws.monitor;
    let panels = open_dashboard(ws).map_or(0, |d| d.rows.iter().map(|r| r.panels.len()).sum::<usize>());
    let alerts = &m.engine.alerts;
    serde_json::json!({
        "dashboard": crate::ws_monitor::open_id(ws),
        "range": m.range.code(),
        "panels": panels,
        "series": m.engine.store().len(),
        "firing": alerts.active.iter().filter(|a| a.phase == azworkspace_core::metrics::alerts::Phase::Firing).count(),
        "incidents": crate::ws_monitor::incidents(ws).len(),
        "history": alerts.log.len(),
        "silences": alerts.quiet.len(),
        "pane": match m.alerts.pane {
            Pane::Active => "active",
            Pane::Rules => "rules",
            Pane::History => "history",
        },
        "rules": m.engine.rules.len(),
        "gaps": m.engine.all_gaps().len(),
        "editor": m.editor.is_some(),
        "arranging": m.arranging == crate::ws_monitor::Arranging::On,
        "own": open_dashboard(ws).is_some_and(|dashboard| !dashboard.shipped),
        "export": m.export.is_some(),
        "import": m.import.is_some(),
        "kept": m.engine.is_kept(),
        "busy": m.busy,
    })
}

#[cfg(test)]
#[path = "ws_monitor_scenes_test.rs"]
mod ws_monitor_scenes_test;

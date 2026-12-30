//! The tabs of one website, and Monitor, Versions and Health: the website as its servers counted it in the last 24 hours (`ws_site`).
//!
//! The numbers of the day are tiles, the course of the day is charts of the widget that the Graphs tab uses. A chart has one scale:
//! errors have their own, next to the requests. A site that no server counts yet says so, and nothing is drawn for it.

use azul::{
    prelude::*,
    widgets::{Chart, ChartKind, ChartPoint, ChartSeries},
};
use azul_appkit::{
    commands::Choice,
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Workspace,
    checks::Level,
    site_day::{per_mille, AppMemory, Certificate, ServerDay, SiteDay, Step},
};

use crate::{
    screen::Facts,
    ws_actions::Act,
    ws_commands,
    ws_deploy::{DeployAct, DeploySheet},
    ws_graphs::when,
    ws_groups_ui::{gbutton, tag, GREEN, GREY, YELLOW},
    ws_look::{self, ago_seconds, button, card, controls, dot, frame_page, grey_dot, heading, icon_button, muted, plain},
    ws_nav::View,
    ws_site::{sites, Site, SiteAct, SiteUi},
};

const CHART_HEIGHT: f32 = 180.0;
/// A certificate with fewer days than this is told in yellow (azproxy's own limit).
const CERT_WARN_DAYS: u64 = 30;
/// Errors over this share of the requests, in tenths of a percent, are told in yellow.
const ERRORS_WARN: u64 = 10;

fn act(a: SiteAct) -> Act {
    Act::Site(a)
}

/// The tabs of a website. The first one is its card in the list of the websites.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SiteTab {
    Overview,
    Visitors,
    Versions,
    Health,
    Keys,
}

impl SiteTab {
    pub(crate) const ALL: [SiteTab; 5] = [SiteTab::Overview, SiteTab::Visitors, SiteTab::Versions, SiteTab::Health, SiteTab::Keys];

    /// What it shows. A tab with several pages opens on the first one, and has a second choice for the others.
    pub(crate) const fn views(self) -> &'static [View] {
        match self {
            SiteTab::Overview => &[View::Pages],
            SiteTab::Visitors => &[View::SiteVisitors, View::SiteLoad, View::SiteMonitor],
            SiteTab::Versions => &[View::SiteVersions, View::SiteChanges],
            SiteTab::Health => &[View::SiteHealth],
            SiteTab::Keys => &[View::SiteKeys],
        }
    }

    const fn id(self) -> &'static str {
        match self {
            SiteTab::Overview => "overview",
            SiteTab::Visitors => "visitors",
            SiteTab::Versions => "versions",
            SiteTab::Health => "health",
            SiteTab::Keys => "keys",
        }
    }

    const fn words(self) -> &'static str {
        match self {
            SiteTab::Overview => "azworkspace-view-overview",
            SiteTab::Visitors => "azworkspace-view-site-visitors",
            SiteTab::Versions => "azworkspace-view-site-versions",
            SiteTab::Health => "azworkspace-view-site-health",
            SiteTab::Keys => "azworkspace-site-keys-title",
        }
    }

    fn open(self, page: &str) -> Act {
        act(SiteAct::Open { page: page.to_string(), view: self.views()[0] })
    }
}

/// The way from the card of a website to its other tabs.
pub(crate) fn ways(app: &RefAny, page: &str) -> Dom {
    let others = SiteTab::ALL.iter().filter(|tab| **tab != SiteTab::Overview);
    controls(others.map(|tab| button(app, tab.words(), &format!("workspace-page-tab-{}", tab.id()), tab.open(page))).collect()).with_id("workspace-page-tabs")
}

/// The tabs over a page of a website: `open` is the one that is shown.
fn tabs(app: &RefAny, page: &str, open: View) -> Vec<Dom> {
    let at = SiteTab::ALL.iter().position(|tab| tab.views().contains(&open));
    let back = icon_button(app, "azworkspace-view-pages", "arrow_back", "workspace-site-back", SiteTab::Overview.open(page));
    let all = SiteTab::ALL.map(|tab| Choice::new(tab.id(), tab.words(), tab.open(page)));
    let mut rows = vec![controls(vec![back, ws_commands::choice(app, "workspace-site-tab", "azworkspace-view-pages", &all, at)])];
    let inner: &[View] = match at {
        Some(at) => SiteTab::ALL[at].views(),
        None => &[],
    };
    if inner.len() > 1 {
        let of_it: Vec<Choice<Act>> = inner.iter().map(|view| Choice::new(view.name(), view.name(), act(SiteAct::Open { page: page.to_string(), view: *view }))).collect();
        rows.push(controls(vec![ws_commands::choice(app, "workspace-site-part", "azworkspace-view-pages", &of_it, inner.iter().position(|view| *view == open))]));
    }
    rows
}

/// `38 ms`, `0.4 ms`, `2.1 s`.
pub(crate) fn time_text(us: u64) -> String {
    match us {
        0..1_000 => format!("0.{} ms", us / 100),
        1_000..10_000 => format!("{}.{} ms", us / 1_000, us % 1_000 / 100),
        10_000..1_000_000 => format!("{} ms", us / 1_000),
        _ => format!("{}.{} s", us / 1_000_000, us % 1_000_000 / 100_000),
    }
}

/// `0.3 %`, of tenths of a percent.
pub(crate) fn share_text(mille: u64) -> String {
    format!("{}.{} %", mille / 10, mille % 10)
}

fn size_text(bytes: u64) -> String {
    format!("{} MB", bytes.div_ceil(1 << 20))
}

/// The clock of a moment, as the charts write it: `14:05 UTC`.
fn clock(at: u64) -> String {
    let full = when(at);
    full.split_once(' ').map_or(full.clone(), |(_, clock)| clock.to_string())
}

pub(crate) fn tile(id: &str, label: &str, value: &str, note: &str) -> Dom {
    let mut lines = vec![muted(&t(label)), pieces::block("font-size: 24px; font-weight: bold;", pieces::text(value))];
    if !note.is_empty() {
        lines.push(muted(note));
    }
    pieces::column("gap: 2px; min-width: 130px; flex-grow: 1; padding: 10px 14px; border: 1px solid system:separator; border-radius: 8px;", lines).with_id(id)
}

/// The width of the open sidebar. A phone's closed one is a bar at the foot and takes none.
const SIDEBAR: f32 = 240.0;
/// What stands beside the charts: the edges of the page, and the edges and the border of a card.
const CARD: f32 = 58.0;

/// The width of a chart when `per_row` of them share the page.
fn chart_width(width: f32, phone: bool, per_row: usize) -> f32 {
    let room = if width > 100.0 { width } else { 1000.0 } - if phone { 0.0 } else { SIDEBAR } - CARD;
    let per_row = if phone { 1.0 } else { per_row as f32 };
    ((room - 40.0 * (per_row - 1.0)) / per_row).clamp(240.0, 900.0)
}

/// One chart: a title, the unit of its scale, and up to two lines.
fn chart(id: &str, title: &str, unit: &str, width: f32, kind: ChartKind, lines: Vec<(String, Vec<(u64, f64)>)>) -> Dom {
    let mut chart = Chart::create(kind, width, CHART_HEIGHT).with_title(t(title).as_str()).with_y_unit(unit).with_x_time(true);
    for (name, points) in lines {
        let points: Vec<ChartPoint> = points.into_iter().map(|(at, value)| ChartPoint::create(at as f64, value)).collect();
        chart = chart.with_added_series(ChartSeries::create(name.as_str(), points));
    }
    pieces::column("padding: 8px; border: 1px solid system:separator; border-radius: 8px; min-width: 0px;", vec![chart.dom()]).with_id(id)
}

/// The tabs, the button that asks again, and how old the numbers are.
fn head(st: &SiteUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, shown: &Site, view: View) -> Vec<Dom> {
    // What the day could not say is no news on the pages of the longer times: they have their own.
    let of_day = !matches!(view, View::SiteVisitors | View::SiteLoad | View::SiteChanges | View::SiteKeys);
    let mut out = tabs(app, &shown.page, view);
    let mut row = vec![pieces::block("font-size: 16px; font-weight: bold;", pieces::text(shown.host.as_str())), button(app, "azworkspace-site-look", "workspace-site-look", act(SiteAct::Look))];
    row.push(gbutton(app, "azworkspace-site-refresh", "workspace-site-refresh", act(SiteAct::Refresh), f.may_manage_servers(model), "azworkspace-pages-not-allowed"));
    if let Some(checked) = st.days.get(&shown.host).filter(|_| of_day).and_then(|day| day.counting().map(|server| server.checked).min()) {
        row.push(muted(&ago_seconds(f.now.saturating_sub(checked))));
    }
    out.push(pieces::flex_row("gap: 12px; align-items: center; flex-wrap: wrap;", row));
    // The sums are without these servers, and half of the visitors must not look like all of them.
    if let Some(missing) = st.days.get(&shown.host).filter(|_| of_day).map(SiteDay::missing).filter(|missing| !missing.is_empty()) {
        out.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&t_args("azworkspace-site-without", &[("servers", Arg::from(missing.join(", ")))]))]).with_id("workspace-site-without"));
    }
    if let Some(words) = st.problem.get(&shown.host).filter(|_| of_day) {
        out.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Fail), plain(&ws_look::say(words))]).with_id("workspace-site-problem"));
    }
    if f.backends.site.is_sample() {
        out.push(muted(&t("azworkspace-backend-sample")));
    }
    out
}

/// One of the pages of a site. `file` is the card of a file that was made of the numbers.
pub(crate) fn page(st: &SiteUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, view: View, width: f32, file: Option<Dom>) -> Dom {
    let id = match view {
        View::SiteVisitors => "workspace-page-site-visitors",
        View::SiteLoad => "workspace-page-site-load",
        View::SiteVersions => "workspace-page-site-versions",
        View::SiteHealth => "workspace-page-site-health",
        View::SiteChanges => "workspace-page-site-changes",
        View::SiteKeys => "workspace-page-site-keys",
        _ => "workspace-page-site-monitor",
    };
    let Some(shown) = st.shown(model) else {
        return frame_page(id, vec![card("workspace-site-none", vec![plain(&t("azworkspace-site-none"))])]);
    };
    let mut children = head(st, model, f, app, &shown, view);
    if matches!(view, View::SiteVisitors | View::SiteLoad) {
        children.extend(crate::ws_numbers_ui::part(&st.numbers, &shown.host, f, app, view, width));
        children.extend(file);
        return frame_page(id, children);
    }
    if view == View::SiteChanges {
        children.extend(crate::ws_changes_ui::part(&st.changes, &shown.networks, &shown.host, f, app));
        children.extend(file);
        return frame_page(id, children);
    }
    if view == View::SiteKeys {
        children.extend(crate::ws_site_keys_ui::part(&st.keys, &shown, model, f, app));
        return frame_page(id, children);
    }
    if view == View::SiteVersions {
        children.extend(crate::ws_site_keys_ui::waiting(&st.keys, &shown.host, model, f, app));
    }
    match st.days.get(&shown.host) {
        None => children.push(muted(&t("azworkspace-site-no-numbers")).with_id("workspace-site-empty")),
        Some(day) => match view {
            View::SiteVersions => children.extend(versions(day, &shown, model, f, app)),
            View::SiteHealth => children.extend(health(day, &shown, model, f, app)),
            _ => children.extend(monitor(day, f, width)),
        },
    }
    if view == View::SiteHealth {
        children.push(crate::ws_outside_ui::part(st, &shown, model, f, app));
    }
    frame_page(id, children)
}

// ---- Monitor ----

fn monitor(day: &SiteDay, f: &Facts<'_>, width: f32) -> Vec<Dom> {
    let steps = day.merged();
    if day.counting().next().is_none() {
        return vec![muted(&t("azworkspace-site-no-numbers")).with_id("workspace-site-empty")];
    }
    let (p50, p95) = day.speed_us();
    let peak = day.peak().map_or_else(String::new, |(count, at)| t_args("azworkspace-site-peak", &[("count", Arg::from(count)), ("clock", Arg::from(clock(at)))]));
    let (hits, asks) = steps.iter().fold((0, 0), |(hits, asks), step| (hits + step.cache_hits, asks + step.cache_asks));
    let mut tiles = vec![
        tile("workspace-site-requests", "azworkspace-site-requests", &day.requests().to_string(), &peak),
        tile("workspace-site-errors", "azworkspace-site-errors", &share_text(per_mille(day.errors(), day.requests())), &day.errors().to_string()),
        tile("workspace-site-speed", "azworkspace-site-speed", &time_text(p50), &t_args("azworkspace-site-p95", &[("time", Arg::from(time_text(p95)))])),
        tile("workspace-site-memory", "azworkspace-site-memory", &size_text(day.servers.iter().map(|server| server.memory_bytes).sum()), ""),
    ];
    if asks > 0 {
        tiles.push(tile("workspace-site-cache", "azworkspace-site-cache", &share_text(per_mille(hits, asks)), ""));
    }
    let mut out = vec![pieces::flex_row("gap: 10px; flex-wrap: wrap; align-items: stretch; min-width: 0px;", tiles)];
    for (from, to) in day.surges() {
        out.push(plain(&t_args("azworkspace-site-surge", &[("from", Arg::from(clock(from))), ("to", Arg::from(clock(to)))])).with_id("workspace-site-surge"));
    }
    let wide = chart_width(width, f.phone, 2);
    let line = |value: &dyn Fn(&Step) -> f64| steps.iter().map(|step| (step.start, value(step))).collect::<Vec<(u64, f64)>>();
    // Five minutes in which nobody asked have no speed and no share: they are left out and are not a zero.
    let measured = |count: &dyn Fn(&Step) -> u64, value: &dyn Fn(&Step) -> f64| steps.iter().filter(|step| count(step) > 0).map(|step| (step.start, value(step))).collect::<Vec<(u64, f64)>>();
    let requests = |step: &Step| step.requests;
    let ms = |us: u64| us as f64 / 1_000.0;
    let mut charts = vec![
        chart("workspace-site-chart-requests", "azworkspace-site-chart-requests", "", wide, ChartKind::Area, vec![(t("azworkspace-site-requests"), line(&|step| step.requests as f64 / 5.0))]),
        chart("workspace-site-chart-errors", "azworkspace-site-errors", "%", wide, ChartKind::Line, vec![(t("azworkspace-site-errors"), measured(&requests, &|step| per_mille(step.errors, step.requests) as f64 / 10.0))]),
        chart("workspace-site-chart-speed", "azworkspace-site-speed", "ms", wide, ChartKind::Line, vec![(t("azworkspace-site-half"), measured(&requests, &|step| ms(step.p50_us))), (t("azworkspace-site-most"), measured(&requests, &|step| ms(step.p95_us)))]),
    ];
    if steps.iter().any(|step| step.app_us > 0) {
        charts.push(chart("workspace-site-chart-app", "azworkspace-site-chart-app", "ms", wide, ChartKind::Line, vec![(t("azworkspace-site-app"), measured(&|step| step.app_count, &|step| ms(step.app_us))), (t("azworkspace-site-database"), measured(&|step| step.app_count, &|step| ms(step.database_us)))]));
    }
    if asks > 0 {
        charts.push(chart("workspace-site-chart-cache", "azworkspace-site-cache", "%", wide, ChartKind::Line, vec![(t("azworkspace-site-cache"), measured(&|step| step.cache_asks, &|step| per_mille(step.cache_hits, step.cache_asks) as f64 / 10.0))]));
    }
    charts.push(chart("workspace-site-chart-memory", "azworkspace-site-memory", "MB", wide, ChartKind::Area, vec![(t("azworkspace-site-memory"), line(&|step| step.memory_bytes as f64 / 1_048_576.0))]));
    out.push(pieces::flex_row("gap: 14px; flex-wrap: wrap; min-width: 0px;", charts).with_id("workspace-site-charts"));
    out
}

// ---- Versions ----

fn versions(day: &SiteDay, shown: &Site, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Vec<Dom> {
    let may = f.may_manage_servers(model);
    let rollout = day.rollout();
    let live = day.servers.iter().find_map(|server| server.live);
    let mut out = Vec::new();
    for server in day.servers.iter() {
        let Some(back) = &server.taken_back else { continue };
        let version = |crowd: &azworkspace_core::site_day::VersionCrowd| share_text(per_mille(crowd.failed, crowd.visitors));
        let text = t_args(
            "azworkspace-site-taken-back",
            &[("server", Arg::from(server.name.as_str())), ("new", Arg::from(back.new.version)), ("old", Arg::from(back.old.version)), ("newrate", Arg::from(version(&back.new))), ("oldrate", Arg::from(version(&back.old))), ("visitors", Arg::from(back.new.visitors)), ("ago", Arg::from(ago_seconds(f.now.saturating_sub(back.at))))],
        );
        out.push(pieces::flex_row("gap: 8px; align-items: center; padding: 10px 14px; border: 1px solid #d9a400; border-radius: 8px;", vec![dot(Level::Warn), plain(&text)]).with_id("workspace-site-taken-back"));
    }
    let tallies = day.versions();
    let mut numbers: Vec<u64> = tallies.iter().map(|one| one.version).chain(live).chain(rollout.iter().flat_map(|(new, old, _)| std::iter::once(*new).chain(*old))).collect();
    numbers.sort_unstable_by(|a, b| b.cmp(a));
    numbers.dedup();
    let rows: Vec<Dom> = numbers
        .iter()
        .enumerate()
        .map(|(at, version)| {
            let share = match rollout {
                Some((new, _, percent)) if new == *version => u64::from(percent),
                Some((_, Some(old), percent)) if old == *version => 100 - u64::from(percent),
                None if live == Some(*version) => 100,
                _ => 0,
            };
            let mut cells = vec![
                pieces::block("font-size: 16px; font-weight: bold; min-width: 60px;", pieces::text(format!("v{version}"))),
                pieces::block("font-size: 13px; min-width: 130px;", pieces::text(t_args("azworkspace-site-share", &[("percent", Arg::from(share))]))),
            ];
            if let Some(tally) = tallies.iter().find(|one| one.version == *version) {
                cells.push(pieces::block("font-size: 13px; min-width: 120px; flex-grow: 1;", pieces::text(t_args("azworkspace-site-version-errors", &[("rate", Arg::from(share_text(per_mille(tally.errors, tally.requests))))]))));
            }
            if live == Some(*version) {
                cells.push(tag(&t("azworkspace-pages-version-live"), GREEN));
            } else if share > 0 {
                cells.push(tag(&t("azworkspace-site-new"), YELLOW));
            }
            pieces::flex_row("gap: 12px; align-items: center; flex-wrap: wrap; padding: 10px 14px; border: 1px solid system:separator; border-radius: 8px; min-width: 0px;", cells).with_id(format!("workspace-site-version-{at}").as_str())
        })
        .collect();
    out.push(pieces::column("gap: 6px; min-width: 0px;", rows).with_id("workspace-site-versions"));
    let sheet = |sheet: DeploySheet| Act::Deploy(DeployAct::Sheet(sheet));
    let page = shown.page.clone();
    out.push(controls(vec![
        gbutton(app, if rollout.is_some() { "azworkspace-site-more" } else { "azworkspace-pages-rollout" }, "workspace-site-rollout", sheet(DeploySheet::Rollout { page: page.clone() }), may, "azworkspace-pages-not-allowed"),
        gbutton(app, "azworkspace-pages-versions-roll-back", "workspace-site-rollback", sheet(DeploySheet::RollBack { page }), may, "azworkspace-pages-not-allowed"),
    ]));
    out
}

// ---- Health ----

fn fact(level: Option<Level>, label: &str, value: &str) -> Dom {
    pieces::flex_row(
        "gap: 8px; align-items: center; min-width: 0px;",
        vec![level.map_or_else(grey_dot, dot), pieces::block("font-size: 13px; opacity: 0.8; min-width: 110px;", pieces::text(t(label))), pieces::block("font-size: 13px; flex-grow: 1;", pieces::text(value))],
    )
}

fn service_fact(label: &str, service: &azworkspace_core::site_day::Service) -> Dom {
    let (level, word) = match service.state.as_str() {
        "ready" => (Level::Ok, "azworkspace-site-ready"),
        "starting" => (Level::Warn, "azworkspace-site-starting"),
        _ => (Level::Fail, "azworkspace-site-failed-state"),
    };
    let text = if level == Level::Ok || service.note.is_empty() { t(word) } else { format!("{}: {}", t(word), service.note) };
    fact(Some(level), label, &text)
}

/// `1312 MB, 3 processes`, or `1312 MB of 2048 MB, 3 processes` for a site with a limit for all of them. A warning, when the system ended a process
/// because of the memory.
fn app_memory_fact(memory: &AppMemory) -> Dom {
    let with_ends = |text: String, ends: u64| match ends {
        0 => (None, text),
        1.. => (Some(Level::Warn), t_args("azworkspace-site-app-memory-ended", &[("memory", Arg::from(text)), ("count", Arg::from(ends))])),
    };
    let (level, text) = match *memory {
        AppMemory::Holds { held_bytes, limit_bytes, processes, ends_for_memory } => {
            let held = size_text(held_bytes);
            let of = match limit_bytes {
                Some(limit) => t_args("azworkspace-site-memory-of", &[("used", Arg::from(held)), ("total", Arg::from(size_text(limit)))]),
                None => held,
            };
            with_ends(t_args("azworkspace-site-app-memory-now", &[("memory", Arg::from(of)), ("count", Arg::from(processes))]), ends_for_memory)
        }
        AppMemory::NoProcess { ends_for_memory } => with_ends(t("azworkspace-site-app-memory-no-process"), ends_for_memory),
        AppMemory::NotAtRunner => (Some(Level::Warn), t("azworkspace-site-app-memory-not-started")),
        AppMemory::NoAnswer => (Some(Level::Warn), t("azworkspace-site-app-memory-no-answer")),
        AppMemory::NotKnown => (Some(Level::Warn), t("azworkspace-site-app-memory-not-known")),
    };
    fact(level, "azworkspace-site-app-memory", &text)
}

fn server_card(server: &ServerDay, at: usize, now: u64) -> Dom {
    let id = format!("workspace-site-server-{at}");
    let mut rows = vec![pieces::block("font-size: 15px; font-weight: bold;", pieces::text(server.name.as_str()))];
    if !server.reachable {
        rows.push(fact(Some(Level::Fail), "azworkspace-site-server", &t("azworkspace-pages-report-down")));
        return card(&id, rows);
    }
    // Old numbers say nothing about now: its azproxy has stopped, or cannot write.
    let fresh = if server.is_old(now) { Level::Warn } else { Level::Ok };
    rows.push(fact(Some(fresh), "azworkspace-site-server", &if server.counts { t_args("azworkspace-site-reported", &[("ago", Arg::from(ago_seconds(now.saturating_sub(server.checked))))]) } else { t("azworkspace-site-no-numbers") }));
    if let Some(app) = &server.app {
        rows.push(service_fact("azworkspace-site-app", app));
    }
    if let Some(memory) = &server.app_memory {
        rows.push(app_memory_fact(memory));
    }
    if let Some(relay) = &server.relay {
        rows.push(service_fact("azworkspace-site-database", relay));
    }
    if server.counts {
        let errors = per_mille(server.errors, server.requests);
        rows.push(fact(Some(if errors > ERRORS_WARN { Level::Warn } else { Level::Ok }), "azworkspace-site-errors", &share_text(errors)));
        rows.push(fact(None, "azworkspace-site-speed", &format!("{} / {}", time_text(server.p50_us), time_text(server.p95_us))));
    }
    if server.memory_total > 0 {
        rows.push(fact(None, "azworkspace-site-memory", &t_args("azworkspace-site-memory-of", &[("used", Arg::from(size_text(server.memory_bytes))), ("total", Arg::from(size_text(server.memory_total)))])));
        rows.push(fact(None, "azworkspace-site-free", &size_text(server.memory_free)));
    }
    rows.push(match server.certificate {
        Certificate::SelfSigned => fact(Some(Level::Fail), "azworkspace-site-certificate", &t("azworkspace-site-self-signed")),
        Certificate::Ended => fact(Some(Level::Fail), "azworkspace-site-certificate", &t("azworkspace-site-ended")),
        Certificate::Days(days) => fact(Some(if days <= CERT_WARN_DAYS { Level::Warn } else { Level::Ok }), "azworkspace-site-certificate", &t_args("azworkspace-site-days", &[("days", Arg::from(days))])),
        Certificate::None => fact(Some(Level::Warn), "azworkspace-site-certificate", &t("azworkspace-site-no-certificate")),
    });
    card(&id, rows)
}

fn health(day: &SiteDay, shown: &Site, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Vec<Dom> {
    let cards = day.servers.iter().enumerate().map(|(at, server)| pieces::column("min-width: 280px; flex-grow: 1;", vec![server_card(server, at, f.now)])).collect();
    let mut out = vec![pieces::flex_row("gap: 14px; flex-wrap: wrap; align-items: flex-start; min-width: 0px;", cards)];
    let may = f.may_manage_servers(model);
    let mut rows = vec![heading(&t("azworkspace-site-kept"))];
    // Every site can be kept in memory; what the servers say counts for the one that is shown, the last look for the others.
    for (at, site) in sites(model).iter().enumerate() {
        let pinned = if site.host == shown.host { day.servers.iter().any(|server| server.pinned) } else { model.page_rows(f.today).iter().any(|row| row.id == site.page && row.pinned) };
        let press = Act::Deploy(DeployAct::Pin { page: site.page.clone(), pinned: !pinned });
        rows.push(pieces::flex_row(
            "gap: 12px; align-items: center; min-width: 0px;",
            vec![
                pieces::block("font-size: 13px; flex-grow: 1;", pieces::text(site.name.as_str())),
                tag(&t(if pinned { "azworkspace-pages-chip-pinned" } else { "azworkspace-site-not-kept" }), if pinned { GREEN } else { GREY }),
                gbutton(app, if pinned { "azworkspace-site-release" } else { "azworkspace-site-keep" }, &format!("workspace-site-keep-{at}"), press, may, "azworkspace-pages-not-allowed"),
            ],
        ));
    }
    out.push(card("workspace-site-kept", rows));
    out
}

#[cfg(test)]
#[path = "ws_site_ui_test.rs"]
mod ws_site_ui_test;

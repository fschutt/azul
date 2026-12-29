//! The Graphs tab: a dashboard of panels drawn from the history. A line, an area or a bar panel is
//! azul's `Chart`; a gauge is azul's `Gauge`; a number is a big text; a status strip is a row of
//! cells, green, amber or red. The dashboards are data (`workspace.json`): the ones that ship, and
//! the ones the user made, which can be changed panel by panel.
//!
//! The page only reads the state. What a button does is `ws_monitor::reduce`; the callbacks here
//! (a click on a point, a click on a legend entry, a field being typed in) write into the state
//! directly, as the fields of the other pages do.
//!
//! One line of tools is at the top: the open dashboard (its menu has the others), how far back the
//! numbers go, and a "...". A panel has no buttons: its "..." shows when the pointer or the keyboard is
//! on it, and it is the context menu too. The panels are put into another order in a mode of its own
//! ([`Arranging`]). A desktop shows the panels of a row side by side, a phone one column.

use std::collections::{BTreeMap, BTreeSet};

use azul::{
    callbacks::{ChartOnSelectCallbackType, DropDownOnChoiceChangeCallbackType, TextAreaOnTextInputCallbackType, TextInputOnTextInputCallbackType},
    dom::{AttributeType, DropEffect},
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{
        Chart, ChartColor, ChartKind, ChartPoint, ChartSelection, ChartSeries, DropDown, Gauge, GaugeBand, GaugeBandKind, OnTextInputReturn, TextArea, TextAreaState, TextInput, TextInputState,
        TextInputValid,
    },
};
use azul_appkit::{
    commands::{self, Choice, Command, Commands},
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    checks::Level,
    limits::cap_text,
    metrics::{
        alerts::Rule,
        dashboard::{Dashboard, Panel, PanelKind, Threshold},
        export,
        model::{words_key, CATALOG},
        query::Line as Series,
        saved::{Move, Spot},
        source::Part,
        Agg, Answer, Key, Query, Range, Time, Unit,
    },
};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_commands::{again, choice, page_bar, row_dots, with_menu},
    ws_lines::Line,
    ws_look::{self, button, card, controls, frame_page, heading, muted, primary},
    ws_monitor::{self, title_text, Arranging, By, Editor, MonitorAct, Picked},
    Manager,
};

fn s(text: &str) -> AzString {
    AzString::from(text)
}

fn act(a: MonitorAct) -> Act {
    Act::Monitor(a)
}

/// One graph over time: its place, title, unit and size.
pub(crate) struct Course<'a> {
    pub(crate) id: &'a str,
    pub(crate) title: &'a str,
    pub(crate) unit: &'a str,
    pub(crate) width: f32,
    pub(crate) kind: ChartKind,
    /// The steps are whole days of UTC: they keep their date. Shorter steps are shown in the time of this computer.
    pub(crate) whole_days: bool,
}

/// The width of a graph when `per_row` of them share a page that is `width` wide.
pub(crate) fn course_width(width: f32, phone: bool, per_row: usize) -> f32 {
    let room = if width > 100.0 { width } else { 1000.0 } - if phone { 48.0 } else { 240.0 } - 58.0;
    let per_row = if phone { 1.0 } else { per_row.max(1) as f32 };
    ((room - 40.0 * (per_row - 1.0)) / per_row).clamp(240.0, 1200.0)
}

/// Draws the course of one or more numbers, each with its name. The line stops where a step has no value and begins again after it; the page says in words how many steps were missed.
pub(crate) fn course_chart(course: &Course<'_>, lines: Vec<(String, Vec<(u64, Option<f64>)>)>) -> Dom {
    let mut chart = Chart::create(course.kind, course.width, 180.0).with_title(s(course.title)).with_y_unit(s(course.unit)).with_x_time(true);
    for (name, points) in lines.into_iter().take(SERIES_MAX) {
        let points: Vec<ChartPoint> = points
            .into_iter()
            .map(|(at, value)| {
                let x = if course.whole_days { at as f64 } else { at as f64 + offset_at(at) as f64 };
                ChartPoint::create(x, value.unwrap_or(f64::NAN))
            })
            .collect();
        chart = chart.with_added_series(ChartSeries::create(s(&name), points));
    }
    pieces::column("padding: 8px; border: 1px solid system:separator; border-radius: 8px; min-width: 0px;", vec![chart.dom()]).with_id(s(course.id))
}

/// How many seconds the time of this computer is ahead of UTC at a moment: a week with a change of the clock has two of them.
pub(crate) fn offset_at(t: Time) -> i64 {
    use chrono::{Offset, TimeZone};
    let moment = chrono::DateTime::from_timestamp(i64::try_from(t).unwrap_or(0), 0).unwrap_or_default();
    i64::from(chrono::Local.offset_from_utc_datetime(&moment.naive_utc()).fix().local_minus_utc())
}

/// How many cells a status strip has.
const CELLS: usize = 48;

/// The tallest a chart is, in px.
const CHART_HEIGHT: f32 = 220.0;

/// The most series a panel draws; the rest are said in words.
pub(crate) const SERIES_MAX: usize = 12;

// ---- words of numbers and times ----

/// A moment as text, in UTC.
pub(crate) fn when(t: Time) -> String {
    let (y, mo, d, h, mi, _) = export::civil(i64::try_from(t).unwrap_or(0));
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02} UTC")
}

/// The clock of a moment, for the labels of a bar: the hour for a short range, the day for a long one.
fn tick(t: Time, range: Range) -> String {
    let (_, mo, d, h, mi, _) = export::civil(i64::try_from(t).unwrap_or(0));
    if range.seconds() <= 86_400 {
        format!("{h:02}:{mi:02}")
    } else {
        format!("{mo:02}-{d:02}")
    }
}

/// The divisor and the suffix a panel writes its numbers with, so that the axis reads `3.2 GiB` and
/// not `3435973836`. The largest value decides.
fn scale(unit: Unit, largest: f64) -> (f64, String) {
    let steps: &[(f64, &str)] = match unit {
        Unit::Bytes => &[(1.0, " B"), (1024.0, " KiB"), (1_048_576.0, " MiB"), (1_073_741_824.0, " GiB"), (1_099_511_627_776.0, " TiB")],
        Unit::BytesPerSecond => &[(1.0, " B/s"), (1024.0, " KiB/s"), (1_048_576.0, " MiB/s"), (1_073_741_824.0, " GiB/s")],
        Unit::Seconds => &[(1.0, " s"), (60.0, " min"), (3600.0, " h"), (86_400.0, " d")],
        _ => return (1.0, unit.suffix().to_string()),
    };
    let (divisor, suffix) = steps.iter().rev().find(|(d, _)| largest.abs() >= *d).copied().unwrap_or(steps[0]);
    (divisor, suffix.to_string())
}

fn largest(answer: &Answer) -> f64 {
    answer.lines.iter().flat_map(|l| l.points.iter()).map(|p| p.v.abs()).fold(0.0, f64::max)
}

/// What a series is called in a legend: the values of its labels (a server by its name), or the
/// words of the metric when it has none.
fn legend(ws: &Ws, key: &Key) -> String {
    let values: Vec<String> = key
        .labels
        .iter()
        .map(|(label, value)| if label == "server" { ws.workspace.server(value).map_or_else(|| value.clone(), |server| server.name.clone()) } else { value.clone() })
        .collect();
    if values.is_empty() {
        t(&words_key(&key.name))
    } else {
        values.join(" \u{b7} ")
    }
}

/// The question a panel asks for the range that is open: bars fold to a few buckets.
fn query_of(panel: &Panel, range: Range) -> Query {
    let mut query = panel.query.clone();
    query.range = range;
    if panel.kind == PanelKind::Bar && query.step.is_none() {
        query.step = Some(range.seconds() / 24);
    }
    query
}

// ---- the callbacks of the page ----

/// What a chart tells the window: which panel it is, and what its series are called.
struct PanelHook {
    app: RefAny,
    panel: String,
    names: Vec<String>,
}

extern "C" fn on_pick(mut data: RefAny, _info: CallbackInfo, picked: ChartSelection) -> Update {
    let Some((mut app, panel)) = data.downcast_ref::<PanelHook>().map(|h| (h.app.clone(), h.panel.clone())) else {
        return Update::DoNothing;
    };
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    m.ws.monitor.picked = Some(Picked { panel, series: picked.series, index: picked.index, x: picked.x, y: picked.y });
    Update::RefreshDom
}

extern "C" fn on_legend(mut data: RefAny, _info: CallbackInfo, picked: ChartSelection) -> Update {
    let Some((mut app, panel, name)) = data.downcast_ref::<PanelHook>().and_then(|h| Some((h.app.clone(), h.panel.clone(), h.names.get(picked.series)?.clone()))) else {
        return Update::DoNothing;
    };
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let key = (panel, name);
    if !m.ws.monitor.hidden.remove(&key) {
        m.ws.monitor.hidden.insert(key);
    }
    Update::RefreshDom
}

/// The fields of the forms of this page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Draft {
    Title,
    Warn,
    Fail,
    Rename,
    Import,
}

struct DraftRef {
    app: RefAny,
    which: Draft,
}

fn keep(data: &mut RefAny, text: &str) {
    let Some((mut app, which)) = data.downcast_ref::<DraftRef>().map(|r| (r.app.clone(), r.which)) else {
        return;
    };
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return;
    };
    let max = if which == Draft::Import { export::IMPORT_MAX_BYTES } else { 200 };
    let text = cap_text(text, max, "azworkspace-limit-name").0;
    let mon = &mut m.ws.monitor;
    match which {
        Draft::Title => {
            if let Some(editor) = &mut mon.editor {
                editor.title = text;
            }
        }
        Draft::Warn => {
            if let Some(editor) = &mut mon.editor {
                editor.warn = text;
            }
        }
        Draft::Fail => {
            if let Some(editor) = &mut mon.editor {
                editor.fail = text;
            }
        }
        Draft::Rename => mon.rename = Some(text),
        Draft::Import => mon.import = Some(text),
    }
}

extern "C" fn on_input(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    keep(&mut data, state.get_text().as_str());
    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes }
}

extern "C" fn on_area(mut data: RefAny, _info: CallbackInfo, state: TextAreaState) -> OnTextInputReturn {
    keep(&mut data, state.get_text().as_str());
    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes }
}

/// A labelled one-line field that keeps what is typed in the state of the monitor.
fn field(app: &RefAny, which: Draft, value: &str, label: &str, id: &str, css: &str) -> Dom {
    let target = RefAny::new(DraftRef { app: app.clone(), which });
    let input = TextInput::create()
        .with_text(s(value))
        .with_accessibility_name(s(&t(label)))
        .with_on_text_input(target, on_input as TextInputOnTextInputCallbackType)
        .dom()
        .with_id(s(id));
    pieces::column(css, vec![pieces::block("font-size: 12px;", pieces::text(t(label))), input])
}

/// Which list of the editor a dropdown chooses from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pick {
    Metric,
    Kind,
    Agg,
    By,
    Direction,
}

struct PickRef {
    app: RefAny,
    which: Pick,
}

extern "C" fn on_choice(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    let Some((mut app, which)) = data.downcast_ref::<PickRef>().map(|r| (r.app.clone(), r.which)) else {
        return Update::DoNothing;
    };
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let options = m.ws.monitor.editor.as_ref().map(|e| by_options(&m.ws, e)).unwrap_or_default();
    let Some(editor) = &mut m.ws.monitor.editor else {
        return Update::DoNothing;
    };
    match which {
        Pick::Metric => editor.pick_metric(index),
        Pick::Kind => editor.kind = PanelKind::ALL[index.min(PanelKind::ALL.len() - 1)],
        Pick::Agg => editor.agg = Agg::ALL[index.min(Agg::ALL.len() - 1)],
        Pick::By => {
            if let Some(chosen) = options.get(index) {
                editor.by = chosen.clone();
            }
        }
        Pick::Direction => editor.below = index == 1,
    }
    Update::RefreshDom
}

fn dropdown(app: &RefAny, which: Pick, choices: Vec<String>, selected: usize, label: &str, id: &str) -> Dom {
    let names: Vec<AzString> = choices.iter().map(|c| s(c)).collect();
    let menu = DropDown::create(StringVec::from(names))
        .with_selected(selected)
        .with_accessibility_name(s(&t(label)))
        .with_on_choice_change(RefAny::new(PickRef { app: app.clone(), which }), on_choice as DropDownOnChoiceChangeCallbackType)
        .dom()
        .with_id(s(id));
    pieces::column("gap: 3px; min-width: 0px; flex-grow: 1;", vec![pieces::block("font-size: 12px;", pieces::text(t(label))), menu])
}

// ---- sizes ----

/// The width of a chart, in px, for a row of `per_row` panels.
fn chart_width(ws: &Ws, per_row: usize) -> f32 {
    let side = if ws.phone {
        // a phone's closed sidebar is a bar at the foot
        0.0
    } else {
        match ws.sidebar {
            azul::widgets::SidebarState::Expanded => 240.0,
            azul::widgets::SidebarState::Rail => 18.0,
            azul::widgets::SidebarState::Handle => 16.0,
        }
    };
    let width = if ws.width > 100.0 { ws.width } else { 1000.0 };
    // the edges of the page and, where one can stand, its scrollbar
    let room = width - side - 32.0 - if ws.phone { 0.0 } else { 14.0 };
    let per_row = if ws.phone { 1.0 } else { per_row.max(1) as f32 };
    // each card has 14 px to the next one, and its own edges and border round the chart
    ((room - 14.0 * (per_row - 1.0)) / per_row - 26.0).clamp(240.0, 1600.0)
}

// ---- the page ----

/// The page of the Graphs view of the open section: one line of tools, then the panels.
pub(crate) fn page(m: &Manager, app: &RefAny, _lines: &[Line]) -> Dom {
    let ws = &m.ws;
    let mon = &ws.monitor;
    // a panel that is made or changed has the page for itself
    if let Some(editor) = &mon.editor {
        return frame_page("workspace-page-graphs", vec![editor_card(ws, app, editor)]);
    }
    let now = ws_monitor::now();
    let open = ws_monitor::open_dashboard(ws);
    let answers: BTreeMap<String, Answer> = open
        .iter()
        .flat_map(|dashboard| dashboard.rows.iter().flat_map(|row| &row.panels))
        .map(|panel| (panel.id.clone(), mon.engine.answer(&query_of(panel, mon.range), now)))
        .collect();
    let mut children: Vec<Dom> = vec![tools(ws, app, open.as_ref(), answers.values().any(|answer| !answer.is_empty()), now)];
    children.extend(mon.import.as_ref().map(|text| import_card(app, text)));
    children.extend(mon.rename.as_ref().map(|name| rename_card(app, name)));
    children.extend(mon.export.as_ref().map(|shown| export_card(app, shown)));
    let Some(dashboard) = open else {
        children.push(card("workspace-graphs-none", vec![muted(&t("azworkspace-monitor-no-dashboard"))]));
        return frame_page("workspace-page-graphs", children);
    };
    if dashboard.rows.is_empty() {
        let mut rows = vec![muted(&t("azworkspace-graphs-no-panels"))];
        if mon.arranging == Arranging::Off {
            rows.push(controls(vec![button(app, "azworkspace-graphs-add-panel", "workspace-graphs-add-panel", act(MonitorAct::PanelNew))]));
        }
        children.push(card("workspace-graphs-empty", rows));
    }
    match mon.arranging {
        Arranging::On => children.push(arrange_board(ws, app, &dashboard)),
        Arranging::Off => {
            children.extend(gaps_card(ws, app, &dashboard));
            children.extend(panels(ws, app, &dashboard, &answers, now));
            children.push(muted(&t("azworkspace-graphs-history-note")).with_id(s("workspace-graphs-note")));
        }
    }
    frame_page("workspace-page-graphs", children)
}

// ---- the line at the top ----

/// The one line of tools: which dashboard, how far back, and the "..." with the rest. While panels are put into another order: a new panel,
/// and Done.
fn tools(ws: &Ws, app: &RefAny, open: Option<&Dashboard>, has_data: bool, now: Time) -> Dom {
    let mon = &ws.monitor;
    let ids = ws_monitor::dashboard_ids(ws);
    let mut parts: Vec<Dom> = Vec::new();
    if ids.len() > 1 {
        let name = open.map_or_else(|| t("azworkspace-graphs-dashboard"), |dashboard| ws_monitor::title_text(&dashboard.title));
        parts.push(commands::picker::<Manager>(app, &name, &dashboards(ws, &ids, open)));
    }
    let space = || Dom::create_div().with_css("flex-grow: 1; flex-basis: 0px; min-width: 0px;");
    match mon.arranging {
        Arranging::On => {
            parts.push(space());
            parts.push(button(app, "azworkspace-graphs-add-panel", "workspace-graphs-add-panel", act(MonitorAct::PanelNew)));
            let done = Command::new("workspace-graphs-done", "azworkspace-graphs-done", "check", act(MonitorAct::Arrange(Arranging::Off)));
            parts.push(page_bar(app, &Commands::of("workspace-graphs", t("azworkspace-view-graphs")).main(done)));
        }
        Arranging::Off => {
            let ranges: Vec<Choice<Act>> = Range::ALL.iter().map(|range| Choice::new(format!("workspace-graphs-range-{}", range.code()), format!("azworkspace-range-{}", range.code()), act(MonitorAct::Range(*range)))).collect();
            parts.push(choice(app, "workspace-graphs-ranges", "azworkspace-graphs-range", &ranges, Range::ALL.iter().position(|range| *range == mon.range)));
            parts.push(space());
            let looked_at = mon.engine.looked_at;
            if looked_at > 0 && now.saturating_sub(looked_at) > STALE {
                parts.push(muted(&measured(now.saturating_sub(looked_at))).with_id(s("workspace-graphs-age")));
            }
            parts.push(row_dots(app, &more(ws, has_data)));
        }
    }
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 10px; flex-shrink: 0; min-width: 0px;")
        .with_children(DomVec::from_vec(parts))
        .with_id(s("workspace-graphs-tools"))
}

/// Numbers that are older than this many seconds say how old they are.
const STALE: u64 = 600;

fn measured(seconds: u64) -> String {
    t_args("azworkspace-graphs-as-of", &[("ago", Arg::from(ws_look::ago_seconds(seconds)))])
}

/// The menu of the dashboard's name: the dashboards, a new one, and what can be done with an open one of the user's.
fn dashboards(ws: &Ws, ids: &[String], open: Option<&Dashboard>) -> Commands<Act> {
    let all = ws.workspace.monitor.all_dashboards();
    let list = ids.iter().filter_map(|id| all.iter().find(|dashboard| dashboard.id == *id)).fold(Commands::of("workspace-graphs-dash", "azworkspace-graphs-dashboard"), |list, dashboard| {
        let is_open = open.is_some_and(|open| open.id == dashboard.id);
        list.with(Command::new(format!("workspace-graphs-dash-{}", dashboard.id), ws_monitor::title_text(&dashboard.title), "dashboard", act(MonitorAct::Dashboard(dashboard.id.clone()))).marked(is_open))
    });
    let list = list
        .line()
        .with(Command::new("workspace-graphs-new", "azworkspace-graphs-new", "add", act(MonitorAct::NewDashboard)))
        .with(Command::new("workspace-graphs-import", "azworkspace-graphs-import", "upload", act(MonitorAct::ImportOpen)));
    if open.is_none_or(|open| open.shipped) {
        return list;
    }
    list.line()
        .with(Command::new("workspace-graphs-rename", "azworkspace-graphs-rename", "edit", act(MonitorAct::RenameOpen)))
        .with(Command::new("workspace-graphs-copy", "azworkspace-graphs-duplicate", "content_copy", act(MonitorAct::CopyDashboard)))
        .danger(Command::new("workspace-graphs-delete", "azworkspace-graphs-delete-dashboard", "delete", Act::Ask(Box::new(act(MonitorAct::DeleteDashboard)))))
}

/// The "..." of the page: another order, the numbers as files, and how often the page renews itself.
fn more(ws: &Ws, has_data: bool) -> Commands<Act> {
    let every = |seconds: u32| match seconds {
        0 => t("azworkspace-graphs-auto-off"),
        1..60 => t_args("azworkspace-graphs-auto-seconds", &[("count", Arg::from(u64::from(seconds)))]),
        _ => t_args("azworkspace-graphs-auto-minutes", &[("count", Arg::from(u64::from(seconds / 60)))]),
    };
    let renewals = azworkspace_core::metrics::saved::REFRESH_CHOICES
        .iter()
        .map(|seconds| Command::new(format!("workspace-graphs-auto-{seconds}"), every(*seconds), "refresh", act(MonitorAct::AutoRefresh(*seconds))).marked(ws.workspace.monitor.settings.refresh_seconds == *seconds))
        .collect();
    Commands::of("workspace-graphs", t("azworkspace-view-graphs"))
        .with(Command::new("workspace-graphs-arrange", "azworkspace-graphs-arrange", "edit", act(MonitorAct::Arrange(Arranging::On))))
        .with(again("workspace-graphs-refresh", "azworkspace-graphs-refresh", act(MonitorAct::Refresh)))
        .line()
        .with(Command::new("workspace-graphs-export", "azworkspace-graphs-export", "download", act(MonitorAct::ExportDashboard)))
        .with(Command::new("workspace-graphs-csv", "azworkspace-graphs-export-all", "table_chart", act(MonitorAct::CsvAll)).held_while(!has_data, "azworkspace-graphs-no-data"))
        .group("azworkspace-graphs-auto", renewals)
}

// ---- which panels are drawn where ----

/// Whether a panel is one number: several of them share a line.
fn is_number(panel: &Panel) -> bool {
    panel.kind == PanelKind::Stat
}

/// The rows as the page draws them. A panel without data is in none of them (the second list). Numbers that follow each other share one line,
/// and two charts that lost their neighbours stand side by side.
fn drawn<'a>(dashboard: &'a Dashboard, has_data: impl Fn(&Panel) -> bool) -> (Vec<Vec<&'a Panel>>, Vec<&'a Panel>) {
    struct Drawn<'a> {
        panels: Vec<&'a Panel>,
        lost: bool,
    }
    let mut rows: Vec<Drawn<'a>> = Vec::new();
    let mut empty = Vec::new();
    for row in &dashboard.rows {
        let (panels, without): (Vec<&Panel>, Vec<&Panel>) = row.panels.iter().partition(|panel| has_data(panel));
        let lost = !without.is_empty();
        empty.extend(without);
        if panels.is_empty() {
            continue;
        }
        let numbers = panels.iter().all(|panel| is_number(panel));
        match rows.last_mut() {
            Some(before) if numbers && before.panels.iter().all(|panel| is_number(panel)) => before.panels.extend(panels),
            Some(before) if lost && before.lost && !numbers && before.panels.len() == 1 && panels.len() == 1 && !is_number(before.panels[0]) => before.panels.extend(panels),
            _ => rows.push(Drawn { panels, lost }),
        }
    }
    (rows.into_iter().map(|row| row.panels).collect(), empty)
}

/// The panels with their numbers, and one line for those that have none yet.
fn panels(ws: &Ws, app: &RefAny, dashboard: &Dashboard, answers: &BTreeMap<String, Answer>, now: Time) -> Vec<Dom> {
    let (rows, empty) = drawn(dashboard, |panel| answers.get(&panel.id).is_some_and(|answer| !answer.is_empty()));
    let mut out: Vec<Dom> = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        let numbers = row.iter().all(|panel| is_number(panel));
        let cells: Vec<Dom> = row.iter().filter_map(|panel| answers.get(&panel.id).map(|answer| panel_card(ws, app, panel, answer, row.len(), now))).collect();
        // numbers are small: two of them have room beside each other on a phone too
        let css = if ws.phone && !numbers { "flex-direction: column;" } else { "flex-direction: row; flex-wrap: wrap;" };
        out.push(Dom::create_div().with_css(format!("display: flex; {css} gap: 14px; flex-shrink: 0; min-width: 0px;")).with_children(DomVec::from_vec(cells)).with_id(s(&format!("workspace-graphs-row-{r}"))));
    }
    if !empty.is_empty() {
        out.push(without_data(ws, app, &empty));
    }
    out
}

/// "No data yet": the names of the panels that have none, in one line. No zero is drawn, and no empty box.
fn without_data(ws: &Ws, app: &RefAny, empty: &[&Panel]) -> Dom {
    let mut words = vec![pieces::block("font-size: 12px; font-weight: bold; flex-shrink: 0;", pieces::text(t("azworkspace-graphs-no-data")))];
    words.extend(empty.iter().map(|panel| {
        let name = pieces::block("font-size: 12px; padding: 2px 8px; border-radius: 9px; background: rgba(127, 127, 127, 0.16);", pieces::text(title_text(&panel.title)));
        with_menu(name.with_id(s(&format!("workspace-panel-empty-{}", panel.id))), app, &panel_commands(panel, false))
    }));
    let mut rows = vec![Dom::create_div().with_css("display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 8px; min-width: 0px;").with_children(DomVec::from_vec(words))];
    if ws.monitor.invented {
        rows.push(muted(&t("azworkspace-graphs-no-data-invented")));
    }
    pieces::column("gap: 4px; flex-shrink: 0; min-width: 0px;", rows).with_id(s("workspace-graphs-no-data"))
}

/// What can be done with a panel. Whoever changes one of a built-in dashboard gets a copy of that dashboard.
fn panel_commands(panel: &Panel, has_data: bool) -> Commands<Act> {
    let id = &panel.id;
    Commands::of(format!("workspace-panel-{id}"), title_text(&panel.title))
        .with(Command::new(format!("workspace-panel-edit-{id}"), "azworkspace-graphs-edit", "edit", act(MonitorAct::PanelEdit(id.clone()))))
        .with(Command::new(format!("workspace-panel-csv-{id}"), "azworkspace-graphs-csv", "table_chart", act(MonitorAct::Csv(id.clone()))).held_while(!has_data, "azworkspace-graphs-no-data"))
        .danger(Command::new(format!("workspace-panel-delete-{id}"), "azworkspace-graphs-remove", "delete", Act::Ask(Box::new(act(MonitorAct::PanelDelete(id.clone()))))))
}

// ---- another order ----

/// What a place in the board tells the window: what is dragged away from it, or where something is put down.
struct PlaceRef {
    app: RefAny,
    /// The panel that lies there; none for the gap between two rows.
    panel: Option<String>,
    /// The number of the row it is in, or the row that a gap is before.
    row: usize,
}

/// The kind of what is dragged, so that no other thing is put down here.
const DRAG_MIME: &str = "application/x-azul-panel";

extern "C" fn on_drag_start(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, Some(panel))) = data.downcast_ref::<PlaceRef>().map(|place| (place.app.clone(), place.panel.clone())) else {
        return Update::DoNothing;
    };
    info.set_drag_data(s(DRAG_MIME), panel.clone().into_bytes());
    if let Some(mut m) = app.downcast_mut::<Manager>() {
        m.ws.monitor.dragged = Some(panel);
    }
    Update::DoNothing
}

/// The panel that is being dragged over a place of `data`.
fn dragged(data: &mut RefAny) -> Option<(RefAny, String)> {
    let app = data.downcast_ref::<PlaceRef>().map(|place| place.app.clone())?;
    let panel = app.clone().downcast_ref::<Manager>().and_then(|m| m.ws.monitor.dragged.clone())?;
    Some((app, panel))
}

extern "C" fn on_drag_over(mut data: RefAny, mut info: CallbackInfo) -> Update {
    if dragged(&mut data).is_some() {
        info.accept_drop();
        info.set_drop_effect(DropEffect::Move);
    }
    Update::DoNothing
}

extern "C" fn on_drop(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, panel)) = dragged(&mut data) else {
        return Update::DoNothing;
    };
    info.stop_propagation();
    let is_right_half = || match (info.get_cursor_relative_to_node().into_option(), info.get_hit_node_rect().into_option()) {
        (Some(at), Some(rect)) => at.x > rect.size.width / 2.0,
        (None, _) | (_, None) => false,
    };
    let spot = match data.downcast_ref::<PlaceRef>().map(|place| (place.panel.clone(), place.row)) {
        Some((Some(onto), _)) if is_right_half() => Spot::After(onto),
        Some((Some(onto), _)) => Spot::Before(onto),
        Some((None, row)) => Spot::Row(row),
        None => return Update::DoNothing,
    };
    crate::ws_actions::run(&mut app, &mut info, act(MonitorAct::PanelPlace(panel, spot)))
}

/// `dom` as a place where a panel is put down.
fn droppable(dom: Dom, app: &RefAny, panel: Option<&str>, row: usize) -> Dom {
    let place = RefAny::new(PlaceRef { app: app.clone(), panel: panel.map(str::to_string), row });
    dom.with_callback(EventFilter::Hover(HoverEventFilter::DragOver), place.clone(), on_drag_over).with_callback(EventFilter::Hover(HoverEventFilter::Drop), place, on_drop)
}

/// The dashboard as a board of small tiles, all of them at once: a tile is dragged onto another one, or between two rows. The "..." of a tile
/// has the same moves for the keyboard.
fn arrange_board(ws: &Ws, app: &RefAny, dashboard: &Dashboard) -> Dom {
    let gap = |row: usize| {
        let strip = Dom::create_div().with_css("height: 14px; border-radius: 4px; flex-shrink: 0; :drag-over { background: system:accent; }").with_id(s(&format!("workspace-graphs-gap-{row}")));
        droppable(strip, app, None, row)
    };
    let mut rows = vec![gap(0)];
    for (r, row) in dashboard.rows.iter().enumerate() {
        let tiles: Vec<Dom> = row.panels.iter().enumerate().map(|(c, panel)| tile(ws, app, dashboard, panel, (r, c))).collect();
        rows.push(Dom::create_div().with_css("display: flex; flex-direction: row; flex-wrap: wrap; gap: 10px; flex-shrink: 0; min-width: 0px;").with_children(DomVec::from_vec(tiles)).with_id(s(&format!("workspace-graphs-row-{r}"))));
        rows.push(gap(r + 1));
    }
    pieces::column("flex-shrink: 0; min-width: 0px;", rows).with_id(s("workspace-graphs-board"))
}

fn tile(ws: &Ws, app: &RefAny, dashboard: &Dashboard, panel: &Panel, (row, column): (usize, usize)) -> Dom {
    let id = &panel.id;
    let to = |way: Move, name: &str, label: &str, icon: &'static str| Command::new(format!("workspace-panel-{name}-{id}"), label, icon, act(MonitorAct::PanelMove(id.clone(), way)));
    let in_row = dashboard.rows.get(row).map_or(0, |row| row.panels.len());
    let list = panel_commands(panel, true)
        .with(Command::new(format!("workspace-panel-copy-{id}"), "azworkspace-graphs-duplicate", "content_copy", act(MonitorAct::PanelCopy(id.clone()))))
        .line()
        .with_some((column > 0).then(|| to(Move::Left, "left", "azworkspace-graphs-move-left", "arrow_back")))
        .with_some((column + 1 < in_row).then(|| to(Move::Right, "right", "azworkspace-graphs-move-right", "arrow_forward")))
        .with_some((row > 0 || in_row > 1).then(|| to(Move::Up, "up", "azworkspace-graphs-move-up", "arrow_upward")))
        .with_some((row + 1 < dashboard.rows.len() || in_row > 1).then(|| to(Move::Down, "down", "azworkspace-graphs-move-down", "arrow_downward")));
    let words = pieces::column(
        "gap: 2px; flex-grow: 1; min-width: 0px;",
        vec![pieces::block("font-weight: bold; font-size: 13px;", pieces::text(title_text(&panel.title))), muted(&t(&panel.kind.words_key()))],
    );
    let width = if ws.phone { "flex: 1 1 100%;" } else { "flex: 1 1 200px;" };
    let tile = pieces::flex_row(
        &format!(
            "gap: 10px; align-items: center; padding: 8px 10px; min-height: 44px; {width} box-sizing: border-box; cursor: grab; border: 1px solid system:separator; border-radius: 8px; \
             background: system:control-background; -azul-user-select: none; :drag-over {{ border-color: system:accent; }}"
        ),
        vec![Dom::create_icon(s("drag_indicator")), words, row_dots(app, &list)],
    )
    .with_id(s(&format!("workspace-panel-{id}")))
    .with_attributes(vec![AttributeType::draggable(true)]);
    let place = RefAny::new(PlaceRef { app: app.clone(), panel: Some(id.clone()), row });
    let tile = tile.with_callback(EventFilter::Hover(HoverEventFilter::DragStart), place, on_drag_start);
    with_menu(droppable(tile, app, Some(id), row), app, &list)
}

// ---- what could not be measured ----

/// The parts of the workspace a dashboard draws from.
fn parts_of(dashboard: &Dashboard) -> BTreeSet<&'static str> {
    let mut parts = BTreeSet::new();
    for panel in dashboard.rows.iter().flat_map(|r| &r.panels) {
        parts.insert(part_code(&panel.query.name));
    }
    parts
}

fn part_code(metric: &str) -> &'static str {
    match metric.split('.').next().unwrap_or("") {
        "server" => "servers",
        "mail" => "mail",
        "drive" => "drive",
        "domain" => "domains",
        "pages" => "pages",
        "runner" => "runners",
        "watch" => "watch",
        "storage" => "storage",
        _ => "workspace",
    }
}

/// The server a gap's source is about, by name.
fn source_name(ws: &Ws, source: &str) -> String {
    let id = source.split_once(':').map_or(source, |(_, id)| id);
    ws.workspace.server(id).map_or_else(String::new, |server| server.name.clone())
}

/// Says what the history lacks on this dashboard: a machine that did not answer, a number only
/// the app can read, a server without a history timer. A page never draws a zero where nothing was
/// measured; this card says why.
fn gaps_card(ws: &Ws, app: &RefAny, dashboard: &Dashboard) -> Option<Dom> {
    let parts = parts_of(dashboard);
    let mut rows: Vec<Dom> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for gap in ws.monitor.engine.all_gaps() {
        if !parts.contains(gap.part.code()) && !(gap.part == Part::Servers && parts.contains("mail")) {
            continue;
        }
        let name = source_name(ws, &gap.source);
        let text = ws_look::say(&gap.why);
        let line = if name.is_empty() { text } else { format!("{name}: {text}") };
        if !seen.insert(line.clone()) {
            continue;
        }
        let mut end: Vec<Dom> = Vec::new();
        if gap.what == "history" {
            let server = gap.source.split_once(':').map_or("", |(_, id)| id).to_string();
            use azworkspace_core::metrics::source_server::Sampler;
            let can = matches!(ws.monitor.engine.samplers.get(&server), Some(Sampler::None | Sampler::Stale));
            if can && !server.is_empty() {
                let busy = ws.monitor.installing.contains(&server);
                end.push(if busy {
                    ws_look::idle_button(app, "azworkspace-monitor-install", &format!("workspace-timer-{server}"), act(MonitorAct::InstallTimer(server)), "azworkspace-monitor-installing")
                } else {
                    button(app, "azworkspace-monitor-install", &format!("workspace-timer-{server}"), act(MonitorAct::InstallTimer(server)))
                });
            }
        }
        let mut row = vec![pieces::block("flex-grow: 1; min-width: 0px; font-size: 12px;", pieces::text(line))];
        row.extend(end);
        rows.push(pieces::flex_row("gap: 8px; align-items: center; flex-wrap: wrap;", row));
    }
    if rows.is_empty() {
        return None;
    }
    let mut children = vec![heading(&t("azworkspace-graphs-gaps"))];
    children.extend(rows);
    Some(card("workspace-graphs-gaps", children))
}

// ---- the forms ----

fn by_label(by: &By) -> String {
    match by {
        By::Every => t("azworkspace-graphs-by-every"),
        By::One => t("azworkspace-graphs-by-one"),
        By::Labels(labels) => t_args("azworkspace-graphs-by-label", &[("label", Arg::from(labels.join(" + ")))]),
    }
}

/// The ways the panel being edited can fold its series: every one, one line, or by one label of the
/// series the history holds (and the way it already has).
fn by_options(ws: &Ws, editor: &Editor) -> Vec<By> {
    let mut labels: BTreeSet<String> = BTreeSet::new();
    for (key, _) in ws.monitor.engine.store().matching(CATALOG[editor.metric].name, &[]) {
        for (label, _) in &key.labels {
            labels.insert(label.clone());
        }
    }
    let mut options = vec![By::Every, By::One];
    options.extend(labels.into_iter().map(|l| By::Labels(vec![l])));
    if !options.contains(&editor.by) {
        options.push(editor.by.clone());
    }
    options
}

/// The form of a panel.
fn editor_card(ws: &Ws, app: &RefAny, editor: &Editor) -> Dom {
    let metrics: Vec<String> = CATALOG.iter().map(|i| t(&words_key(i.name))).collect();
    let kinds: Vec<String> = PanelKind::ALL.iter().map(|k| t(&k.words_key())).collect();
    let aggs: Vec<String> = Agg::ALL.iter().map(|a| t(&format!("azworkspace-agg-{}", a.code()))).collect();
    let options = by_options(ws, editor);
    let by: Vec<String> = options.iter().map(by_label).collect();
    let by_at = options.iter().position(|o| *o == editor.by).unwrap_or(0);
    let directions = vec![t("azworkspace-graphs-limit-above"), t("azworkspace-graphs-limit-below")];
    let mut children = vec![
        heading(&t(if editor.panel.is_some() { "azworkspace-graphs-editor-edit" } else { "azworkspace-graphs-editor-add" })),
        field(app, Draft::Title, &editor.title, "azworkspace-graphs-field-title", "workspace-editor-title", "gap: 3px; min-width: 0px;"),
        dropdown(app, Pick::Metric, metrics, editor.metric, "azworkspace-graphs-field-metric", "workspace-editor-metric"),
        controls(vec![
            dropdown(app, Pick::Kind, kinds, PanelKind::ALL.iter().position(|k| *k == editor.kind).unwrap_or(0), "azworkspace-graphs-field-kind", "workspace-editor-kind"),
            dropdown(app, Pick::Agg, aggs, Agg::ALL.iter().position(|a| *a == editor.agg).unwrap_or(0), "azworkspace-graphs-field-agg", "workspace-editor-agg"),
            dropdown(app, Pick::By, by, by_at, "azworkspace-graphs-field-by", "workspace-editor-by"),
        ]),
        controls(vec![
            field(app, Draft::Warn, &editor.warn, "azworkspace-graphs-field-warn", "workspace-editor-warn", "gap: 3px; min-width: 0px; width: 130px;"),
            field(app, Draft::Fail, &editor.fail, "azworkspace-graphs-field-fail", "workspace-editor-fail", "gap: 3px; min-width: 0px; width: 130px;"),
            dropdown(app, Pick::Direction, directions, usize::from(editor.below), "azworkspace-graphs-field-direction", "workspace-editor-direction"),
        ]),
    ];
    if let Some(problem) = &editor.problem {
        children.push(pieces::block("font-size: 13px; color: system:danger;", pieces::text(ws_look::say(problem))).with_id(s("workspace-editor-problem")));
    }
    children.push(controls(vec![
        button(app, "azworkspace-graphs-cancel", "workspace-editor-cancel", act(MonitorAct::EditorCancel)),
        primary(app, "azworkspace-graphs-save", "workspace-editor-save", act(MonitorAct::EditorSave)),
    ]));
    card("workspace-graphs-editor", children)
}

fn import_card(app: &RefAny, text: &str) -> Dom {
    let target = RefAny::new(DraftRef { app: app.clone(), which: Draft::Import });
    let area = TextArea::create()
        .with_text(s(text))
        .with_placeholder(s(&t("azworkspace-graphs-import-placeholder")))
        .with_accessibility_name(s(&t("azworkspace-graphs-import")))
        .with_on_text_input(target, on_area as TextAreaOnTextInputCallbackType)
        .dom()
        .with_id(s("workspace-import-text"))
        .with_css("min-height: 140px; font-family: monospace; font-size: 12px;");
    card(
        "workspace-graphs-import-card",
        vec![
            heading(&t("azworkspace-graphs-import")),
            area,
            controls(vec![
                button(app, "azworkspace-graphs-cancel", "workspace-import-cancel", act(MonitorAct::ImportCancel)),
                primary(app, "azworkspace-graphs-import-apply", "workspace-import-apply", act(MonitorAct::ImportApply)),
            ]),
        ],
    )
}

fn rename_card(app: &RefAny, name: &str) -> Dom {
    card(
        "workspace-graphs-rename-card",
        vec![
            field(app, Draft::Rename, name, "azworkspace-graphs-field-title", "workspace-rename-title", "gap: 3px; min-width: 0px;"),
            controls(vec![
                button(app, "azworkspace-graphs-cancel", "workspace-rename-cancel", act(MonitorAct::RenameCancel)),
                primary(app, "azworkspace-graphs-save", "workspace-rename-save", act(MonitorAct::RenameSave)),
            ]),
        ],
    )
}

/// The lines of a file that its card shows: each is an element of the page.
const EXPORT_LINES: usize = 200;

pub(crate) fn export_card(app: &RefAny, shown: &ws_monitor::Export) -> Dom {
    let mut children = vec![heading(&t(shown.title))];
    if let Some(note) = &shown.note {
        children.push(muted(&ws_look::say(note)));
    }
    // The first lines; Copy and Save take the whole text.
    let first = shown.text.lines().take(EXPORT_LINES).collect::<Vec<_>>().join("\n");
    children.push(ws_look::code_block("workspace-export-text", &first));
    let list = Commands::of("workspace-export", t(shown.title))
        .main(Command::new("workspace-export-save", "azworkspace-adv-save", "save", act(MonitorAct::ExportSave)))
        .sign(Command::new("workspace-export-copy", "azworkspace-copy", "content_copy", act(MonitorAct::ExportCopy)));
    children.push(controls(vec![page_bar(app, &list), button(app, "azworkspace-close", "workspace-export-close", act(MonitorAct::ExportClose))]));
    card("workspace-graphs-export-card", children)
}

// ---- a panel ----

/// The class of the "..." of a panel.
const PANEL_TOOLS: &str = "workspace-panel-tools";

/// One panel with data in its card: what it draws. Its "..." stands in the corner while the pointer is over the panel or the keyboard is in
/// it; a phone, which has no pointer, always shows it.
fn panel_card(ws: &Ws, app: &RefAny, panel: &Panel, answer: &Answer, per_row: usize, now: Time) -> Dom {
    let title = title_text(&panel.title);
    let heading = || pieces::block("font-weight: bold; font-size: 13px; padding-right: 40px;", pieces::text(title.as_str()));
    let mut children: Vec<Dom> = match panel.kind {
        PanelKind::Line | PanelKind::Area | PanelKind::Bar => vec![chart_of(ws, app, panel, answer, &title, per_row)],
        PanelKind::Gauge => vec![heading(), gauges(ws, panel, answer)],
        PanelKind::Stat => vec![heading(), stats(ws, panel, answer, now)],
        PanelKind::StateTimeline => vec![heading(), strips(ws, answer)],
    };
    if let Some(text) = picked_text(ws, panel, answer) {
        children.push(muted(&text).with_id(s(&format!("workspace-panel-picked-{}", panel.id))));
    }
    if answer.lines.len() > SERIES_MAX {
        children.push(muted(&t_args("azworkspace-graphs-more-series", &[("count", Arg::from(answer.lines.len() - SERIES_MAX))])));
    }
    let list = panel_commands(panel, true);
    let corner = Dom::create_div().with_css("position: absolute; top: 6px; right: 6px;").with_class(s(PANEL_TOOLS)).with_child(row_dots(app, &list));
    children.push(corner);
    let width = if is_number(panel) {
        "flex: 1 1 150px;"
    } else if ws.phone {
        ""
    } else {
        "flex: 1 1 320px;"
    };
    // `>`: a rule for a child of the panel; the tokenizer loses a descendant in a nested rule
    let tools = if ws.phone { String::new() } else { format!(".{PANEL_TOOLS} {{ opacity: 0; }} :hover > .{PANEL_TOOLS} {{ opacity: 1; }} :focus-within > .{PANEL_TOOLS} {{ opacity: 1; }}") };
    let panel = pieces::column(
        &format!("position: relative; gap: 8px; padding: 12px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 8px; min-width: 0px; box-sizing: border-box; {width} {tools}"),
        children,
    )
    .with_id(s(&format!("workspace-panel-{}", panel.id)));
    with_menu(panel, app, &list)
}

/// What the point the user picked says.
fn picked_text(ws: &Ws, panel: &Panel, answer: &Answer) -> Option<String> {
    let picked = ws.monitor.picked.as_ref().filter(|p| p.panel == panel.id)?;
    let line: &Series = answer.lines.get(picked.series)?;
    let point = line.points.get(picked.index)?;
    let unit = panel.unit();
    Some(t_args(
        "azworkspace-graphs-picked",
        &[("name", Arg::from(legend(ws, &line.key))), ("value", Arg::from(unit.format(point.v))), ("time", Arg::from(when(point.t)))],
    ))
}

// ---- charts ----

fn chart_of(ws: &Ws, app: &RefAny, panel: &Panel, answer: &Answer, title: &str, per_row: usize) -> Dom {
    let mon = &ws.monitor;
    let unit = panel.unit();
    let (divisor, suffix) = scale(unit, largest(answer));
    let width = chart_width(ws, per_row);
    let bars = panel.kind == PanelKind::Bar;
    let kind = match panel.kind {
        PanelKind::Area => ChartKind::Area,
        PanelKind::Bar => ChartKind::Bar,
        _ => ChartKind::Line,
    };
    let lines: Vec<&Series> = answer.lines.iter().take(SERIES_MAX).collect();
    let names: Vec<String> = lines.iter().map(|l| legend(ws, &l.key)).collect();
    let mut chart = Chart::create(kind, width, CHART_HEIGHT).with_title(title).with_y_unit(suffix.as_str());
    if bars {
        // bars have a place each: the folded steps, named by their clock
        let mut times: BTreeSet<Time> = BTreeSet::new();
        for line in &lines {
            times.extend(line.points.iter().map(|p| p.t));
        }
        let times: Vec<Time> = times.into_iter().collect();
        let categories: Vec<AzString> = times.iter().map(|t| s(&tick(*t, mon.range))).collect();
        chart = chart.with_categories(categories);
        for (line, name) in lines.iter().zip(&names) {
            let points: Vec<ChartPoint> = times
                .iter()
                .enumerate()
                .map(|(i, at)| ChartPoint::create(i as f64, line.points.iter().find(|p| p.t == *at).map_or(0.0, |p| p.v / divisor)))
                .collect();
            let hidden = mon.hidden.contains(&(panel.id.clone(), name.clone()));
            chart = chart.with_added_series(ChartSeries::create(name.as_str(), points).with_hidden(hidden));
        }
    } else {
        chart = chart.with_x_time(true);
        for (line, name) in lines.iter().zip(&names) {
            let points: Vec<ChartPoint> = line.points.iter().map(|p| ChartPoint::create(p.t as f64, p.v / divisor)).collect();
            let hidden = mon.hidden.contains(&(panel.id.clone(), name.clone()));
            chart = chart.with_added_series(ChartSeries::create(name.as_str(), points).with_hidden(hidden));
        }
        // the limits are lines across the plot
        for threshold in &panel.thresholds {
            let line = ChartSeries::guide(limit_name(threshold, unit).as_str(), threshold.value.get() / divisor).with_color(limit_colour(threshold.level));
            chart = chart.with_added_series(line);
        }
    }
    let hook = RefAny::new(PanelHook { app: app.clone(), panel: panel.id.clone(), names });
    chart = chart.with_on_select(hook.clone(), on_pick as ChartOnSelectCallbackType).with_on_legend(hook, on_legend as ChartOnSelectCallbackType);
    if let Some(picked) = mon.picked.as_ref().filter(|p| p.panel == panel.id) {
        chart = chart.with_selected(ChartSelection::create(picked.series, picked.index, picked.x, picked.y));
    }
    chart.dom()
}

/// The colour of a limit line: amber for a look, red for broken, on the light and on the dark surface.
fn limit_colour(level: Level) -> ChartColor {
    match level {
        Level::Ok => ChartColor::create(ColorU::rgb(46, 138, 72), ColorU::rgb(82, 190, 114)),
        Level::Warn => ChartColor::create(ColorU::rgb(184, 134, 0), ColorU::rgb(230, 176, 30)),
        Level::Fail => ChartColor::create(ColorU::rgb(190, 40, 40), ColorU::rgb(240, 96, 96)),
    }
}

/// The name of a limit line: the number. A limit only colours the chart; who is told of something is a rule of the alerts.
fn limit_name(threshold: &Threshold, unit: Unit) -> String {
    t_args(
        if threshold.below { "azworkspace-graphs-limit-below-name" } else { "azworkspace-graphs-limit-above-name" },
        &[("value", Arg::from(unit.format(threshold.value.get())))],
    )
}

// ---- gauges, numbers, strips ----

/// The newest point of a line.
fn newest(line: &Series) -> Option<(Time, f64)> {
    line.points.last().map(|p| (p.t, p.v))
}

/// The level a value has against the limits of a panel.
fn level_of(thresholds: &[Threshold], value: f64) -> Level {
    thresholds
        .iter()
        .filter(|t| if t.below { value < t.value.get() } else { value > t.value.get() })
        .map(|t| t.level)
        .max()
        .unwrap_or(Level::Ok)
}

/// A dial for the newest value of each line, with the limits as bands.
fn gauges(ws: &Ws, panel: &Panel, answer: &Answer) -> Dom {
    let unit = panel.unit();
    let below = panel.thresholds.iter().any(|t| t.below);
    let mut limits: Vec<(f64, Level)> = panel.thresholds.iter().map(|t| (t.value.get(), t.level)).collect();
    limits.sort_by(|a, b| a.0.total_cmp(&b.0));
    let top = answer.lines.iter().filter_map(newest).map(|(_, v)| v).fold(0.0, f64::max);
    let widest = limits.last().map_or(0.0, |l| l.0);
    let max = if unit == Unit::Percent { 100.0 } else { (widest * 1.5).max(top * 1.2).max(1.0) };
    let size = if ws.phone { 120.0 } else { 130.0 };
    let mut dials: Vec<Dom> = Vec::new();
    for line in answer.lines.iter().take(SERIES_MAX) {
        let Some((_, value)) = newest(line) else { continue };
        let mut dial = Gauge::create(value.clamp(0.0, max), 0.0, max)
            .with_size(size)
            .with_label(legend(ws, &line.key))
            .with_value_text(unit.format(value))
            .with_accessibility_name(format!("{}: {}", legend(ws, &line.key), unit.format(value)));
        for band in bands(&limits, below, max) {
            dial = dial.with_band(band);
        }
        dials.push(pieces::column("align-items: center; flex-shrink: 0;", vec![dial.dom()]));
    }
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-wrap: wrap; gap: 14px; justify-content: center;")
        .with_children(DomVec::from_vec(dials))
}

/// The bands of a dial: fine up to the first limit, then each limit's level. For limits that count
/// below the value (days left) the order is the other way round.
fn bands(limits: &[(f64, Level)], below: bool, max: f64) -> Vec<GaugeBand> {
    let kind = |level: Level| match level {
        Level::Ok => GaugeBandKind::Ok,
        Level::Warn => GaugeBandKind::Warn,
        Level::Fail => GaugeBandKind::Bad,
    };
    let mut out = Vec::new();
    if limits.is_empty() {
        return out;
    }
    if below {
        // the lowest limit is the worst: [0, low) in its level, [low, next) in the next one's, and
        // above the highest limit all is fine
        let mut from = 0.0;
        for (value, level) in limits {
            let to = value.min(max);
            out.push(GaugeBand::create(from, to, kind(*level)));
            from = to;
        }
        out.push(GaugeBand::create(from, max, GaugeBandKind::Ok));
    } else {
        out.push(GaugeBand::create(0.0, limits[0].0.min(max), GaugeBandKind::Ok));
        for (i, (value, level)) in limits.iter().enumerate() {
            let to = limits.get(i + 1).map_or(max, |next| next.0.min(max));
            out.push(GaugeBand::create(value.min(max), to, kind(*level)));
        }
    }
    out
}

/// The newest value of each line as a big number.
fn stats(ws: &Ws, panel: &Panel, answer: &Answer, now: Time) -> Dom {
    let unit = panel.unit();
    let mut tiles: Vec<Dom> = Vec::new();
    for line in answer.lines.iter().take(SERIES_MAX) {
        let Some((at, value)) = newest(line) else { continue };
        let ink = match level_of(&panel.thresholds, value) {
            Level::Ok => "",
            Level::Warn => "color: system:warning;",
            Level::Fail => "color: system:danger;",
        };
        let mut lines = vec![pieces::block(&format!("font-size: 28px; font-weight: bold; {ink}"), pieces::text(unit.format(value)))];
        // the name of the number, when the title of the card is not the same word
        let name = legend(ws, &line.key);
        if name != title_text(&panel.title) {
            lines.push(pieces::block("font-size: 12px; opacity: 0.8;", pieces::text(name)));
        }
        // the line at the top says how old the last look is; a number that is older than that one says so itself
        if ws.monitor.engine.looked_at.max(at) - at > STALE || (ws.monitor.engine.looked_at == 0 && now.saturating_sub(at) > STALE) {
            lines.push(muted(&measured(now.saturating_sub(at))));
        }
        tiles.push(pieces::column("gap: 2px; min-width: 90px; flex-shrink: 0;", lines));
    }
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-wrap: wrap; gap: 20px; padding: 4px 0px;")
        .with_children(DomVec::from_vec(tiles))
}

/// The colour of a cell of a status strip: green, amber, red, grey where nothing was measured.
fn cell_colour(value: Option<f64>) -> &'static str {
    match value {
        None => "#9a9a9a",
        Some(v) if v >= 1.5 => "#d03a3a",
        Some(v) if v >= 0.5 => "#d9a400",
        Some(_) => "#2e9e4f",
    }
}

/// A strip per line: one cell per step, the worst value of the step.
fn strips(ws: &Ws, answer: &Answer) -> Dom {
    let span = answer.to.saturating_sub(answer.from).max(1);
    let mut rows: Vec<Dom> = Vec::new();
    for line in answer.lines.iter().take(SERIES_MAX) {
        let mut cells: Vec<Option<f64>> = vec![None; CELLS];
        for point in &line.points {
            let at = usize::try_from(point.t.saturating_sub(answer.from) * CELLS as u64 / span).unwrap_or(0).min(CELLS - 1);
            cells[at] = Some(cells[at].map_or(point.v, |old| old.max(point.v)));
        }
        let worst = cells.iter().flatten().fold(None, |acc: Option<f64>, v| Some(acc.map_or(*v, |a| a.max(*v))));
        let level = match worst {
            None => None,
            Some(v) if v >= 1.5 => Some(Level::Fail),
            Some(v) if v >= 0.5 => Some(Level::Warn),
            Some(_) => Some(Level::Ok),
        };
        let name = legend(ws, &line.key);
        let said = match level {
            Some(level) => t(ws_look::level_words(level)),
            None => t("azworkspace-graphs-no-data"),
        };
        let strip: Vec<Dom> = cells
            .iter()
            .map(|cell| Dom::create_div().with_css(format!("flex: 1 1 0px; height: 16px; background: {}; margin-right: 1px;", cell_colour(*cell))))
            .collect();
        let bar = Dom::create_div()
            .with_css("display: flex; flex-direction: row; flex-grow: 1; min-width: 0px;")
            .with_children(DomVec::from_vec(strip))
            .with_accessibility_assign(azul::dom::AccessibilityInfo::named(s(&format!("{name}: {said}")), azul::dom::AccessibilityRole::Graphic));
        rows.push(pieces::flex_row(
            "gap: 10px; align-items: center;",
            vec![pieces::block("width: 34%; min-width: 0px; font-size: 12px;", pieces::text(name)), bar],
        ));
    }
    rows.push(pieces::flex_row(
        "justify-content: space-between; font-size: 11px; opacity: 0.7;",
        vec![pieces::text(when(answer.from)), pieces::text(when(answer.to))],
    ));
    pieces::column("gap: 6px;", rows)
}

// ---- the rules (shared with the Alerts page) ----

/// The name of a rule: its words for a shipped rule, the text the user gave for their own.
pub(crate) fn rule_name(rule: &Rule) -> String {
    match &rule.name {
        Some(name) => name.clone(),
        None => t(&format!("azworkspace-alert-{}-name", rule.id)),
    }
}

#[cfg(test)]
#[path = "ws_graphs_test.rs"]
mod ws_graphs_test;

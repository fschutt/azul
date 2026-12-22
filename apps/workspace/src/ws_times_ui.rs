//! Time: what the jobs of the runners cost, which got slower, and the time of each repository by the week.

use azul::{prelude::*, widgets::ChartKind};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    checks::Level,
    site_day::per_mille,
    site_numbers::tally::jobs::{Jobs, Name, Slower, Sum},
};

use crate::{
    screen::Facts,
    ws_actions::Act,
    ws_graphs::{course_chart, course_width, Course},
    ws_groups_ui::chip,
    ws_look::{self, card, dot, frame_page, heading, muted, plain},
    ws_numbers_ui::number_text,
    ws_site_ui::{share_text, tile},
    ws_times::{TimesAct, TimesUi, RANGES},
};

/// The rows of a list on the page; the file has all jobs.
const LISTED: usize = 10;
/// The repositories that have a line of their own.
const LINES: usize = 5;

fn act(a: TimesAct) -> Act {
    Act::Times(a)
}

/// `4.2 s`, `3 min 05 s`, `12 h 40 min`: the units are the same in every language.
pub(crate) fn long_text(ms: u64) -> String {
    let seconds = ms / 1_000;
    match seconds {
        0..=59 => format!("{seconds}.{} s", ms % 1_000 / 100),
        60..=3_599 => format!("{} min {:02} s", seconds / 60, seconds % 60),
        _ => format!("{} h {:02} min", seconds / 3_600, seconds % 3_600 / 60),
    }
}

fn hours(ms: u64) -> f64 {
    ms as f64 / 3_600_000.0
}

fn name_text(name: &Name) -> String {
    format!("{} \u{b7} {} \u{b7} {}", name.repository, name.file, name.job)
}

/// A row of a list: a name and a number, a line in small below them, and a bar.
struct Bar {
    name: String,
    value: String,
    note: String,
    /// The length of the bar, from 0 to 1.
    part: f64,
}

fn bars(id: &str, title: &str, rows: Vec<Bar>) -> Dom {
    let mut out = vec![heading(&t(title))];
    if rows.is_empty() {
        out.push(muted(&t("azworkspace-times-none")));
    }
    for row in rows {
        out.push(pieces::column(
            "gap: 3px; min-width: 0px;",
            vec![
                pieces::flex_row(
                    "gap: 12px; align-items: center; min-width: 0px;",
                    vec![
                        pieces::block("font-size: 13px; flex-grow: 1; min-width: 0px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;", pieces::text(row.name)),
                        pieces::block("font-size: 13px; flex-shrink: 0;", pieces::text(row.value)),
                    ],
                ),
                muted(&row.note),
                pieces::block(&format!("height: 3px; width: {:.0}%; border-radius: 2px; background: system:accent;", (row.part * 100.0).clamp(1.0, 100.0)), pieces::text("")),
            ],
        ));
    }
    pieces::column("min-width: 280px; flex-grow: 1; flex-basis: 0px;", vec![card(id, out)])
}

fn runs_text(sum: &Sum) -> String {
    let each = sum.mean_ms().map_or_else(|| "-".to_string(), long_text);
    let mut out = t_args("azworkspace-times-runs-each", &[("count", Arg::from(number_text(sum.runs))), ("time", Arg::from(each))]);
    if sum.failed > 0 {
        out.push_str("  \u{b7}  ");
        out.push_str(&t_args("azworkspace-times-failed-runs", &[("count", Arg::from(number_text(sum.failed)))]));
    }
    out
}

/// The rows that ran longest, each as a part of the first.
fn longest<'a>(rows: impl Iterator<Item = (String, &'a Sum)>) -> Vec<Bar> {
    let rows: Vec<(String, &Sum)> = rows.take(LISTED).collect();
    let most = rows.first().map_or(1, |(_, sum)| sum.run_ms.max(1));
    rows.into_iter().map(|(name, sum)| Bar { name, value: long_text(sum.run_ms), note: runs_text(sum), part: sum.run_ms as f64 / most as f64 }).collect()
}

fn slower_bar(one: &Slower) -> Bar {
    let more = one.now_ms.saturating_sub(one.before_ms).saturating_mul(100) / one.before_ms.max(1);
    let note = t_args("azworkspace-times-slower-was", &[("before", Arg::from(long_text(one.before_ms))), ("now", Arg::from(long_text(one.now_ms))), ("machine", Arg::from(one.machine.as_str()))]);
    Bar { name: name_text(&one.name), value: format!("+{more} %"), note, part: more as f64 / 100.0 }
}

/// The hours of the repositories in each week, one line for each: a week without a run is a week with no hours.
pub(crate) fn week_lines(jobs: &Jobs) -> Vec<(String, Vec<(u64, Option<f64>)>)> {
    let (Some(first), Some(last)) = (jobs.weeks.iter().map(|(week, ..)| *week).min(), jobs.weeks.iter().map(|(week, ..)| *week).max()) else { return Vec::new() };
    let line = |repository: &String| {
        let points = (first..=last).step_by(7 * 24).map(|week| {
            let sum = jobs.weeks.iter().find(|(at, name, _)| *at == week && name == repository).map_or(0, |(_, _, sum)| sum.run_ms);
            (u64::from(week) * 3_600, Some(hours(sum)))
        });
        (repository.clone(), points.collect())
    };
    jobs.repositories.iter().take(LINES).map(|(repository, _)| line(repository)).collect()
}

fn day_line(jobs: &Jobs) -> Vec<(u64, Option<f64>)> {
    (jobs.from..).step_by(24).zip(&jobs.days).map(|(day, sum)| (u64::from(day) * 3_600, Some(sum.map_or(0.0, |sum| hours(sum.run_ms))))).collect()
}

fn tiles(all: &Sum) -> Vec<Dom> {
    let maybe = |ms: Option<u64>| ms.map_or_else(|| "-".to_string(), long_text);
    let failed = t_args("azworkspace-times-failed-runs", &[("count", Arg::from(number_text(all.failed)))]);
    let mut out = vec![
        tile("workspace-times-time", "azworkspace-times-time", &long_text(all.run_ms), &all.cpu_ms.map_or_else(String::new, |cpu| t_args("azworkspace-times-cpu", &[("time", Arg::from(long_text(cpu)))]))),
        tile("workspace-times-runs", "azworkspace-times-runs", &number_text(all.runs), &failed),
        tile("workspace-times-wait", "azworkspace-times-wait", &maybe(all.wait_ms), ""),
    ];
    if all.cache_asks > 0 {
        out.push(tile("workspace-times-cache", "azworkspace-times-cache", &share_text(per_mille(all.cache_hits, all.cache_asks)), ""));
    }
    out
}

pub(crate) fn page(st: &TimesUi, f: &Facts<'_>, app: &RefAny, width: f32, file: Option<Dom>) -> Dom {
    let mut head: Vec<Dom> = RANGES
        .iter()
        .map(|days| {
            let text = if *days == 365 { t("azworkspace-numbers-year") } else { t_args("azworkspace-numbers-days", &[("days", Arg::from(*days))]) };
            chip(app, &text, &format!("workspace-times-range-{days}"), act(TimesAct::Range(*days)), st.days == *days)
        })
        .collect();
    head.push(ws_look::button(app, "azworkspace-site-look", "workspace-times-look", act(TimesAct::Look)));
    let shown = st.shown().filter(|jobs| jobs.all.runs > 0);
    if shown.is_some() {
        head.push(ws_look::button(app, "azworkspace-numbers-export", "workspace-times-export", act(TimesAct::Export)));
    }
    let mut out = vec![pieces::flex_row("gap: 8px; align-items: center; flex-wrap: wrap;", head)];
    if let Some(words) = &st.problem {
        out.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Fail), plain(&ws_look::say(words))]).with_id("workspace-times-problem"));
    }
    if f.backends.times.is_sample() {
        out.push(muted(&t("azworkspace-backend-sample")));
    }
    let Some(jobs) = shown else {
        out.push(muted(&t("azworkspace-times-none")).with_id("workspace-times-empty"));
        return frame_page("workspace-page-times", out);
    };
    let width = course_width(width, f.phone, 2);
    let chart = |id: &str, title: &str, kind: ChartKind, lines: Vec<(String, Vec<(u64, Option<f64>)>)>| course_chart(&Course { id, title: &t(title), unit: "h", width, kind, whole_days: true }, lines);
    let mut charts = vec![chart("workspace-times-chart-days", "azworkspace-times-by-day", ChartKind::Area, vec![(t("azworkspace-times-time"), day_line(jobs))])];
    let weeks = week_lines(jobs);
    if weeks.iter().any(|(_, points)| points.len() > 1) {
        charts.push(chart("workspace-times-chart-weeks", "azworkspace-times-by-week", ChartKind::Line, weeks));
    }
    let slower = jobs.slower.iter().take(LISTED).map(slower_bar).collect();
    out.push(pieces::flex_row("gap: 10px; flex-wrap: wrap; align-items: stretch; min-width: 0px;", tiles(&jobs.all)));
    out.push(pieces::flex_row("gap: 14px; flex-wrap: wrap; min-width: 0px;", charts).with_id("workspace-times-charts"));
    out.push(pieces::flex_row(
        "gap: 14px; flex-wrap: wrap; align-items: flex-start; min-width: 0px;",
        vec![
            bars("workspace-times-jobs", "azworkspace-times-most", longest(jobs.jobs.iter().map(|(name, sum)| (name_text(name), sum)))),
            bars("workspace-times-slower", "azworkspace-times-slower", slower),
            bars("workspace-times-machines", "azworkspace-times-machines", longest(jobs.machines.iter().map(|(name, sum)| (name.clone(), sum)))),
        ],
    ));
    out.extend(file);
    frame_page("workspace-page-times", out)
}

#[cfg(test)]
#[path = "ws_times_ui_test.rs"]
mod ws_times_ui_test;

//! Visitors and Load: how many people a site has, what they open and where they come from; and what that asks of the servers.
//!
//! A day nobody counted has no point in any graph, and the page says how many there are. Visitors are counted for a day: over several days the page shows the mean of the days, and
//! the sum under its own name, because who comes back the next day counts again.

use azul::{prelude::*, widgets::ChartKind};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    checks::Level,
    site_day::per_mille,
    site_numbers::{
        course, of, steps_with_a_server_missing,
        tally::{
            cell::Span,
            count::{self, crowds, names},
            View as Numbers,
        },
        visitors_a_day, Number, RANGES,
    },
};

use crate::{
    screen::Facts,
    ws_actions::Act,
    ws_graphs::{course_chart, course_width, Course, SERIES_MAX},
    ws_groups_ui::chip,
    ws_look::{self, card, dot, heading, muted, plain},
    ws_nav::View,
    ws_numbers::{File, NumbersAct, NumbersUi},
    ws_site::SiteAct,
    ws_site_ui::{share_text, tile, time_text},
};

/// The names of a list on the page; the file has all.
const LISTED: usize = 10;

fn act(a: NumbersAct) -> Act {
    Act::Site(SiteAct::Numbers(a))
}

/// `1 240`: groups of three, with a narrow space, in every language.
pub(crate) fn number_text(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            out.push('\u{202f}');
        }
        out.push(digit);
    }
    out
}

/// Whether each server has rows of its own: an answer that was too long comes without them.
fn can_apart(view: &Numbers) -> bool {
    view.each.len() > 1 && view.each.iter().all(|line| !line.rows.is_empty())
}

/// The chips of the times, the switch between one line and one for each server, and the files.
fn head(st: &NumbersUi, host: &str, visitors: bool, app: &RefAny) -> Dom {
    let mut row: Vec<Dom> = RANGES
        .iter()
        .map(|days| {
            let text = match days {
                1 => t("azworkspace-numbers-today"),
                365 => t("azworkspace-numbers-year"),
                days => t_args("azworkspace-numbers-days", &[("days", Arg::from(*days))]),
            };
            chip(app, &text, &format!("workspace-numbers-range-{days}"), act(NumbersAct::Range(*days)), st.days == *days)
        })
        .collect();
    if let Some(view) = st.shown(host) {
        if can_apart(view) {
            row.push(chip(app, &t("azworkspace-numbers-apart"), "workspace-numbers-apart", act(NumbersAct::Apart), st.apart));
        }
        row.push(ws_look::button(app, "azworkspace-numbers-export", "workspace-numbers-export", act(NumbersAct::Export(File::Rows))));
        if visitors {
            row.push(ws_look::button(app, "azworkspace-numbers-export-pages", "workspace-numbers-export-pages", act(NumbersAct::Export(File::Pages))));
        }
    }
    pieces::flex_row("gap: 8px; align-items: center; flex-wrap: wrap;", row).with_id("workspace-numbers-head")
}

/// The body of one of the two pages, under the chips of the sites.
pub(crate) fn part(st: &NumbersUi, host: &str, f: &Facts<'_>, app: &RefAny, view: View, width: f32) -> Vec<Dom> {
    let is_visitors = view == View::SiteVisitors;
    let mut out = vec![head(st, host, is_visitors, app)];
    if let Some(words) = st.problem.get(host) {
        out.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Fail), plain(&ws_look::say(words))]).with_id("workspace-numbers-problem"));
    }
    let found = st.shown(host);
    if let Some(numbers) = found.filter(|numbers| !numbers.missed.is_empty()) {
        out.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Fail), plain(&t_args("azworkspace-numbers-no-answer", &[("servers", Arg::from(numbers.missed.join(", ")))]))]).with_id("workspace-numbers-no-answer"));
    }
    let Some(numbers) = found.filter(|numbers| !numbers.each.is_empty()) else {
        out.push(muted(&t("azworkspace-site-no-numbers")).with_id("workspace-numbers-empty"));
        return out;
    };
    let missing = steps_with_a_server_missing(numbers);
    if missing > 0 {
        let key = if numbers.step == Span::Hour { "azworkspace-numbers-missing-hours" } else { "azworkspace-numbers-missing-days" };
        out.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&t_args(key, &[("count", Arg::from(missing))]))]).with_id("workspace-numbers-missing"));
    }
    let apart = st.apart && can_apart(numbers);
    if apart && numbers.each.len() > SERIES_MAX {
        out.push(muted(&t_args("azworkspace-graphs-more-series", &[("count", Arg::from(numbers.each.len() - SERIES_MAX))])));
    }
    out.extend(if is_visitors { visitors(numbers, apart, f, width) } else { load(numbers, apart, f, width) });
    out
}

/// The lines of a number: all servers together, or each one.
fn lines(numbers: &Numbers, number: Number, name: &str, apart: bool) -> Vec<(String, Vec<(u64, Option<f64>)>)> {
    if apart {
        numbers.each.iter().map(|line| (line.name.clone(), course(numbers, line, number))).collect()
    } else {
        vec![(t(name), course(numbers, &numbers.all, number))]
    }
}

struct Draw<'a> {
    numbers: &'a Numbers,
    width: f32,
    apart: bool,
}

impl Draw<'_> {
    fn chart(&self, id: &str, title: &str, unit: &str, kind: ChartKind, lines: Vec<(String, Vec<(u64, Option<f64>)>)>) -> Dom {
        course_chart(&Course { id, title: &t(title), unit, width: self.width, kind, whole_days: self.numbers.step == Span::Day }, lines)
    }

    fn one(&self, id: &str, title: &str, unit: &str, kind: ChartKind, number: Number) -> Dom {
        self.chart(id, title, unit, kind, lines(self.numbers, number, title, self.apart))
    }
}

/// A name and how often it came, with a bar in proportion to the first one.
fn listed(numbers: &Numbers, id: u8, title: &str, dom_id: &str) -> Dom {
    let mut rows = vec![heading(&t(title))];
    let found = numbers.names.get(&id);
    let most = found.and_then(|names| names.best.first()).map_or(1, |best| best.surely().max(1));
    let mut shown = 0u64;
    for best in found.into_iter().flat_map(|names| names.best.iter().take(LISTED)) {
        // The list of a day can count a rare name too often; this many came for sure.
        let count = best.surely();
        shown = shown.saturating_add(count);
        let part = (count as f64 * 100.0 / most as f64).clamp(1.0, 100.0);
        rows.push(pieces::column(
            "gap: 3px; min-width: 0px;",
            vec![
                pieces::flex_row(
                    "gap: 12px; align-items: center; min-width: 0px;",
                    vec![
                        pieces::block("font-size: 13px; flex-grow: 1; min-width: 0px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;", pieces::text(best.name.as_str())),
                        pieces::block("font-size: 13px; flex-shrink: 0;", pieces::text(number_text(count))),
                    ],
                ),
                pieces::block(&format!("height: 3px; width: {part:.0}%; border-radius: 2px; background: system:accent;"), pieces::text("")),
            ],
        ));
    }
    match found.map(|names| names.seen.saturating_sub(shown)) {
        None => rows.push(muted(&t("azworkspace-site-no-numbers"))),
        Some(0) => {}
        Some(others) => rows.push(muted(&t_args("azworkspace-numbers-others", &[("count", Arg::from(number_text(others)))]))),
    }
    pieces::column("min-width: 280px; flex-grow: 1; flex-basis: 0px;", vec![card(dom_id, rows)])
}

fn visitors(numbers: &Numbers, apart: bool, f: &Facts<'_>, width: f32) -> Vec<Dom> {
    let total = &numbers.all.total;
    let is_today = numbers.step == Span::Hour;
    let people = total.crowds.get(&crowds::PEOPLE).copied().unwrap_or(0);
    let a_day = visitors_a_day(numbers).map_or_else(|| "-".to_string(), number_text);
    let sum = if is_today { String::new() } else { t_args("azworkspace-numbers-sum-of-days", &[("count", Arg::from(number_text(people)))]) };
    let robots = total.crowds.get(&crowds::ROBOTS).map_or_else(|| "-".to_string(), |robots| number_text(*robots));
    let mut tiles = vec![
        tile("workspace-numbers-visitors", if is_today { "azworkspace-numbers-visitors-today" } else { "azworkspace-numbers-visitors-a-day" }, &a_day, &sum),
        tile("workspace-numbers-pages", "azworkspace-numbers-pages", &number_text(total.get(count::PAGES)), ""),
        tile("workspace-numbers-robots", "azworkspace-numbers-robots", &number_text(total.get(count::ROBOT_REQUESTS)), &t_args("azworkspace-numbers-robots-count", &[("count", Arg::from(robots))])),
    ];
    if total.get(count::SIGN_INS) > 0 {
        tiles.push(tile("workspace-numbers-sign-ins", "azworkspace-numbers-sign-ins", &number_text(total.get(count::SIGN_INS)), ""));
    }
    let draw = Draw { numbers, width: course_width(width, f.phone, if is_today { 1 } else { 2 }), apart };
    let mut charts = Vec::new();
    // The sketch of the visitors is one for a day: by the hour there are pages only.
    if !is_today {
        charts.push(draw.one("workspace-numbers-chart-visitors", "azworkspace-numbers-visitors-a-day", "", ChartKind::Area, Number::Visitors));
    }
    charts.push(draw.one("workspace-numbers-chart-pages", "azworkspace-numbers-pages", "", ChartKind::Area, Number::Pages));
    vec![
        pieces::flex_row("gap: 10px; flex-wrap: wrap; align-items: stretch; min-width: 0px;", tiles),
        pieces::flex_row("gap: 14px; flex-wrap: wrap; min-width: 0px;", charts).with_id("workspace-numbers-charts"),
        pieces::flex_row(
            "gap: 14px; flex-wrap: wrap; align-items: flex-start; min-width: 0px;",
            vec![listed(numbers, names::PATHS, "azworkspace-numbers-top-pages", "workspace-numbers-top-pages"), listed(numbers, names::REFERRERS, "azworkspace-numbers-top-sites", "workspace-numbers-top-sites")],
        ),
    ]
}

fn load(numbers: &Numbers, apart: bool, f: &Facts<'_>, width: f32) -> Vec<Dom> {
    let total = &numbers.all.total;
    let requests = total.get(count::REQUESTS);
    let time = |number: Number| of(total, number).map_or_else(|| "-".to_string(), |ms| time_text((ms * 1_000.0) as u64));
    let made: u64 = [count::FROM_MEMORY, count::RENDERED, count::IN_BROWSER].iter().map(|id| total.get(*id)).sum();
    let share = |part: u64, whole: u64| if whole == 0 { "-".to_string() } else { share_text(per_mille(part, whole)) };
    let mut tiles = vec![
        tile("workspace-numbers-requests", "azworkspace-numbers-requests", &number_text(requests), &size_text(total.get(count::BYTES))),
        tile("workspace-numbers-errors", "azworkspace-site-errors", &share(total.get(count::ERRORS), requests), &number_text(total.get(count::ERRORS))),
        tile("workspace-numbers-speed", "azworkspace-site-speed", &time(Number::Half), &t_args("azworkspace-site-p95", &[("time", Arg::from(time(Number::Most)))])),
        tile("workspace-numbers-memory", "azworkspace-numbers-from-memory", &share(total.get(count::FROM_MEMORY), made), ""),
    ];
    if total.get(count::MOST_SOCKETS) > 0 {
        tiles.push(tile("workspace-numbers-sockets", "azworkspace-numbers-sockets", &number_text(total.get(count::MOST_SOCKETS)), ""));
    }
    let draw = Draw { numbers, width: course_width(width, f.phone, 2), apart };
    let mut charts = vec![
        draw.one("workspace-numbers-chart-requests", "azworkspace-numbers-requests", "", ChartKind::Area, Number::Requests),
        draw.one("workspace-numbers-chart-errors", "azworkspace-site-errors", "%", ChartKind::Line, Number::ErrorShare),
    ];
    if apart {
        charts.push(draw.one("workspace-numbers-chart-speed", "azworkspace-numbers-speed-most", "ms", ChartKind::Line, Number::Most));
        charts.push(draw.one("workspace-numbers-chart-made", "azworkspace-numbers-rendered", "", ChartKind::Line, Number::Rendered));
    } else {
        let of_all = |number: Number, name: &str| (t(name), course(numbers, &numbers.all, number));
        charts.push(draw.chart("workspace-numbers-chart-speed", "azworkspace-site-speed", "ms", ChartKind::Line, vec![of_all(Number::Half, "azworkspace-site-half"), of_all(Number::Most, "azworkspace-site-most")]));
        let mut from = vec![of_all(Number::FromMemory, "azworkspace-numbers-from-memory"), of_all(Number::Rendered, "azworkspace-numbers-rendered")];
        if total.get(count::IN_BROWSER) > 0 {
            from.push(of_all(Number::InBrowser, "azworkspace-numbers-in-browser"));
        }
        charts.push(draw.chart("workspace-numbers-chart-made", "azworkspace-numbers-made", "", ChartKind::Line, from));
    }
    for (number, id, title) in [(Number::SqlMost, "workspace-numbers-chart-sql", "azworkspace-numbers-sql"), (Number::FunctionMost, "workspace-numbers-chart-functions", "azworkspace-numbers-functions")] {
        if of(total, number).is_some() {
            charts.push(draw.one(id, title, "ms", ChartKind::Line, number));
        }
    }
    vec![pieces::flex_row("gap: 10px; flex-wrap: wrap; align-items: stretch; min-width: 0px;", tiles), pieces::flex_row("gap: 14px; flex-wrap: wrap; min-width: 0px;", charts).with_id("workspace-numbers-charts")]
}

/// `3.4 GB`; the servers count whole megabytes, so a quiet site has less than one.
fn size_text(bytes: u64) -> String {
    let steps = [(1u64 << 40, "TB"), (1 << 30, "GB"), (1 << 20, "MB")];
    let found = steps.iter().find(|(step, _)| bytes >= *step);
    found.map_or_else(|| "< 1 MB".to_string(), |(step, name)| format!("{:.1} {name}", bytes as f64 / *step as f64))
}

#[cfg(test)]
#[path = "ws_numbers_ui_test.rs"]
mod ws_numbers_ui_test;

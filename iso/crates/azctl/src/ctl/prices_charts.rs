//! The Prices page's charts and the offline comparison report, as plain SVG and HTML strings.
//!
//! One generator serves both: AzCtl draws each chart's SVG as an image (light or dark, as its
//! mode is), and `azctl prices report` writes them inline into one HTML page with both variants,
//! switched by `prefers-color-scheme`. No script, no font, no link: the page opens offline.
//!
//! Colors follow the entity, never its rank: our computed ladder is always slot 1, each known
//! provider has its own slot, the signed ladder and two drafts the last ones. The palette is the
//! validated reference palette (light and dark steps of the same eight hues); three light slots
//! sit under 3:1 on the surface, so every series also has a direct label, a marker shape and a
//! row in the tables. Fill levels are one blue ramp, light to dark. The loss region of the
//! margin charts is a pale wash of the critical status color with its own label.

use std::fmt::Write as _;

use azlin_proto::ladder::{self, Competitors, Period, Price};
use azlin_proto::prices::Ladder;
use serde::{Deserialize, Serialize};

use super::prices::{money, ComputeDoc, TierMargins};

/// One chart: an id the page and the scripts name it by, its title, and its SVG for the light and
/// the dark mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chart {
    pub id: String,
    pub title: String,
    pub svg: String,
    pub svg_dark: String,
}

/// The colors of one mode.
struct Theme {
    surface: &'static str,
    ink: &'static str,
    ink2: &'static str,
    muted: &'static str,
    grid: &'static str,
    axis: &'static str,
    series: [&'static str; 8],
    /// The fill levels, lowest first.
    ramp: [&'static str; 4],
    loss: &'static str,
}

const LIGHT: Theme = Theme {
    surface: "#fcfcfb",
    ink: "#0b0b0b",
    ink2: "#52514e",
    muted: "#898781",
    grid: "#e1e0d9",
    axis: "#c3c2b7",
    series: [
        "#2a78d6", "#eb6834", "#1baf7a", "#eda100", "#e87ba4", "#008300", "#4a3aa7", "#e34948",
    ],
    ramp: ["#86b6ef", "#3987e5", "#256abf", "#184f95"],
    loss: "#d03b3b",
};

const DARK: Theme = Theme {
    surface: "#1a1a19",
    ink: "#ffffff",
    ink2: "#c3c2b7",
    muted: "#898781",
    grid: "#2c2c2a",
    axis: "#383835",
    series: [
        "#3987e5", "#d95926", "#199e70", "#c98500", "#d55181", "#008300", "#9085e9", "#e66767",
    ],
    ramp: ["#184f95", "#256abf", "#3987e5", "#6da7ec"],
    loss: "#d03b3b",
};

/// The slot of each known provider; our ladders take slot 0 (computed), 5 (signed), 6 and 7
/// (drafts). Another provider is drawn in the muted ink as "other".
fn provider_slot(name: &str) -> Option<usize> {
    match name {
        "iCloud+" => Some(1),
        "Google One" => Some(2),
        "Proton Drive" => Some(3),
        "pCloud" => Some(4),
        _ => None,
    }
}

/// How a series is drawn.
#[derive(Clone, Copy, PartialEq)]
enum Draw {
    /// A competitor: the price a buyer of each size pays (a step), markers at its plans.
    Step,
    /// The computed ladder: a line over the grid, markers at the tiers.
    Line,
    /// A fixed ladder: markers only.
    Points,
}

#[derive(Clone, Copy)]
enum Shape {
    Circle,
    Diamond,
    Square,
    Triangle,
}

struct Series {
    name: String,
    /// The palette slot; none: the muted ink.
    slot: Option<usize>,
    draw: Draw,
    shape: Shape,
    /// The line's points (the grid for the computed ladder, the plans for a step).
    line: Vec<(f64, f64)>,
    /// The marked points.
    marks: Vec<(f64, f64, String)>,
}

const W: f64 = 760.0;
const H: f64 = 380.0;
const LEFT: f64 = 64.0;
const RIGHT: f64 = 150.0;
/// Room for the title and two rows of legend.
const TOP: f64 = 64.0;
const BOTTOM: f64 = 48.0;

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A round step for an axis from 0 (or below) to `max`: 1, 2 or 5 times a power of ten, about
/// five ticks.
fn nice_step(range: f64) -> f64 {
    if !(range.is_finite()) || range <= 0.0 {
        return 1.0;
    }
    let raw = range / 5.0;
    let pow = 10f64.powf(raw.log10().floor());
    let f = raw / pow;
    let m = if f <= 1.0 {
        1.0
    } else if f <= 2.0 {
        2.0
    } else if f <= 5.0 {
        5.0
    } else {
        10.0
    };
    m * pow
}

/// The x axis: a log scale of GB, or evenly spaced categories.
enum XScale {
    Log { min: f64, max: f64 },
    Categories(Vec<String>),
}

impl XScale {
    fn x(&self, v: f64) -> f64 {
        let width = W - LEFT - RIGHT;
        match self {
            XScale::Log { min, max } => {
                let (a, b) = (min.max(1.0).ln(), max.max(2.0).ln());
                let t = if b > a {
                    (v.max(1.0).ln() - a) / (b - a)
                } else {
                    0.0
                };
                LEFT + t.clamp(0.0, 1.0) * width
            }
            XScale::Categories(c) => {
                let n = c.len().max(1) as f64;
                LEFT + (v + 0.5) / n * width
            }
        }
    }
}

struct YScale {
    min: f64,
    max: f64,
    /// A log scale (prices from 0.99 to 189: a linear one would flatten every small tier).
    log: bool,
}

impl YScale {
    fn y(&self, v: f64) -> f64 {
        let h = H - TOP - BOTTOM;
        let (v, lo, hi) = if self.log {
            (
                v.max(1e-9).ln(),
                self.min.max(1e-9).ln(),
                self.max.max(1e-9).ln(),
            )
        } else {
            (v, self.min, self.max)
        };
        let t = if hi > lo { (v - lo) / (hi - lo) } else { 0.0 };
        H - BOTTOM - t.clamp(0.0, 1.0) * h
    }
}

fn size_label(gb: f64) -> String {
    ladder::size_id(gb.round().clamp(1.0, 4.0e9) as u32)
        .replace("GB", " GB")
        .replace("TB", " TB")
}

fn marker(out: &mut String, shape: Shape, x: f64, y: f64, fill: &str, ring: &str, tip: &str) {
    let r = 4.5;
    let body = match shape {
        Shape::Circle => format!(r#"<circle cx="{x:.1}" cy="{y:.1}" r="{r}""#),
        Shape::Square => format!(
            r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="1""#,
            x - r,
            y - r,
            2.0 * r,
            2.0 * r
        ),
        Shape::Diamond => format!(
            r#"<path d="M{:.1} {:.1} L{:.1} {:.1} L{:.1} {:.1} L{:.1} {:.1} Z""#,
            x,
            y - r - 1.0,
            x + r + 1.0,
            y,
            x,
            y + r + 1.0,
            x - r - 1.0,
            y
        ),
        Shape::Triangle => format!(
            r#"<path d="M{:.1} {:.1} L{:.1} {:.1} L{:.1} {:.1} Z""#,
            x,
            y - r - 1.0,
            x + r + 1.0,
            y + r,
            x - r - 1.0,
            y + r
        ),
    };
    let _ = write!(
        out,
        r#"{body} fill="{fill}" stroke="{ring}" stroke-width="2"><title>{}</title></{}>"#,
        esc(tip),
        match shape {
            Shape::Circle => "circle",
            Shape::Square => "rect",
            Shape::Diamond | Shape::Triangle => "path",
        }
    );
}

/// The frame every chart shares: the surface, the title, the gridlines and their labels, the
/// axis labels.
fn frame(
    out: &mut String,
    t: &Theme,
    title: &str,
    x: &XScale,
    y: &YScale,
    y_ticks: &[(f64, String)],
    x_label: &str,
    y_label: &str,
) {
    let _ = write!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}" width="{W}" height="{H}" font-family="system-ui, -apple-system, Segoe UI, sans-serif" role="img" aria-label="{}">"#,
        esc(title)
    );
    let _ = write!(
        out,
        r#"<rect width="{W}" height="{H}" fill="{}"/><text x="{LEFT}" y="22" font-size="14" font-weight="600" fill="{}">{}</text>"#,
        t.surface,
        t.ink,
        esc(title)
    );
    for (v, label) in y_ticks {
        let py = y.y(*v);
        let _ = write!(
            out,
            r#"<line x1="{LEFT}" x2="{:.1}" y1="{py:.1}" y2="{py:.1}" stroke="{}" stroke-width="1"/><text x="{:.1}" y="{:.1}" font-size="11" text-anchor="end" fill="{}">{}</text>"#,
            W - RIGHT,
            if *v == 0.0 { t.axis } else { t.grid },
            LEFT - 6.0,
            py + 4.0,
            t.muted,
            esc(label)
        );
    }
    let ticks: Vec<(f64, String)> = match x {
        XScale::Log { min, max } => [
            50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10_000.0, 20_000.0, 50_000.0,
        ]
        .iter()
        .filter(|g| **g >= *min && **g <= *max)
        .map(|g| (*g, size_label(*g)))
        .collect(),
        XScale::Categories(c) => c
            .iter()
            .enumerate()
            .map(|(i, l)| (i as f64, l.clone()))
            .collect(),
    };
    let base = H - BOTTOM;
    let _ = write!(
        out,
        r#"<line x1="{LEFT}" x2="{:.1}" y1="{base:.1}" y2="{base:.1}" stroke="{}" stroke-width="1"/>"#,
        W - RIGHT,
        t.axis
    );
    for (v, label) in ticks {
        let px = x.x(v);
        let _ = write!(
            out,
            r#"<text x="{px:.1}" y="{:.1}" font-size="11" text-anchor="middle" fill="{}">{}</text>"#,
            base + 16.0,
            t.muted,
            esc(&label)
        );
    }
    let _ = write!(
        out,
        r#"<text x="{:.1}" y="{:.1}" font-size="11" text-anchor="middle" fill="{}">{}</text><text transform="translate(14 {:.1}) rotate(-90)" font-size="11" text-anchor="middle" fill="{}">{}</text>"#,
        LEFT + (W - LEFT - RIGHT) / 2.0,
        H - 10.0,
        t.ink2,
        esc(x_label),
        TOP + (H - TOP - BOTTOM) / 2.0,
        t.ink2,
        esc(y_label)
    );
}

fn y_axis(min: f64, max: f64, fmt: &dyn Fn(f64) -> String) -> (YScale, Vec<(f64, String)>) {
    let lo = min.min(0.0);
    let hi = max.max(lo + 1.0);
    let step = nice_step(hi - lo);
    let lo = (lo / step).floor() * step;
    let hi = (hi / step).ceil() * step;
    let mut ticks = Vec::new();
    let mut v = lo;
    let mut guard = 0;
    while v <= hi + step / 2.0 && guard < 40 {
        ticks.push((v, fmt(v)));
        v += step;
        guard += 1;
    }
    (
        YScale {
            min: lo,
            max: hi,
            log: false,
        },
        ticks,
    )
}

/// A log axis over positive values: the 1-2-5 steps that fall between `min` and `max`.
fn y_log_axis(min: f64, max: f64, fmt: &dyn Fn(f64) -> String) -> (YScale, Vec<(f64, String)>) {
    let lo = 10f64.powf(min.max(1e-6).log10().floor());
    let hi = 10f64.powf(max.max(lo * 10.0).log10().ceil());
    let mut ticks = Vec::new();
    let mut decade = lo;
    while decade < hi * 1.5 && ticks.len() < 40 {
        for m in [1.0, 2.0, 5.0] {
            let v = decade * m;
            if v >= min * 0.999 && v <= max * 1.001 {
                ticks.push((v, fmt(v)));
            }
        }
        decade *= 10.0;
    }
    let (min, max) = (
        ticks.first().map_or(lo, |t| t.0.min(min)),
        ticks.last().map_or(hi, |t| t.0.max(max)),
    );
    (
        YScale {
            min,
            max,
            log: true,
        },
        ticks,
    )
}

/// The legend under the title: a key per series, in its color and shape, the name in ink; a
/// second row when the first is full.
fn legend(out: &mut String, t: &Theme, series: &[(String, Option<usize>, Shape)]) {
    let (mut x, mut y) = (LEFT, 34.0);
    for (name, slot, shape) in series {
        let width = 22.0 + 6.5 * name.len() as f64;
        if x + width > W - 8.0 && x > LEFT {
            x = LEFT;
            y += 16.0;
        }
        let color = slot
            .and_then(|s| t.series.get(s).copied())
            .unwrap_or(t.muted);
        marker(out, *shape, x + 5.0, y, color, t.surface, name);
        let _ = write!(
            out,
            r#"<text x="{:.1}" y="{:.1}" font-size="11" fill="{}">{}</text>"#,
            x + 14.0,
            y + 4.0,
            t.ink2,
            esc(name)
        );
        x += width;
    }
}

/// Whether a direct label at (x, y) would sit on one already placed; the legend carries a
/// series whose label is left out.
fn collides(placed: &[(f64, f64, f64)], x: f64, y: f64, w: f64) -> bool {
    placed
        .iter()
        .any(|(px, py, pw)| (y - py).abs() < 13.0 && x < px + pw && px < &(x + w))
}

fn line_chart(
    t: &Theme,
    title: &str,
    x: &XScale,
    y_label: &str,
    series: &[Series],
    fmt: &dyn Fn(f64) -> String,
    log_y: bool,
) -> String {
    let values = || {
        series.iter().flat_map(|s| {
            s.line
                .iter()
                .map(|p| p.1)
                .chain(s.marks.iter().map(|m| m.1))
        })
    };
    let max = values().fold(0.0f64, f64::max);
    let min = values().filter(|v| *v > 0.0).fold(f64::MAX, f64::min);
    let (y, ticks) = if log_y && min < f64::MAX {
        y_log_axis(min * 0.9, max * 1.1, fmt)
    } else {
        y_axis(0.0, max * 1.08, fmt)
    };
    let mut out = String::new();
    frame(
        &mut out,
        t,
        title,
        x,
        &y,
        &ticks,
        "storage, log scale",
        y_label,
    );
    let keys: Vec<(String, Option<usize>, Shape)> = series
        .iter()
        .map(|s| (s.name.clone(), s.slot, s.shape))
        .collect();
    legend(&mut out, t, &keys);
    for s in series {
        let color = s
            .slot
            .and_then(|i| t.series.get(i).copied())
            .unwrap_or(t.muted);
        let pts: Vec<(f64, f64)> = s.line.iter().map(|(a, b)| (x.x(*a), y.y(*b))).collect();
        let d = match s.draw {
            Draw::Points => String::new(),
            Draw::Line => {
                let mut d = String::new();
                for (i, (a, b)) in pts.iter().enumerate() {
                    let _ = write!(d, "{}{a:.1} {b:.1} ", if i == 0 { "M" } else { "L" });
                }
                d
            }
            Draw::Step => {
                // a buyer of a size just above one plan pays the next plan's price
                let mut d = String::new();
                if let Some((x0, y0)) = pts.first() {
                    let _ = write!(d, "M{:.1} {y0:.1} L{x0:.1} {y0:.1} ", LEFT);
                }
                for w in pts.windows(2) {
                    if let [(xa, _), (xb, yb)] = w {
                        let _ = write!(d, "L{xa:.1} {yb:.1} L{xb:.1} {yb:.1} ");
                    }
                }
                d
            }
        };
        if !d.is_empty() {
            let _ = write!(
                out,
                r#"<path d="{}" fill="none" stroke="{color}" stroke-width="2" stroke-linejoin="round" stroke-linecap="round"/>"#,
                d.trim_end()
            );
        }
        for (mx, my, tip) in &s.marks {
            marker(&mut out, s.shape, x.x(*mx), y.y(*my), color, t.surface, tip);
        }
    }
    // the names at each series' last mark, in ink with a halo of the surface, over the lines: to
    // the right of the mark, else to its left; one that would sit on another label or on a mark
    // is left to the legend
    let marks: Vec<(f64, f64)> = series
        .iter()
        .flat_map(|s| s.marks.iter().map(|(a, b, _)| (x.x(*a), y.y(*b))))
        .collect();
    let mut placed: Vec<(f64, f64, f64)> = Vec::new();
    for s in series {
        let Some((mx, my, _)) = s.marks.last() else {
            continue;
        };
        let (px, py) = (x.x(*mx), y.y(*my));
        let lw = 6.5 * s.name.len() as f64;
        let on_mark = |lx: f64| {
            marks.iter().any(|(ax, ay)| {
                (ax - px).abs() > 0.5
                    && (ay - (py - 4.0)).abs() < 9.0
                    && *ax > lx - 6.0
                    && *ax < lx + lw + 6.0
            })
        };
        let ly = py + 4.0;
        let right = px + 8.0;
        let left = px - 8.0 - lw;
        let spot = [right, left].into_iter().find(|lx| {
            *lx >= LEFT && *lx + lw <= W - 2.0 && !collides(&placed, *lx, ly, lw) && !on_mark(*lx)
        });
        let Some(lx) = spot else {
            continue;
        };
        placed.push((lx, ly, lw));
        let _ = write!(
            out,
            r#"<text x="{lx:.1}" y="{ly:.1}" font-size="11" fill="{}" stroke="{}" stroke-width="3" paint-order="stroke">{}</text>"#,
            t.ink,
            t.surface,
            esc(&s.name)
        );
    }
    out.push_str("</svg>");
    out
}

/// The cents a size costs for `period`, per month (a year divided by 12 when `per_month`).
fn per(cents: i64, period: Period, per_month: bool) -> f64 {
    match (period, per_month) {
        (Period::Year, true) => cents as f64 / 12.0,
        _ => cents as f64,
    }
}

/// The series of the price charts: the competitors, the computed curve with its tiers, the
/// signed ladder and up to two drafts. `value` turns (size GB, cents) into the plotted number.
fn price_series(
    c: &Competitors,
    rows: &[Price],
    tiers: &[Price],
    drafts: &[(String, Ladder)],
    active: Option<&Ladder>,
    period: Period,
    value: &dyn Fn(u32, f64) -> f64,
    unit: &dyn Fn(f64) -> String,
    steps: bool,
) -> Vec<Series> {
    let pick = |r: &Price| match period {
        Period::Month => r.month_cents,
        Period::Year => r.year_cents,
    };
    let mut out = vec![Series {
        name: "Azlin, computed".into(),
        slot: Some(0),
        draw: Draw::Line,
        shape: Shape::Diamond,
        line: rows
            .iter()
            .map(|r| (f64::from(r.size_gb), value(r.size_gb, pick(r) as f64)))
            .collect(),
        marks: tiers
            .iter()
            .map(|r| {
                let v = value(r.size_gb, pick(r) as f64);
                (
                    f64::from(r.size_gb),
                    v,
                    format!("Azlin {}: {}", ladder::size_id(r.size_gb), unit(v)),
                )
            })
            .collect(),
    }];
    let mut other: Vec<(f64, f64, String)> = Vec::new();
    for provider in c.providers() {
        let mut plans: Vec<(u32, i64, String)> = c
            .plans
            .iter()
            .filter(|p| p.provider == provider)
            .filter_map(|p| Some((p.size_gb, p.price(period)?, p.plan.clone())))
            .collect();
        plans.sort();
        if plans.is_empty() {
            continue;
        }
        let points: Vec<(f64, f64, String)> = plans
            .iter()
            .map(|(gb, cents, plan)| {
                let v = value(*gb, *cents as f64);
                (f64::from(*gb), v, format!("{plan}: {}", unit(v)))
            })
            .collect();
        match provider_slot(&provider) {
            Some(slot) => out.push(Series {
                name: provider.clone(),
                slot: Some(slot),
                // the price a buyer of each size pays is a step; a price per TB joins the plans
                draw: if steps { Draw::Step } else { Draw::Line },
                shape: Shape::Circle,
                line: points.iter().map(|(a, b, _)| (*a, *b)).collect(),
                marks: points,
            }),
            None => other.extend(points),
        }
    }
    if !other.is_empty() {
        out.push(Series {
            name: "other providers".into(),
            slot: None,
            draw: Draw::Points,
            shape: Shape::Circle,
            line: Vec::new(),
            marks: other,
        });
    }
    let ladder_series = |name: String, l: &Ladder, slot: usize, shape: Shape| -> Series {
        let marks = l
            .tiers
            .iter()
            .filter_map(|t| {
                let p = t.price(&l.currency)?;
                let cents = match period {
                    Period::Month if t.yearly_only => return None,
                    Period::Month => p.month_cents,
                    Period::Year => p.year_cents,
                };
                let gb = u32::try_from(t.size_gb()).ok()?;
                let v = value(gb, cents as f64);
                Some((f64::from(gb), v, format!("{name} {}: {}", t.id, unit(v))))
            })
            .collect();
        Series {
            name,
            slot: Some(slot),
            draw: Draw::Points,
            shape,
            line: Vec::new(),
            marks,
        }
    };
    if let Some(a) = active {
        out.push(ladder_series(
            format!("Azlin, signed v{}", a.version),
            a,
            5,
            Shape::Square,
        ));
    }
    for (i, (name, l)) in drafts.iter().take(2).enumerate() {
        out.push(ladder_series(
            format!("draft {name}"),
            l,
            6 + i,
            Shape::Triangle,
        ));
    }
    out
}

fn price_charts(
    doc: &ComputeDoc,
    drafts: &[(String, Ladder)],
    active: Option<&Ladder>,
) -> Vec<Chart> {
    let max_gb = f64::from(doc.params.max_gb.max(100));
    let x = XScale::Log {
        min: 50.0,
        max: max_gb,
    };
    let mut out = Vec::new();
    for (period, id, what) in [
        (Period::Month, "price-month", "a month, paid monthly"),
        (Period::Year, "price-year", "a year, paid yearly"),
    ] {
        let euros = |v: f64| {
            if v >= 1000.0 {
                format!("{:.0}", v / 100.0)
            } else {
                format!("{:.2}", v / 100.0)
            }
        };
        let s = price_series(
            &doc.competitors,
            &doc.rows,
            &doc.tiers,
            drafts,
            active,
            period,
            &|_, cents| per(cents as i64, period, false),
            &|v| money(v.round() as i64),
            true,
        );
        let title = format!("Price against size: EUR {what} (both axes log)");
        out.push(Chart {
            id: id.to_string(),
            svg: line_chart(&LIGHT, &title, &x, "EUR, log scale", &s, &euros, true),
            svg_dark: line_chart(&DARK, &title, &x, "EUR, log scale", &s, &euros, true),
            title,
        });
    }
    for (period, id, what) in [
        (Period::Month, "per-tb-month", "paid monthly"),
        (Period::Year, "per-tb-year", "paid yearly"),
    ] {
        let value = move |gb: u32, cents: f64| {
            let tb = f64::from(gb.max(1)) / 1000.0;
            per(cents as i64, period, true) / tb
        };
        let s = price_series(
            &doc.competitors,
            &doc.rows,
            &doc.tiers,
            drafts,
            active,
            period,
            &value,
            &|v| format!("{} per TB-month", money(v.round() as i64)),
            false,
        );
        let title = format!("Price per TB-month against size, {what}");
        let euros = |v: f64| format!("{:.0}", v / 100.0);
        out.push(Chart {
            id: id.to_string(),
            svg: line_chart(&LIGHT, &title, &x, "EUR per TB-month", &s, &euros, false),
            svg_dark: line_chart(&DARK, &title, &x, "EUR per TB-month", &s, &euros, false),
            title,
        });
    }
    out
}

/// The margin of every tier at the four fills on one stage, paid monthly (the yearly ones are
/// in the table), with the loss region below zero.
fn margin_chart(t: &Theme, title: &str, margins: &[TierMargins], stage: &str) -> String {
    let cats: Vec<String> = margins.iter().map(|m| m.tier.clone()).collect();
    let x = XScale::Categories(cats);
    // (fill, [(tier index, percent)])
    let mut lines: Vec<(u32, Vec<(f64, f64, String)>)> = Vec::new();
    for (fi, fill) in super::prices::FILLS.iter().enumerate() {
        let mut pts = Vec::new();
        for (i, m) in margins.iter().enumerate() {
            let Some(s) = m.stages.iter().find(|s| s.stage == stage) else {
                continue;
            };
            let Some(f) = s.fills.get(fi) else { continue };
            let margin = f.month.unwrap_or(f.year);
            let pct = margin.permille as f64 / 10.0;
            pts.push((
                i as f64,
                pct,
                format!(
                    "{} at {} % fill: {} a month ({:.0} %)",
                    m.tier,
                    fill / 10,
                    money(margin.cents_month),
                    pct
                ),
            ));
        }
        lines.push((*fill, pts));
    }
    let all = lines.iter().flat_map(|(_, p)| p.iter().map(|q| q.1));
    let (lo, hi) = all.fold((0.0f64, 0.0f64), |(a, b), v| (a.min(v), b.max(v)));
    let pct = |v: f64| format!("{v:.0} %");
    let (y, ticks) = y_axis(lo.min(-50.0), hi.max(50.0), &pct);
    let mut out = String::new();
    frame(
        &mut out,
        t,
        title,
        &x,
        &y,
        &ticks,
        "tier",
        "margin, % of the net price",
    );
    // the loss region: below zero, a pale wash with its label
    let zero = y.y(0.0);
    let bottom = H - BOTTOM;
    if bottom > zero {
        let _ = write!(
            out,
            r#"<rect x="{LEFT}" y="{zero:.1}" width="{:.1}" height="{:.1}" fill="{}" fill-opacity="0.08"/><text x="{:.1}" y="{:.1}" font-size="11" text-anchor="end" fill="{}">loss</text>"#,
            W - LEFT - RIGHT,
            bottom - zero,
            t.loss,
            W - RIGHT - 6.0,
            bottom - 6.0,
            t.ink2
        );
    }
    // the legend: one key per fill, darker for a fuller quota
    let mut lx = LEFT;
    for (i, (fill, _)) in lines.iter().enumerate() {
        let color = t.ramp.get(i).copied().unwrap_or(t.muted);
        marker(
            &mut out,
            Shape::Circle,
            lx + 5.0,
            34.0,
            color,
            t.surface,
            "",
        );
        let _ = write!(
            out,
            r#"<text x="{:.1}" y="38" font-size="11" fill="{}">{} % fill</text>"#,
            lx + 14.0,
            t.ink2,
            fill / 10
        );
        lx += 80.0;
    }
    for (i, (fill, pts)) in lines.iter().enumerate() {
        let color = t.ramp.get(i).copied().unwrap_or(t.muted);
        let mut d = String::new();
        for (j, (a, b, _)) in pts.iter().enumerate() {
            let _ = write!(
                d,
                "{}{:.1} {:.1} ",
                if j == 0 { "M" } else { "L" },
                x.x(*a),
                y.y(*b)
            );
        }
        if !d.is_empty() {
            let _ = write!(
                out,
                r#"<path d="{}" fill="none" stroke="{color}" stroke-width="2" stroke-linejoin="round"/>"#,
                d.trim_end()
            );
        }
        for (a, b, tip) in pts {
            marker(
                &mut out,
                Shape::Circle,
                x.x(*a),
                y.y(*b),
                color,
                t.surface,
                tip,
            );
        }
        if let Some((a, b, _)) = pts.last() {
            let _ = write!(
                out,
                r#"<text x="{:.1}" y="{:.1}" font-size="11" fill="{}">{} %</text>"#,
                x.x(*a) + 9.0,
                y.y(*b) + 4.0,
                t.ink,
                fill / 10
            );
        }
    }
    out.push_str("</svg>");
    out
}

fn margin_charts(margins: &[TierMargins]) -> Vec<Chart> {
    ladder::STAGES
        .iter()
        .map(|s| {
            let title = format!("Margin per tier by fill, stage {}: {}", s.stage, s.label);
            Chart {
                id: format!("margins-{}", s.stage.replace('\'', "p")),
                svg: margin_chart(&LIGHT, &title, margins, s.stage),
                svg_dark: margin_chart(&DARK, &title, margins, s.stage),
                title,
            }
        })
        .collect()
}

/// Every chart of the page: price and price per TB against size (a month and a year) and the
/// margins per stage.
pub fn charts(
    doc: &ComputeDoc,
    drafts: &[(String, Ladder)],
    active: Option<&Ladder>,
) -> Vec<Chart> {
    let mut out = price_charts(doc, drafts, active);
    out.extend(margin_charts(&doc.margins));
    out
}

const STYLE: &str = r#"
:root { color-scheme: light dark; }
body { margin: 0; padding: 24px; font-family: system-ui, -apple-system, "Segoe UI", sans-serif;
  background: #f9f9f7; color: #0b0b0b; line-height: 1.45; }
h1 { font-size: 22px; margin: 0 0 4px; } h2 { font-size: 17px; margin: 28px 0 8px; }
p, li { max-width: 860px; color: #52514e; }
table { border-collapse: collapse; margin: 8px 0 16px; font-size: 13px; }
th, td { padding: 4px 10px; border-bottom: 1px solid #e1e0d9; text-align: right; font-variant-numeric: tabular-nums; }
th:first-child, td:first-child { text-align: left; }
.chart { margin: 12px 0; } .dark { display: none; }
.loss { color: #b02d2d; }
.tiles { display: flex; gap: 12px; flex-wrap: wrap; }
.tile { background: #fcfcfb; border: 1px solid rgba(11,11,11,0.10); border-radius: 8px; padding: 10px 14px; min-width: 150px; }
.tile .label { font-size: 12px; color: #52514e; } .tile .value { font-size: 20px; font-weight: 600; }
@media (prefers-color-scheme: dark) {
  body { background: #0d0d0d; color: #ffffff; } p, li { color: #c3c2b7; }
  th, td { border-bottom-color: #2c2c2a; } .light { display: none; } .dark { display: block; }
  .loss { color: #e66767; }
  .tile { background: #1a1a19; border-color: rgba(255,255,255,0.10); } .tile .label { color: #c3c2b7; }
}
"#;

fn chart_html(out: &mut String, c: &Chart) {
    let _ = write!(
        out,
        r#"<figure class="chart"><div class="light">{}</div><div class="dark">{}</div></figure>"#,
        c.svg.replace(r#"xmlns="http://www.w3.org/2000/svg" "#, ""),
        c.svg_dark
            .replace(r#"xmlns="http://www.w3.org/2000/svg" "#, "")
    );
}

fn cell_money(cents: i64) -> String {
    if cents < 0 {
        format!(r#"<td class="loss">{}</td>"#, money(cents))
    } else {
        format!("<td>{}</td>", money(cents))
    }
}

/// The offline comparison page: the charts, the tiers against the cheapest competitor, the
/// margins, the worst case per stage, the what-if, the competitor table with its sources, and
/// the drafts.
pub fn report_html(
    doc: &ComputeDoc,
    drafts: &[(String, Ladder)],
    active: Option<&Ladder>,
    now: i64,
) -> String {
    let mut out = String::from("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">");
    let _ = write!(
        out,
        "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>Azlin prices against the competitors</title><style>{STYLE}</style></head><body>"
    );
    let _ = write!(
        out,
        "<h1>Azlin prices against the competitors</h1><p>Written by <code>azctl prices report</code> on {} from the ladder function (no loss at {} % fill, a stored TB at EUR {} a month), competitor table version {}{}. Prices include 19 % VAT. Customers buy fixed tiers only; the curve between them is the function the tiers are taken from.</p>",
        azlin_proto::time::ymd(now),
        doc.params.fill_floor_permille / 10,
        money(i64::from(doc.params.cost_cents_per_tb_month)),
        doc.competitors.version,
        if doc.competitors_signed { "" } else { " (the seed table, not signed yet)" }
    );
    let charts = charts(doc, drafts, active);
    out.push_str("<h2>Price against size</h2>");
    for c in charts.iter().filter(|c| c.id.starts_with("price-")) {
        chart_html(&mut out, c);
    }
    out.push_str("<h2>Price per TB-month against size</h2>");
    for c in charts.iter().filter(|c| c.id.starts_with("per-tb")) {
        chart_html(&mut out, c);
    }
    out.push_str("<h2>The tiers against the cheapest competitor</h2><table><tr><th>tier</th><th>month</th><th>cheapest elsewhere, month</th><th>year</th><th>cheapest elsewhere, year</th><th>floor month / year</th></tr>");
    for r in &doc.tiers {
        let near = |c: &Option<ladder::CompetitorPrice>| {
            c.as_ref().map_or("-".to_string(), |c| {
                format!("{} {} {}", esc(&c.provider), esc(&c.plan), money(c.cents))
            })
        };
        let _ = write!(
            out,
            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{} / {}</td></tr>",
            ladder::size_id(r.size_gb),
            money(r.month_cents),
            near(&r.competitor_month),
            money(r.year_cents),
            near(&r.competitor_year),
            money(r.floor_month_cents),
            money(r.floor_year_cents)
        );
    }
    out.push_str("</table>");
    out.push_str("<h2>Margins by fill and stage</h2><p>The margin of one customer a month after VAT, card fees (1.5 % + 0.25 a charge), support and storage at the stage's cost per stored TB. Below zero the tier loses money.</p>");
    for c in charts.iter().filter(|c| c.id.starts_with("margins-")) {
        chart_html(&mut out, c);
    }
    out.push_str("<table><tr><th>tier</th><th>stage</th>");
    for f in super::prices::FILLS {
        let _ = write!(
            out,
            "<th>{} %, month</th><th>{} %, year</th>",
            f / 10,
            f / 10
        );
    }
    out.push_str("</tr>");
    for m in &doc.margins {
        for s in &m.stages {
            let _ = write!(out, "<tr><td>{}</td><td>{}</td>", m.tier, esc(&s.stage));
            for f in &s.fills {
                out.push_str(
                    &f.month
                        .map_or("<td>-</td>".to_string(), |x| cell_money(x.cents_month)),
                );
                out.push_str(&cell_money(f.year.cents_month));
            }
            out.push_str("</tr>");
        }
    }
    out.push_str("</table>");
    out.push_str("<h2>The worst case: the capacity sold out at 100 % fill</h2><table><tr><th>stage</th><th>usable</th><th>the worst tier</th><th>per customer, month</th><th>per TB, month</th><th>sold out, month</th></tr>");
    for w in &doc.worst {
        match &w.worst {
            Some(e) => {
                let _ = write!(
                    out,
                    "<tr><td>{} {}</td><td>{} TB</td><td>{} ({})</td>{}{}{}</tr>",
                    esc(&w.stage),
                    esc(&w.label),
                    w.usable_tb,
                    ladder::size_id(e.size_gb),
                    e.period.as_str(),
                    cell_money(e.cents_month),
                    cell_money(e.per_tb_cents_month),
                    cell_money(e.sold_out_cents_month)
                );
            }
            None => {
                let _ = write!(
                    out,
                    "<tr><td>{}</td><td colspan=\"5\">-</td></tr>",
                    esc(&w.stage)
                );
            }
        }
    }
    out.push_str("</table>");
    let s = &doc.scenario_input;
    let _ = write!(
        out,
        "<h2>What if</h2><p>{} customers, {} % paying yearly, {} % average fill; the mix: {}. The infrastructure is the stage's servers, EUR {} of other fixed costs and the off-site copy of what is stored.</p><table><tr><th>stage</th><th>revenue</th><th>fees</th><th>support</th><th>infrastructure</th><th>profit</th><th>customers when sold out</th><th>profit sold out, 100 % fill</th></tr>",
        s.customers,
        s.yearly_permille / 10,
        s.fill_permille / 10,
        s.mix
            .iter()
            .map(|m| format!("{} {:.1} %", ladder::size_id(m.size_gb), f64::from(m.permille) / 10.0))
            .collect::<Vec<_>>()
            .join(", "),
        money(ladder::OTHER_FIXED_CENTS_MONTH)
    );
    for sc in &doc.scenarios {
        let r = &sc.result;
        let _ = write!(
            out,
            "<tr><td>{} {}</td>{}{}{}{}{}<td>{}</td>{}</tr>",
            esc(&sc.stage),
            esc(&sc.label),
            cell_money(r.revenue_cents_month),
            cell_money(-r.fees_cents_month),
            cell_money(-r.support_cents_month),
            cell_money(-r.infra_cents_month),
            cell_money(r.profit_cents_month),
            r.sold_out_customers,
            cell_money(r.sold_out_profit_cents_month)
        );
    }
    out.push_str("</table>");
    out.push_str("<h2>The competitor table</h2><table><tr><th>provider</th><th>plan</th><th>size</th><th>month</th><th>year</th><th>read</th><th>source</th></tr>");
    for p in &doc.competitors.plans {
        let _ = write!(
            out,
            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            esc(&p.provider),
            esc(&p.plan),
            size_label(f64::from(p.size_gb)),
            p.month_cents.map_or("-".into(), money),
            p.year_cents.map_or("-".into(), money),
            esc(&p.read_on),
            esc(&p.source)
        );
    }
    out.push_str("</table>");
    if !drafts.is_empty() || active.is_some() {
        out.push_str("<h2>Our fixed ladders</h2><table><tr><th>ladder</th>");
        let mut ids: Vec<(u64, String)> = drafts
            .iter()
            .map(|(_, l)| l)
            .chain(active)
            .flat_map(|l| l.tiers.iter().map(|t| (t.size_gb(), t.id.clone())))
            .collect();
        ids.sort();
        ids.dedup();
        for (_, id) in &ids {
            let _ = write!(out, "<th>{id}</th>");
        }
        out.push_str("</tr>");
        let named: Vec<(String, &Ladder)> = active
            .map(|a| (format!("signed v{}", a.version), a))
            .into_iter()
            .chain(drafts.iter().map(|(n, l)| (format!("draft {n}"), l)))
            .collect();
        for (name, l) in named {
            let _ = write!(out, "<tr><td>{}</td>", esc(&name));
            for (_, id) in &ids {
                let cell = l.tier(id).and_then(|t| {
                    let p = t.price(&l.currency)?;
                    Some(if t.yearly_only {
                        format!("- / {}", money(p.year_cents))
                    } else {
                        format!("{} / {}", money(p.month_cents), money(p.year_cents))
                    })
                });
                let _ = write!(out, "<td>{}</td>", cell.unwrap_or_else(|| "-".into()));
            }
            out.push_str("</tr>");
        }
        out.push_str("</table><p>Each cell: a month / a year.</p>");
    }
    out.push_str("</body></html>\n");
    out
}

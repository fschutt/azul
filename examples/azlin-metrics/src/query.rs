//! The query: one metric name, label filters, how to fold labels away, how to fold time, over a
//! range with a step. It returns one line per series (or per group of series).
//!
//! A step never goes below the raw step, and is raised when the range would give more points than
//! the cap ([`Limits::points_per_query`]); the answer says so in `notes`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    model::{Key, Kind, Refusal, Time},
    store::{Cell, Point, Store},
};

/// A test on the labels of a series.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Filter {
    /// The label is there and has this value.
    Eq(String, String),
    /// The label is there and has another value.
    Ne(String, String),
    /// The label is there, whatever its value.
    Has(String),
}

impl Filter {
    /// Whether the series with this key passes.
    #[must_use]
    pub fn matches(&self, key: &Key) -> bool {
        match self {
            Filter::Eq(k, v) => key.label(k) == Some(v.as_str()),
            Filter::Ne(k, v) => key.label(k).is_some_and(|found| found != v),
            Filter::Has(k) => key.label(k).is_some(),
        }
    }
}

/// How the points of one step are folded into one (and how the series of a group are).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Agg {
    Avg,
    Min,
    Max,
    Sum,
    /// The growth per second of a counter (a restart is not a drop).
    Rate,
    /// The newest value of the step.
    Last,
}

impl Agg {
    /// Every aggregation, in the order a menu lists them.
    pub const ALL: [Agg; 6] = [Agg::Avg, Agg::Min, Agg::Max, Agg::Sum, Agg::Rate, Agg::Last];

    /// A short stable name.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Agg::Avg => "avg",
            Agg::Min => "min",
            Agg::Max => "max",
            Agg::Sum => "sum",
            Agg::Rate => "rate",
            Agg::Last => "last",
        }
    }
}

/// How far back a query looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Range {
    H1,
    H6,
    H24,
    D7,
    D30,
    Y1,
}

impl Range {
    /// Every range, shortest first.
    pub const ALL: [Range; 6] = [Range::H1, Range::H6, Range::H24, Range::D7, Range::D30, Range::Y1];

    /// The length in seconds.
    #[must_use]
    pub const fn seconds(self) -> u64 {
        match self {
            Range::H1 => 3600,
            Range::H6 => 6 * 3600,
            Range::H24 => 24 * 3600,
            Range::D7 => 7 * 86_400,
            Range::D30 => 30 * 86_400,
            Range::Y1 => 365 * 86_400,
        }
    }

    /// The step a range uses unless the query names one: about a hundred points.
    #[must_use]
    pub const fn default_step(self) -> u64 {
        match self {
            Range::H1 => 60,
            Range::H6 => 300,
            Range::H24 => 900,
            Range::D7 => 3600,
            Range::D30 => 4 * 3600,
            Range::Y1 => 86_400,
        }
    }

    /// A short stable name (`1h`, `6h`, `24h`, `7d`, `30d`, `1y`).
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Range::H1 => "1h",
            Range::H6 => "6h",
            Range::H24 => "24h",
            Range::D7 => "7d",
            Range::D30 => "30d",
            Range::Y1 => "1y",
        }
    }

    /// The range of a short name.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Range> {
        Range::ALL.iter().copied().find(|r| r.code() == code)
    }
}

/// What to ask.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Query {
    /// The metric.
    pub name: String,
    pub filters: Vec<Filter>,
    /// The labels to keep; series that agree on them are folded into one line. `None` keeps every
    /// series as its own line.
    pub by: Option<Vec<String>>,
    pub agg: Agg,
    pub range: Range,
    /// The step in seconds; `None` takes the range's.
    pub step: Option<u64>,
}

impl Query {
    /// A query for `name` over `range`, with every series as a line and the mean of each step.
    #[must_use]
    pub fn of(name: &str, range: Range) -> Query {
        Query { name: name.to_string(), filters: Vec::new(), by: None, agg: Agg::Avg, range, step: None }
    }

    /// With a filter.
    #[must_use]
    pub fn filter(mut self, filter: Filter) -> Query {
        self.filters.push(filter);
        self
    }

    /// With an aggregation.
    #[must_use]
    pub fn agg(mut self, agg: Agg) -> Query {
        self.agg = agg;
        self
    }

    /// With the labels to keep.
    #[must_use]
    pub fn by(mut self, labels: &[&str]) -> Query {
        self.by = Some(labels.iter().map(|l| (*l).to_string()).collect());
        self
    }
}

/// One line of an answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub key: Key,
    pub points: Vec<Point>,
}

/// What a query found.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub lines: Vec<Line>,
    /// The step that was used.
    pub step: u64,
    pub from: Time,
    pub to: Time,
    /// What was cut on the way.
    pub notes: Vec<Refusal>,
}

impl Answer {
    /// No line has a point.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lines.iter().all(|l| l.points.is_empty())
    }
}

#[derive(Clone, Copy)]
struct Acc {
    n: u64,
    sum: f64,
    min: f64,
    max: f64,
    last: f64,
    last_t: Time,
}

fn rate_cells(cells: &[Cell], kind: Kind) -> Vec<Cell> {
    let mut out = Vec::with_capacity(cells.len());
    for pair in cells.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        let dt = b.last_t.saturating_sub(a.last_t);
        if dt == 0 {
            continue;
        }
        // a counter that went down started again: what it holds now is the growth since; a gauge
        // goes down as it likes, and its rate is negative then
        let delta = if b.last >= a.last || kind == Kind::Gauge { b.last - a.last } else { b.last };
        let rate = delta / dt as f64;
        out.push(Cell { t: b.t, mean: rate, min: rate, max: rate, last: rate, last_t: b.last_t, count: 1 });
    }
    out
}

fn fold_steps(cells: &[Cell], agg: Agg, from: Time, to: Time, step: u64) -> Vec<(Time, f64)> {
    let mut buckets: BTreeMap<u64, Acc> = BTreeMap::new();
    for cell in cells.iter().filter(|c| c.t >= from && c.t <= to) {
        let index = (cell.t - from) / step;
        let weight = u64::from(cell.count.max(1));
        let entry = buckets.entry(index).or_insert(Acc { n: 0, sum: 0.0, min: f64::INFINITY, max: f64::NEG_INFINITY, last: cell.last, last_t: 0 });
        entry.n += weight;
        entry.sum += cell.mean * weight as f64;
        entry.min = entry.min.min(cell.min);
        entry.max = entry.max.max(cell.max);
        if cell.last_t >= entry.last_t {
            entry.last = cell.last;
            entry.last_t = cell.last_t;
        }
    }
    buckets
        .into_iter()
        .map(|(index, acc)| {
            let value = match agg {
                Agg::Avg | Agg::Rate => acc.sum / acc.n.max(1) as f64,
                Agg::Min => acc.min,
                Agg::Max => acc.max,
                Agg::Sum => acc.sum,
                Agg::Last => acc.last,
            };
            (from + index * step, value)
        })
        .collect()
}

fn combine(values: &[f64], agg: Agg) -> f64 {
    match agg {
        Agg::Sum | Agg::Rate => values.iter().sum(),
        Agg::Min => values.iter().copied().fold(f64::INFINITY, f64::min),
        Agg::Max => values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        Agg::Avg | Agg::Last => values.iter().sum::<f64>() / values.len().max(1) as f64,
    }
}

/// Runs a query against the store at `now`.
#[must_use]
pub fn run(store: &Store, query: &Query, now: Time) -> Answer {
    let limits = &store.limits;
    let to = now;
    let from = now.saturating_sub(query.range.seconds());
    let mut notes = Vec::new();
    let mut step = query.step.unwrap_or_else(|| query.range.default_step()).max(store.retention.raw_step).max(1);
    let most = limits.points_per_query.max(1) as u64;
    let least = query.range.seconds().div_ceil(most);
    if step < least {
        step = least;
        notes.push(Refusal::TooManyPoints { max: limits.points_per_query });
    }
    let mut matched = store.matching(&query.name, &query.filters);
    if matched.len() > limits.query_series {
        matched.truncate(limits.query_series);
        notes.push(Refusal::TooManyLines { max: limits.query_series });
    }
    let mut groups: BTreeMap<Key, BTreeMap<Time, Vec<f64>>> = BTreeMap::new();
    for (key, series) in matched {
        let mut cells = series.cells();
        if query.agg == Agg::Rate && series.kind != Kind::State {
            cells = rate_cells(&cells, series.kind);
        }
        let group_key = match &query.by {
            Some(keep) => key.project(keep),
            None => key.clone(),
        };
        let slot = groups.entry(group_key).or_default();
        for (t, v) in fold_steps(&cells, query.agg, from, to, step) {
            slot.entry(t).or_default().push(v);
        }
    }
    let lines = groups
        .into_iter()
        .map(|(key, by_time)| Line { key, points: by_time.into_iter().map(|(t, values)| Point { t, v: combine(&values, query.agg) }).collect() })
        .collect();
    Answer { lines, step, from, to, notes }
}

/// The newest value of every series of `name` that passes the filters and has a point not older
/// than `within` seconds, with its time.
#[must_use]
pub fn latest(store: &Store, name: &str, filters: &[Filter], within: u64, now: Time) -> Vec<(Key, Time, f64)> {
    let oldest = now.saturating_sub(within);
    store
        .matching(name, filters)
        .into_iter()
        .filter_map(|(key, series)| {
            let t = series.newest()?;
            let v = series.latest()?;
            (t >= oldest).then(|| (key.clone(), t, v))
        })
        .collect()
}

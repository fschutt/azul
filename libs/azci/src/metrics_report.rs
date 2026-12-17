//! The numbers of a run, read back: one row for each step, the waits by class, the stretches where a node
//! did next to nothing, and the three ways to show them: a text, JSON, and one HTML file with a timeline.

use std::{collections::BTreeMap, fmt::Write as _};

use serde_json::{json, Value};

use crate::metrics::{Event, Kind, Sample};

/// A node that used less than this much of one core is idle ...
pub const IDLE_CPU_PCT: f64 = 5.0;
/// ... if it stays so for longer than this.
pub const IDLE_LONGER_THAN_MS: u64 = 10_000;
/// The most points of one area in the picture.
pub const MOST_POINTS: usize = 150;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SampleRow {
    pub node: String,
    pub job: u64,
    /// The place of the step in the file of steps, from 1.
    pub step: Option<usize>,
    pub n: u64,
    pub sample: Sample,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventRow {
    /// `-`: the event is the machine's that started the run.
    pub node: String,
    /// 0: the step had no job yet.
    pub job: u64,
    pub step: Option<usize>,
    pub n: u64,
    pub event: Event,
}

/// Everything a run knows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunData {
    pub run: String,
    pub samples: Vec<SampleRow>,
    pub events: Vec<EventRow>,
}

/// What a step waited for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    Queue,
    Tool,
    Cache,
    Needs,
    /// Little CPU for a long time, and nothing known that explains it.
    Idle,
}

impl Class {
    pub const ALL: [Class; 5] = [Class::Queue, Class::Tool, Class::Cache, Class::Needs, Class::Idle];

    pub fn name(self) -> &'static str {
        match self {
            Class::Queue => "queue",
            Class::Tool => "tool download",
            Class::Cache => "cache",
            Class::Needs => "needs",
            Class::Idle => "idle",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Class::Queue => "queue",
            Class::Tool => "tool",
            Class::Cache => "cache",
            Class::Needs => "needs",
            Class::Idle => "idle",
        }
    }

    fn colour(self) -> &'static str {
        match self {
            Class::Queue => "#9e9e9e",
            Class::Tool => "#7b1fa2",
            Class::Cache => "#00838f",
            Class::Needs => "#f9a825",
            Class::Idle => "#e57373",
        }
    }
}

/// A time that a step waited, with what for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wait {
    pub class: Class,
    pub from_ms: u64,
    pub to_ms: u64,
}

impl Wait {
    pub fn ms(&self) -> u64 {
        self.to_ms.saturating_sub(self.from_ms)
    }
}

/// min, mean and max.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spread {
    pub min: f64,
    pub mean: f64,
    pub max: f64,
}

fn spread(values: &[f64]) -> Spread {
    if values.is_empty() {
        return Spread::default();
    }
    Spread {
        min: values.iter().copied().fold(f64::INFINITY, f64::min),
        mean: values.iter().sum::<f64>() / values.len() as f64,
        max: values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
    }
}

/// One row of the `steps` table.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StepSummary {
    pub node: String,
    pub job: u64,
    pub step: Option<usize>,
    pub program: String,
    pub queued_ms: Option<u64>,
    pub chosen_ms: Option<u64>,
    pub start_ms: u64,
    pub end_ms: u64,
    pub exit: Option<i64>,
    pub wall_ms: u64,
    pub cpu_ms: u64,
    /// Percent of one core, between two samples; `mean` is the whole step.
    pub cpu_pct: Spread,
    pub rss_kb: Spread,
    pub rss_peak_kb: u64,
    pub wasm_kb_max: Option<u64>,
    pub procs_max: u32,
    pub threads_max: u32,
    pub runnable_max: u32,
    pub minflt: u64,
    pub majflt: u64,
    pub rd_bytes: u64,
    pub wr_bytes: u64,
    pub rchar: u64,
    pub wchar: u64,
    pub inodes_free_min: Option<u64>,
    pub disk_free_kb_min: Option<u64>,
    pub net_in: u64,
    pub net_out: u64,
    pub sampler_cpu_ms: u64,
    pub samples: usize,
    /// Milliseconds, by class: queue, tool, cache, needs, idle.
    pub wait_ms: [u64; 5],
    /// The workarounds the step ran with: the id and `same`, `approximate` or `unavailable`, by id.
    pub workarounds: Vec<(String, String)>,
}

/// The word for the value of a workaround event.
pub fn workaround_keeps(value: i64) -> &'static str {
    match value {
        0 => "same",
        1 => "approximate",
        _ => "unavailable",
    }
}

impl StepSummary {
    /// `id (same), id (approximate)`.
    pub fn workarounds_text(&self) -> String {
        self.workarounds.iter().map(|(id, keeps)| format!("{id} ({keeps})")).collect::<Vec<_>>().join(", ")
    }

    pub fn wait(&self, class: Class) -> u64 {
        self.wait_ms[class as usize]
    }
}

/// A stretch where a step used under 5 percent of a core for over 10 seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Stretch {
    pub node: String,
    pub job: u64,
    pub step: Option<usize>,
    pub program: String,
    pub from_ms: u64,
    pub to_ms: u64,
    pub cpu_pct: f64,
    pub class: Class,
}

impl Stretch {
    pub fn ms(&self) -> u64 {
        self.to_ms.saturating_sub(self.from_ms)
    }
}

/// Everything the three outputs show.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub run: String,
    pub steps: Vec<StepSummary>,
    pub stretches: Vec<Stretch>,
    pub waits: Vec<(usize, Wait)>,
    pub first_ms: u64,
    pub last_ms: u64,
    pub samples: usize,
}

fn overlap(a: (u64, u64), b: (u64, u64)) -> u64 {
    a.1.min(b.1).saturating_sub(a.0.max(b.0))
}

/// The waits that the events of a step tell.
fn waits_of(events: &[&Event], start_ms: u64) -> Vec<Wait> {
    let mut waits = Vec::new();
    let first = |kind: Kind| events.iter().filter(|e| e.kind == kind).map(|e| e.t_ms).min();
    if let Some(queued) = first(Kind::Queued) {
        let until = first(Kind::Chosen).unwrap_or(start_ms);
        if until > queued {
            waits.push(Wait { class: Class::Queue, from_ms: queued, to_ms: until });
        }
    }
    for (begin, end, class) in [(Kind::ToolStart, Kind::ToolEnd, Class::Tool), (Kind::NeedsStart, Kind::NeedsEnd, Class::Needs)] {
        let mut open: Option<u64> = None;
        let mut sorted: Vec<&&Event> = events.iter().filter(|e| e.kind == begin || e.kind == end).collect();
        sorted.sort_by_key(|e| e.t_ms);
        for event in sorted {
            if event.kind == begin {
                open.get_or_insert(event.t_ms);
            } else if let Some(from) = open.take() {
                waits.push(Wait { class, from_ms: from, to_ms: event.t_ms.max(from) });
            }
        }
    }
    for event in events.iter().filter(|e| matches!(e.kind, Kind::CacheHit | Kind::CacheMiss)) {
        let took = u64::try_from(event.value.max(0)).unwrap_or(0);
        waits.push(Wait { class: Class::Cache, from_ms: event.t_ms.saturating_sub(took), to_ms: event.t_ms });
    }
    waits.sort_by_key(|w| (w.from_ms, w.to_ms));
    waits
}

/// The report of a run.
pub fn build(data: &RunData) -> Report {
    // one group for each job of a node
    let mut groups: BTreeMap<(String, u64), Vec<&SampleRow>> = BTreeMap::new();
    for row in &data.samples {
        groups.entry((row.node.clone(), row.job)).or_default().push(row);
    }
    let mut event_jobs: BTreeMap<(String, u64), Vec<&EventRow>> = BTreeMap::new();
    for row in &data.events {
        event_jobs.entry((row.node.clone(), row.job)).or_default().push(row);
    }
    for key in event_jobs.keys() {
        if key.1 > 0 {
            groups.entry(key.clone()).or_default();
        }
    }
    let mut report = Report { run: data.run.clone(), samples: data.samples.len(), ..Report::default() };
    let mut entries: Vec<(StepSummary, Vec<Wait>)> = Vec::new();
    for ((node, job), mut rows) in groups {
        rows.sort_by_key(|r| r.n);
        let own: Vec<&EventRow> = event_jobs.get(&(node.clone(), job)).cloned().unwrap_or_default();
        let step = rows.iter().find_map(|r| r.step).or_else(|| own.iter().find_map(|e| e.step));
        // what the machine that started the run saw of this step: the events without a job
        let mut events: Vec<&Event> = own.iter().map(|e| &e.event).collect();
        if let Some(step) = step {
            for ((origin_node, origin_job), list) in &event_jobs {
                if *origin_job == 0 && (origin_node == &node || origin_node == "-") {
                    events.extend(list.iter().filter(|e| e.step == Some(step)).map(|e| &e.event));
                }
            }
        }
        let first = rows.first().map(|r| &r.sample);
        let last = rows.last().map(|r| &r.sample);
        let when = |kind: Kind| events.iter().filter(move |e| e.kind == kind).map(|e| e.t_ms);
        let start_ms = when(Kind::Start).min().or_else(|| first.map(|s| s.t_ms.saturating_sub(s.wall_ms))).unwrap_or(0);
        let end_ms = when(Kind::End).max().or_else(|| last.map(|s| s.t_ms)).unwrap_or(start_ms);
        let mut summary = StepSummary {
            node: node.clone(),
            job,
            step,
            program: events.iter().find(|e| e.kind == Kind::Start && !e.program.is_empty()).map(|e| e.program.clone()).unwrap_or_default(),
            queued_ms: when(Kind::Queued).min(),
            chosen_ms: when(Kind::Chosen).min(),
            start_ms,
            end_ms,
            exit: events.iter().filter(|e| e.kind == Kind::Exit).map(|e| e.value).last(),
            samples: rows.len(),
            ..StepSummary::default()
        };
        summary.wall_ms = end_ms.saturating_sub(start_ms);
        if let Some(last) = last {
            summary.cpu_ms = last.cpu_user_ms + last.cpu_sys_ms;
        }
        let mut percent = Vec::new();
        let mut idle: Vec<(u64, u64, f64)> = Vec::new();
        for pair in rows.windows(2) {
            let (a, b) = (&pair[0].sample, &pair[1].sample);
            let ms = b.t_ms.saturating_sub(a.t_ms);
            if ms == 0 {
                continue;
            }
            let used = (b.cpu_user_ms + b.cpu_sys_ms).saturating_sub(a.cpu_user_ms + a.cpu_sys_ms);
            let pct = used as f64 * 100.0 / ms as f64;
            percent.push(pct);
            if pct < IDLE_CPU_PCT {
                match idle.last_mut() {
                    Some(stretch) if stretch.1 == a.t_ms => {
                        let total = (stretch.1 - stretch.0) as f64;
                        stretch.2 = (stretch.2 * total + pct * ms as f64) / (total + ms as f64);
                        stretch.1 = b.t_ms;
                    }
                    _ => idle.push((a.t_ms, b.t_ms, pct)),
                }
            }
        }
        summary.cpu_pct = spread(&percent);
        if summary.wall_ms > 0 {
            summary.cpu_pct.mean = summary.cpu_ms as f64 * 100.0 / summary.wall_ms as f64;
        }
        let rss: Vec<f64> = rows.iter().map(|r| r.sample.rss_kb as f64).collect();
        summary.rss_kb = spread(&rss);
        for row in &rows {
            let s = &row.sample;
            summary.rss_peak_kb = summary.rss_peak_kb.max(s.rss_peak_kb).max(s.rss_kb);
            summary.wasm_kb_max = summary.wasm_kb_max.max(s.wasm_kb);
            summary.procs_max = summary.procs_max.max(s.procs);
            summary.threads_max = summary.threads_max.max(s.threads);
            summary.runnable_max = summary.runnable_max.max(s.runnable);
            summary.minflt = summary.minflt.max(s.minflt);
            summary.majflt = summary.majflt.max(s.majflt);
            summary.rd_bytes = summary.rd_bytes.max(s.rd_bytes);
            summary.wr_bytes = summary.wr_bytes.max(s.wr_bytes);
            summary.rchar = summary.rchar.max(s.rchar);
            summary.wchar = summary.wchar.max(s.wchar);
            summary.net_in = summary.net_in.max(s.net_in);
            summary.net_out = summary.net_out.max(s.net_out);
            summary.sampler_cpu_ms = summary.sampler_cpu_ms.max(s.sampler_cpu_ms);
            summary.inodes_free_min = match (summary.inodes_free_min, s.inodes_free) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            summary.disk_free_kb_min = match (summary.disk_free_kb_min, s.disk_free_kb) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
        }
        summary.workarounds = events
            .iter()
            .filter(|e| e.kind == Kind::Workaround && !e.program.is_empty())
            .map(|e| (e.program.clone(), workaround_keeps(e.value).to_string()))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let waits = waits_of(&events, start_ms);
        for wait in &waits {
            summary.wait_ms[wait.class as usize] += wait.ms();
        }
        // the stretches that last long enough, with the wait that explains them
        for (from, to, pct) in idle.into_iter().filter(|(from, to, _)| to - from > IDLE_LONGER_THAN_MS) {
            let class = Class::ALL
                .into_iter()
                .filter(|c| *c != Class::Idle)
                .map(|c| (c, waits.iter().filter(|w| w.class == c).map(|w| overlap((from, to), (w.from_ms, w.to_ms))).sum::<u64>()))
                .filter(|(_, covered)| *covered * 2 > to - from)
                .max_by_key(|(_, covered)| *covered)
                .map_or(Class::Idle, |(c, _)| c);
            if class == Class::Idle {
                summary.wait_ms[Class::Idle as usize] += to - from;
            }
            report.stretches.push(Stretch { node: node.clone(), job, step, program: summary.program.clone(), from_ms: from, to_ms: to, cpu_pct: pct, class });
        }
        entries.push((summary, waits));
    }
    entries.sort_by(|a, b| (a.0.start_ms, &a.0.node, a.0.job).cmp(&(b.0.start_ms, &b.0.node, b.0.job)));
    for (index, (summary, waits)) in entries.into_iter().enumerate() {
        report.waits.extend(waits.into_iter().map(|w| (index, w)));
        report.steps.push(summary);
    }
    report.stretches.sort_by_key(|s| std::cmp::Reverse(s.ms()));
    report.first_ms = report.steps.iter().map(|s| s.queued_ms.unwrap_or(s.start_ms)).filter(|t| *t > 0).min().unwrap_or(0);
    report.last_ms = report.steps.iter().map(|s| s.end_ms).max().unwrap_or(0);
    report
}

fn seconds(ms: u64) -> String {
    format!("{:.1} s", ms as f64 / 1000.0)
}

fn memory(kb: u64) -> String {
    if kb >= 1024 * 1024 {
        format!("{:.1} GiB", kb as f64 / 1024.0 / 1024.0)
    } else {
        format!("{:.0} MiB", kb as f64 / 1024.0)
    }
}

fn label(step: &StepSummary) -> String {
    if step.program.is_empty() { "-".to_string() } else { step.program.clone() }
}

/// The report as text: a line for each step, the stretches where the run was stuck, the waits in all.
pub fn text(report: &Report) -> String {
    let mut out = String::new();
    let nodes: std::collections::BTreeSet<&str> = report.steps.iter().map(|s| s.node.as_str()).collect();
    let _ = writeln!(
        out,
        "run {}: {} steps on {} nodes, {} samples, {} from the first to the last record",
        report.run,
        report.steps.len(),
        nodes.len(),
        report.samples,
        seconds(report.last_ms.saturating_sub(report.first_ms))
    );
    let _ = writeln!(out, "\nstep  job           node             program        wall      CPU mean  peak RSS   threads  queue    tool     cache    needs    idle");
    for step in &report.steps {
        let _ = writeln!(
            out,
            "{:>4}  {:<12}  {:<15}  {:<12}  {:>8}  {:>7.0}%  {:>8}  {:>7}  {:>7}  {:>7}  {:>7}  {:>7}  {:>7}",
            step.step.map_or("-".to_string(), |s| s.to_string()),
            crate::job::label_of(step.job),
            step.node,
            label(step),
            seconds(step.wall_ms),
            step.cpu_pct.mean,
            memory(step.rss_peak_kb),
            step.threads_max,
            seconds(step.wait(Class::Queue)),
            seconds(step.wait(Class::Tool)),
            seconds(step.wait(Class::Cache)),
            seconds(step.wait(Class::Needs)),
            seconds(step.wait(Class::Idle)),
        );
        if !step.workarounds.is_empty() {
            let _ = writeln!(out, "        workarounds: {}", step.workarounds_text());
        }
    }
    let _ = writeln!(out, "\nwhere the run was stuck (under {IDLE_CPU_PCT:.0} percent of a core for over {} s):", IDLE_LONGER_THAN_MS / 1000);
    if report.stretches.is_empty() {
        let _ = writeln!(out, "  nowhere");
    }
    let origin = report.first_ms;
    for stretch in report.stretches.iter().take(10) {
        let _ = writeln!(
            out,
            "  {} on {}, job {} ({}), at +{}, {:.1}% CPU, {}",
            seconds(stretch.ms()),
            stretch.node,
            crate::job::label_of(stretch.job),
            if stretch.program.is_empty() { "-" } else { stretch.program.as_str() },
            seconds(stretch.from_ms.saturating_sub(origin)),
            stretch.cpu_pct,
            stretch.class.name()
        );
    }
    let totals: Vec<String> = Class::ALL
        .into_iter()
        .map(|c| format!("{} {}", c.name(), seconds(report.steps.iter().map(|s| s.wait(c)).sum())))
        .collect();
    let job_time: u64 = report.steps.iter().map(|s| s.wall_ms).sum();
    let _ = writeln!(out, "\nwaits in all: {}; the steps ran {} together", totals.join(", "), seconds(job_time));
    let sampler: u64 = report.steps.iter().map(|s| s.sampler_cpu_ms).sum();
    let _ = writeln!(out, "the sampler used {} of CPU on the nodes, {:.2} percent of the step time", seconds(sampler), sampler as f64 * 100.0 / job_time.max(1) as f64);
    out
}

fn opt(value: Option<u64>) -> Value {
    value.map_or(Value::Null, Value::from)
}

fn spread_json(s: &Spread) -> Value {
    json!({ "min": s.min, "mean": s.mean, "max": s.max })
}

/// The report as JSON.
pub fn json(report: &Report) -> Value {
    let steps: Vec<Value> = report
        .steps
        .iter()
        .map(|s| {
            json!({
                "node": s.node, "job": crate::job::code_of(s.job), "step": s.step, "program": s.program,
                "queued_ms": s.queued_ms, "chosen_ms": s.chosen_ms, "start_ms": s.start_ms, "end_ms": s.end_ms,
                "exit": s.exit, "wall_ms": s.wall_ms, "cpu_ms": s.cpu_ms,
                "cpu_pct": spread_json(&s.cpu_pct), "rss_kb": spread_json(&s.rss_kb), "rss_peak_kb": s.rss_peak_kb,
                "wasm_kb_max": opt(s.wasm_kb_max), "procs_max": s.procs_max, "threads_max": s.threads_max,
                "runnable_max": s.runnable_max, "minflt": s.minflt, "majflt": s.majflt,
                "rd_bytes": s.rd_bytes, "wr_bytes": s.wr_bytes, "rchar": s.rchar, "wchar": s.wchar,
                "inodes_free_min": opt(s.inodes_free_min), "disk_free_kb_min": opt(s.disk_free_kb_min),
                "net_in": s.net_in, "net_out": s.net_out, "sampler_cpu_ms": s.sampler_cpu_ms, "samples": s.samples,
                "workarounds": s.workarounds.iter().map(|(id, keeps)| json!({"id": id, "keeps": keeps})).collect::<Vec<_>>(),
                "wait_ms": {
                    "queue": s.wait(Class::Queue), "tool": s.wait(Class::Tool), "cache": s.wait(Class::Cache),
                    "needs": s.wait(Class::Needs), "idle": s.wait(Class::Idle),
                },
            })
        })
        .collect();
    let stretches: Vec<Value> = report
        .stretches
        .iter()
        .map(|s| {
            json!({
                "node": s.node, "job": crate::job::code_of(s.job), "step": s.step, "program": s.program,
                "from_ms": s.from_ms, "to_ms": s.to_ms, "ms": s.ms(), "cpu_pct": s.cpu_pct, "class": s.class.key(),
            })
        })
        .collect();
    let waits: Value = Class::ALL.into_iter().map(|c| (c.key().to_string(), Value::from(report.steps.iter().map(|s| s.wait(c)).sum::<u64>()))).collect::<serde_json::Map<String, Value>>().into();
    json!({
        "format": 1, "run": report.run, "first_ms": report.first_ms, "last_ms": report.last_ms, "samples": report.samples,
        "steps": steps, "stretches": stretches, "waits_ms": waits,
    })
}

fn escape(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            c => c.to_string(),
        })
        .collect()
}

/// The points of one area: `(milliseconds from the start of the run, value)`, at most [`MOST_POINTS`].
fn thin(points: Vec<(u64, f64)>) -> Vec<(u64, f64)> {
    let step = points.len().div_ceil(MOST_POINTS).max(1);
    points.into_iter().step_by(step).collect()
}

/// One area as an SVG path, in a box `left, top, width, height`, the value scaled by `max`.
fn area(points: &[(u64, f64)], span_ms: u64, max: f64, (left, top, width, height): (f64, f64, f64, f64)) -> String {
    if points.is_empty() || max <= 0.0 || span_ms == 0 {
        return String::new();
    }
    let x = |t: u64| left + width * t as f64 / span_ms as f64;
    let y = |v: f64| top + height - height * (v / max).clamp(0.0, 1.0);
    let mut d = format!("M{:.0} {:.0}", x(points[0].0), top + height);
    for (t, v) in points {
        let _ = write!(d, "L{:.0} {:.0}", x(*t), y(*v));
    }
    let _ = write!(d, "L{:.0} {:.0}Z", x(points[points.len() - 1].0), top + height);
    d
}

/// The report as one HTML file with a timeline: a lane for each step with the CPU, the memory and the disk as
/// areas and the waits as coloured bars. No script, no outside file.
pub fn html(report: &Report, data: &RunData) -> String {
    const LEFT: f64 = 190.0;
    const WIDTH: f64 = 900.0;
    const LANE: f64 = 62.0;
    let span = report.last_ms.saturating_sub(report.first_ms).max(1);
    let mut rows: BTreeMap<(String, u64), Vec<&SampleRow>> = BTreeMap::new();
    for row in &data.samples {
        rows.entry((row.node.clone(), row.job)).or_default().push(row);
    }
    for list in rows.values_mut() {
        list.sort_by_key(|r| r.n);
    }
    // the scales are those of the whole run, so that the lanes can be compared
    let (mut cpu_max, mut rss_max, mut disk_max) = (100.0f64, 1.0f64, 1.0f64);
    let mut series: BTreeMap<(String, u64), [Vec<(u64, f64)>; 3]> = BTreeMap::new();
    for (key, list) in &rows {
        let mut cpu = Vec::new();
        let mut mem = Vec::new();
        let mut disk = Vec::new();
        for pair in list.windows(2) {
            let (a, b) = (&pair[0].sample, &pair[1].sample);
            let ms = b.t_ms.saturating_sub(a.t_ms).max(1);
            let t = b.t_ms.saturating_sub(report.first_ms);
            let pct = (b.cpu_user_ms + b.cpu_sys_ms).saturating_sub(a.cpu_user_ms + a.cpu_sys_ms) as f64 * 100.0 / ms as f64;
            let rate = (b.rd_bytes + b.wr_bytes).saturating_sub(a.rd_bytes + a.wr_bytes) as f64 * 1000.0 / ms as f64;
            cpu_max = cpu_max.max(pct);
            rss_max = rss_max.max(b.rss_kb as f64);
            disk_max = disk_max.max(rate);
            cpu.push((t, pct));
            mem.push((t, b.rss_kb as f64));
            disk.push((t, rate));
        }
        series.insert(key.clone(), [thin(cpu), thin(mem), thin(disk)]);
    }
    let height = 40.0 + report.steps.len() as f64 * LANE + 40.0;
    let mut svg = String::new();
    let _ = write!(svg, "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{height}\" font-family=\"sans-serif\" font-size=\"11\">", LEFT + WIDTH + 20.0);
    // a mark every so often on the time axis
    let tick_ms = [1000u64, 5000, 10_000, 30_000, 60_000, 300_000, 600_000, 1_800_000, 3_600_000]
        .into_iter()
        .find(|t| span / t <= 12)
        .unwrap_or(3_600_000);
    let mut at = 0;
    while at <= span {
        let x = LEFT + WIDTH * at as f64 / span as f64;
        let _ = write!(svg, "<line x1=\"{x:.0}\" y1=\"22\" x2=\"{x:.0}\" y2=\"{}\" stroke=\"#ddd\"/><text x=\"{x:.0}\" y=\"14\" text-anchor=\"middle\">{}</text>", height - 30.0, seconds(at));
        at += tick_ms;
    }
    for (index, step) in report.steps.iter().enumerate() {
        let top = 30.0 + index as f64 * LANE;
        let _ = write!(
            svg,
            "<text x=\"6\" y=\"{:.0}\">{}</text><text x=\"6\" y=\"{:.0}\" fill=\"#666\">step {} job {} {}</text>",
            top + 14.0,
            escape(&step.node),
            top + 28.0,
            step.step.map_or("-".to_string(), |s| s.to_string()),
            crate::job::label_of(step.job),
            escape(&label(step))
        );
        let [cpu, mem, disk] = series.get(&(step.node.clone(), step.job)).cloned().unwrap_or_default();
        for (points, max, colour, row) in [(&cpu, cpu_max, "#2e7d32", 0.0), (&mem, rss_max, "#1565c0", 1.0), (&disk, disk_max, "#ef6c00", 2.0)] {
            let d = area(points, span, max, (LEFT, top + row * 15.0, WIDTH, 13.0));
            if !d.is_empty() {
                let _ = write!(svg, "<path d=\"{d}\" fill=\"{colour}\" fill-opacity=\"0.75\"/>");
            }
        }
        // the waits of this step and the stretches where it did nothing
        let mut bars: Vec<(Class, u64, u64)> = report.waits.iter().filter(|(i, _)| *i == index).map(|(_, w)| (w.class, w.from_ms, w.to_ms)).collect();
        bars.extend(report.stretches.iter().filter(|s| s.node == step.node && s.job == step.job && s.class == Class::Idle).map(|s| (s.class, s.from_ms, s.to_ms)));
        for (class, from, to) in bars {
            let (from, to) = (from.saturating_sub(report.first_ms), to.saturating_sub(report.first_ms));
            let x = LEFT + WIDTH * from as f64 / span as f64;
            let w = (WIDTH * (to - from.min(to)) as f64 / span as f64).max(1.0);
            let _ = write!(svg, "<rect x=\"{x:.0}\" y=\"{:.0}\" width=\"{w:.0}\" height=\"9\" fill=\"{}\"><title>{} {}</title></rect>", top + 47.0, class.colour(), class.name(), seconds(to - from.min(to)));
        }
        let _ = write!(svg, "<line x1=\"6\" y1=\"{:.0}\" x2=\"{:.0}\" y2=\"{:.0}\" stroke=\"#eee\"/>", top + LANE - 2.0, LEFT + WIDTH, top + LANE - 2.0);
    }
    svg.push_str("</svg>");
    let mut legend = String::new();
    for (colour, name) in [("#2e7d32", "CPU"), ("#1565c0", "memory"), ("#ef6c00", "disk")] {
        let _ = write!(legend, "<span><i style=\"background:{colour}\"></i>{name}</span>");
    }
    for class in Class::ALL {
        let _ = write!(legend, "<span><i style=\"background:{}\"></i>{}</span>", class.colour(), class.name());
    }
    let mut table = String::from("<table><tr><th>step</th><th>job</th><th>node</th><th>program</th><th>wall</th><th>CPU mean</th><th>peak RSS</th><th>queue</th><th>tool</th><th>cache</th><th>needs</th><th>idle</th></tr>");
    for s in &report.steps {
        let _ = write!(
            table,
            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{:.0}%</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            s.step.map_or("-".to_string(), |n| n.to_string()),
            s.job,
            escape(&s.node),
            escape(&label(s)),
            seconds(s.wall_ms),
            s.cpu_pct.mean,
            memory(s.rss_peak_kb),
            seconds(s.wait(Class::Queue)),
            seconds(s.wait(Class::Tool)),
            seconds(s.wait(Class::Cache)),
            seconds(s.wait(Class::Needs)),
            seconds(s.wait(Class::Idle))
        );
    }
    table.push_str("</table>");
    let mut stuck = String::new();
    for s in report.stretches.iter().take(10) {
        let _ = write!(stuck, "<li>{} on {}, job {} ({}), at +{}: {}</li>", seconds(s.ms()), escape(&s.node), crate::job::label_of(s.job), escape(&s.program), seconds(s.from_ms.saturating_sub(report.first_ms)), s.class.name());
    }
    if stuck.is_empty() {
        stuck.push_str("<li>nowhere</li>");
    }
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>run {run}</title><style>\
         body{{font-family:sans-serif;margin:16px;color:#222}}h1{{font-size:18px}}table{{border-collapse:collapse;font-size:12px;margin:12px 0}}\
         td,th{{border-bottom:1px solid #ddd;padding:2px 8px;text-align:right}}td:nth-child(3),td:nth-child(4),th:nth-child(3),th:nth-child(4){{text-align:left}}\
         .legend span{{margin-right:14px;font-size:12px}}.legend i{{display:inline-block;width:10px;height:10px;margin-right:4px}}</style></head><body>\
         <h1>run {run}</h1><p>{steps} steps, {samples} samples, {span} from the first to the last record.</p>\
         <div class=\"legend\">{legend}</div>{svg}<h2>Where the run was stuck</h2><p>Under {pct:.0} percent of a core for over {secs} s.</p><ul>{stuck}</ul><h2>Steps</h2>{table}</body></html>\n",
        run = escape(&report.run),
        steps = report.steps.len(),
        samples = report.samples,
        span = seconds(span),
        pct = IDLE_CPU_PCT,
        secs = IDLE_LONGER_THAN_MS / 1000,
    )
}

#[cfg(test)]
#[path = "metrics_report_test.rs"]
mod tests;

//! The machine that started a run: the records of its steps come from the nodes, pass the secret scan
//! again, and are put into the places the run was given (`--metrics-to`). The machine asks each node about
//! once in five seconds, for all the node's running steps in one call, and from the number it has. A node that
//! does not answer loses nothing: its ring keeps the records, and the next call gets them.
//!
//! No node sends more than 2 KB a second: the machine asks for every n-th sample when many steps run on one
//! node, and for fewer bytes of each step.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, MutexGuard, PoisonError,
    },
    thread,
    time::Duration,
};

use crate::{
    clock::now_ms,
    job::{Store},
    metrics::{self, Ask, Event, Kind, Record, BUDGET_BYTES_PER_S},
    metrics_report::{self, EventRow, Report, RunData, SampleRow, StepSummary},
    node::Node,
    secrets,
};

/// The name of this machine as a node.
pub const LOCAL: &str = "this machine";
/// The name of the machine that started the run, on the events it records itself.
pub const ORIGIN: &str = "-";
/// What a sample of a step costs in a second, about.
const SAMPLE_BYTES_PER_S: usize = 200;
/// The end line that comes with each job of an answer.
const END_LINE_BYTES: usize = 64;
const MOST_LINES: usize = 200_000;
const MOST_LINE_BYTES: usize = 4096;
const MOST_DRAIN_ROUNDS: usize = 400;
/// Rounds in a row in which no node gave a byte, after which the numbers that are left are given up. The run waits for the drain, and each
/// round with a machine that is gone costs the time that ssh gives a connection (15 seconds).
const MOST_SILENT_ROUNDS: usize = 5;
const MOST_EVERY: u64 = 1000;

/// A place for the records of a run.
pub trait Sink: Send {
    fn name(&self) -> String;
    fn add(&mut self, samples: &[SampleRow], events: &[EventRow]) -> Result<(), String>;
    fn load(&mut self) -> Result<RunData, String>;
    fn write_steps(&mut self, steps: &[StepSummary]) -> Result<(), String>;
}

/// What a memory place holds.
#[cfg(test)]
#[derive(Default)]
pub struct MemoryData {
    pub data: RunData,
    pub steps: Vec<StepSummary>,
}

/// A place in memory, for tests and for a report that is not kept.
#[cfg(test)]
pub struct Memory(pub std::sync::Arc<Mutex<MemoryData>>);

#[cfg(test)]
impl Sink for Memory {
    fn name(&self) -> String {
        "memory".to_string()
    }

    fn add(&mut self, samples: &[SampleRow], events: &[EventRow]) -> Result<(), String> {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.data.samples.extend_from_slice(samples);
        held.data.events.extend_from_slice(events);
        Ok(())
    }

    fn load(&mut self) -> Result<RunData, String> {
        Ok(self.0.lock().unwrap_or_else(PoisonError::into_inner).data.clone())
    }

    fn write_steps(&mut self, steps: &[StepSummary]) -> Result<(), String> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).steps = steps.to_vec();
        Ok(())
    }
}

/// How the machine asks a node.
pub trait Transport: Sync {
    /// The answer of `azci metrics --jobs <ask>...` on the node.
    fn pull(&self, node: &str, asks: &[Ask]) -> Result<String, String>;
}

/// This machine's own jobs are read from their folders, the others over ssh.
pub struct Mesh<'a> {
    pub store: &'a Store,
}

impl Transport for Mesh<'_> {
    fn pull(&self, node: &str, asks: &[Ask]) -> Result<String, String> {
        if node == LOCAL {
            return Ok(metrics::serve(&self.store.root, asks));
        }
        let target = Node::load(self.store, node)?;
        let mut args = vec!["metrics".to_string(), "--jobs".to_string()];
        args.extend(asks.iter().map(|ask| ask.to_text()));
        // what ssh complains about is not shown: the next call asks again
        let out = target
            .azci(&args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map_err(|e| format!("ssh: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(format!("no answer ({})", out.status))
        }
    }
}

/// One step on one node, as the machine follows it.
#[derive(Clone, Debug, Default)]
struct Tracked {
    step: Option<usize>,
    since: u64,
    head: u64,
    /// The job has ended: what is in its ring is the last.
    ended: bool,
    /// Everything of an ended job has been read.
    done: bool,
}

struct State {
    sinks: Vec<Box<dyn Sink>>,
    jobs: BTreeMap<(String, u64), Tracked>,
    origin_n: u64,
    told: BTreeSet<String>,
    /// Records dropped because they matched a secret.
    dropped: u64,
    /// The bytes that came from each node.
    bytes: BTreeMap<String, u64>,
}

/// The recorder of one run.
pub struct Recorder {
    pub run: String,
    hidden: Vec<String>,
    pull_s: u64,
    state: Mutex<State>,
}

impl Recorder {
    pub fn new(run: &str, sinks: Vec<Box<dyn Sink>>, hidden: Vec<String>, pull_s: u64) -> Recorder {
        Recorder {
            run: run.to_string(),
            hidden,
            pull_s: pull_s.max(1),
            state: Mutex::new(State {
                sinks,
                jobs: BTreeMap::new(),
                origin_n: 0,
                told: BTreeSet::new(),
                dropped: 0,
                bytes: BTreeMap::new(),
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Tells something once: a place that cannot be written, a node that does not answer.
    fn tell(state: &mut State, what: String) {
        if state.told.insert(what.clone()) {
            eprintln!("AzCI: metrics: {what}");
        }
    }

    /// Says what happened to a step, as this machine saw it. `node` is [`ORIGIN`] when no node is involved yet.
    pub fn event(&self, node: &str, step: usize, kind: Kind, value: i64) {
        let mut state = self.lock();
        state.origin_n += 1;
        let row = EventRow {
            node: node.to_string(),
            job: 0,
            step: Some(step),
            n: state.origin_n,
            event: Event { t_ms: now_ms(), kind, value, program: String::new() },
        };
        Recorder::add(&mut state, &[], &[row]);
    }

    /// A step ran with a workaround, or matched one that is not available yet. `value`: 0 same, 1 approximate, 2 not
    /// available. Only the id is kept, and only when it is an id (lowercase letters, digits, dashes) that holds no
    /// secret: anything else is dropped and counted.
    pub fn workaround(&self, node: &str, step: usize, id: &str, value: i64) {
        let mut state = self.lock();
        let plain = !id.is_empty() && id.len() <= 60 && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !plain || self.hidden.iter().any(|h| id.contains(h.as_str())) {
            state.dropped += 1;
            return;
        }
        state.origin_n += 1;
        let row = EventRow {
            node: node.to_string(),
            job: 0,
            step: Some(step),
            n: state.origin_n,
            event: Event { t_ms: now_ms(), kind: Kind::Workaround, value, program: id.to_string() },
        };
        Recorder::add(&mut state, &[], &[row]);
    }

    /// The steps `1..=count` are handed in now.
    pub fn queued(&self, count: usize) {
        for step in 1..=count {
            self.event(ORIGIN, step, Kind::Queued, 0);
        }
    }

    /// A step has a job on a node.
    pub fn bind(&self, node: &str, job: u64, step: usize) {
        let mut state = self.lock();
        let tracked = state.jobs.entry((node.to_string(), job)).or_default();
        tracked.step = Some(step);
    }

    /// The job has ended: the records that are left are read, and then it is done.
    pub fn ended(&self, node: &str, job: u64) {
        let mut state = self.lock();
        state.jobs.entry((node.to_string(), job)).or_default().ended = true;
    }

    /// Takes all that the ring of an ended job of this machine holds, every sample of it: what a node may send in a second is for one that is
    /// asked over the network.
    pub fn read_here(&self, store: &Store, job: u64, step: usize) {
        self.bind(LOCAL, job, step);
        self.ended(LOCAL, job);
        self.ingest(LOCAL, &metrics::serve(&store.root, &[Ask { job, since: 0, every: 1, max_bytes: usize::MAX }]));
    }

    /// What came from a node, in bytes.
    #[cfg(test)]
    pub fn bytes_from(&self, node: &str) -> u64 {
        self.lock().bytes.get(node).copied().unwrap_or(0)
    }

    /// What came from each node, in bytes.
    pub fn pulled(&self) -> Vec<(String, u64)> {
        self.lock().bytes.iter().map(|(node, bytes)| (node.clone(), *bytes)).collect()
    }

    /// Records dropped because they matched a secret.
    pub fn dropped(&self) -> u64 {
        self.lock().dropped
    }

    fn add(state: &mut State, samples: &[SampleRow], events: &[EventRow]) {
        let mut problems = Vec::new();
        for sink in &mut state.sinks {
            if let Err(why) = sink.add(samples, events) {
                problems.push(format!("{}: {why}", sink.name()));
            }
        }
        for problem in problems {
            Recorder::tell(state, problem);
        }
    }

    /// The requests for one node: its steps that are not done, each with its share of what the node may send.
    fn asks_for(&self, state: &State, node: &str) -> Vec<Ask> {
        let open: Vec<(u64, &Tracked)> = state.jobs.iter().filter(|((n, _), t)| n == node && !t.done).map(|((_, job), t)| (*job, t)).collect();
        let count = open.len().max(1);
        let thin = (count * SAMPLE_BYTES_PER_S).div_ceil(BUDGET_BYTES_PER_S).max(1) as u64;
        let share = (BUDGET_BYTES_PER_S * self.pull_s as usize / count).saturating_sub(END_LINE_BYTES).max(256);
        open.into_iter()
            .map(|(job, tracked)| {
                // what has piled up on the node is read thinner, so that it is caught up in a few calls
                let waiting = tracked.head.saturating_sub(tracked.since) as usize * SAMPLE_BYTES_PER_S;
                let catch_up = waiting.div_ceil((share * 2).max(1)) as u64;
                Ask {
                    job,
                    since: tracked.since,
                    every: u32::try_from(thin.max(catch_up).min(MOST_EVERY)).unwrap_or(1),
                    max_bytes: share,
                }
            })
            .collect()
    }

    /// Takes what a node answered. A job whose part of the answer does not end is not taken: the next call
    /// asks again from the number it had. Returns the number of records kept.
    pub fn ingest(&self, node: &str, text: &str) -> usize {
        self.ingest_asked(node, text, None)
    }

    /// [`Recorder::ingest`] for an answer to a question asked when the steps in `ended_then` had ended already: a step that ends
    /// while the answer is on its way is not done with this answer, which may lack its last samples.
    fn ingest_asked(&self, node: &str, text: &str, ended_then: Option<&BTreeSet<(String, u64)>>) -> usize {
        let mut parts: BTreeMap<u64, (Vec<(u64, Record)>, Option<metrics::End>)> = BTreeMap::new();
        let mut dropped = 0;
        for line in text.lines().take(MOST_LINES) {
            let Some((job, rest)) = line.split_once('\t') else { continue };
            let Ok(job) = job.parse::<u64>() else { continue };
            if rest.len() > MOST_LINE_BYTES {
                continue;
            }
            let part = parts.entry(job).or_default();
            if let Some(end) = metrics::parse_end(rest) {
                part.1 = Some(end);
                continue;
            }
            // the scan of the machine that started the run, as on the node
            if !self.hidden.is_empty() && secrets::mask(rest.as_bytes(), &self.hidden) != rest.as_bytes() {
                dropped += 1;
                continue;
            }
            if let Some(record) = metrics::parse_line(rest) {
                part.0.push(record);
            }
        }
        let mut state = self.lock();
        state.dropped += dropped;
        let (mut samples, mut events, mut kept) = (Vec::new(), Vec::new(), 0);
        for (job, (records, end)) in parts {
            let Some(end) = end else { continue };
            let tracked = state.jobs.entry((node.to_string(), job)).or_default();
            let (since, step) = (tracked.since, tracked.step);
            for (n, record) in records {
                if n <= since && n != 0 {
                    continue;
                }
                match record {
                    Record::Sample(sample) => samples.push(SampleRow { node: node.to_string(), job, step, n, sample }),
                    Record::Event(event) => events.push(EventRow { node: node.to_string(), job, step, n, event }),
                    Record::Gap { .. } => {}
                }
                kept += 1;
            }
            tracked.since = tracked.since.max(end.last);
            tracked.head = end.head;
            let ended = ended_then.map_or(tracked.ended, |set| set.contains(&(node.to_string(), job)));
            if ended && !end.more {
                tracked.done = true;
            }
        }
        let received: usize = text.len();
        *state.bytes.entry(node.to_string()).or_default() += received as u64;
        Recorder::add(&mut state, &samples, &events);
        kept
    }

    fn open_nodes(&self) -> (Vec<(String, Vec<Ask>)>, BTreeSet<(String, u64)>) {
        let state = self.lock();
        let nodes: BTreeSet<&String> = state.jobs.iter().filter(|(_, t)| !t.done).map(|((node, _), _)| node).collect();
        let ended: BTreeSet<(String, u64)> = state.jobs.iter().filter(|(_, t)| t.ended).map(|(key, _)| key.clone()).collect();
        (nodes.into_iter().map(|node| (node.clone(), self.asks_for(&state, node))).collect(), ended)
    }

    /// One round: every node that has steps not done is asked, all at once.
    pub fn round(&self, transport: &dyn Transport) -> usize {
        let (plan, ended_then) = self.open_nodes();
        let answers: Vec<(String, Result<String, String>)> = thread::scope(|scope| {
            let handles: Vec<_> = plan
                .iter()
                .map(|(node, asks)| scope.spawn(move || (node.clone(), transport.pull(node, asks))))
                .collect();
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        let mut kept = 0;
        for (node, answer) in answers {
            match answer {
                Ok(text) => kept += self.ingest_asked(&node, &text, Some(&ended_then)),
                Err(why) => {
                    let mut state = self.lock();
                    Recorder::tell(&mut state, format!("node {node}: {why}"));
                }
            }
        }
        kept
    }

    fn all_done(&self) -> bool {
        self.lock().jobs.values().all(|t| t.done)
    }

    /// Asks every `pull_s` seconds until `stop`, then reads what is left of the steps that ended. `sleep` waits;
    /// a test gives one that does not.
    pub fn pump(&self, transport: &dyn Transport, stop: &AtomicBool, sleep: &dyn Fn(Duration)) {
        while !stop.load(Ordering::SeqCst) {
            self.round(transport);
            let mut waited = Duration::ZERO;
            let slice = Duration::from_millis(100);
            while waited < Duration::from_secs(self.pull_s) && !stop.load(Ordering::SeqCst) {
                sleep(slice);
                waited += slice;
            }
        }
        self.drain(transport, sleep);
    }

    fn total_bytes(&self) -> u64 {
        self.lock().bytes.values().sum()
    }

    /// Reads what the ended steps still have on their nodes, no faster than a node may send.
    pub fn drain(&self, transport: &dyn Transport, sleep: &dyn Fn(Duration)) {
        let mut silent = 0;
        for _ in 0..MOST_DRAIN_ROUNDS {
            if self.all_done() {
                return;
            }
            if silent == MOST_SILENT_ROUNDS {
                break;
            }
            let before = self.total_bytes();
            let kept = self.round(transport);
            let received = self.total_bytes().saturating_sub(before);
            // a node that does not answer at all is asked a few times, not for ever
            if kept == 0 && received == 0 {
                silent += 1;
                sleep(Duration::from_secs(1));
            } else {
                silent = 0;
                sleep(Duration::from_millis(received * 1000 / BUDGET_BYTES_PER_S as u64));
            }
        }
        let mut state = self.lock();
        let open = state.jobs.iter().filter(|(_, t)| !t.done).count();
        if open > 0 {
            Recorder::tell(&mut state, format!("{open} steps could not be read to the end: the nodes did not answer"));
        }
    }

    /// Writes the table of the steps into every place and returns the report of the first.
    pub fn finish(&self) -> Option<Report> {
        let mut state = self.lock();
        let mut report = None;
        let mut problems = Vec::new();
        for sink in &mut state.sinks {
            match sink.load() {
                Ok(mut data) => {
                    data.run = self.run.clone();
                    let built = metrics_report::build(&data);
                    if let Err(why) = sink.write_steps(&built.steps) {
                        problems.push(format!("{}: {why}", sink.name()));
                    }
                    if report.is_none() {
                        report = Some(built);
                    }
                }
                Err(why) => problems.push(format!("{}: {why}", sink.name())),
            }
        }
        for problem in problems {
            Recorder::tell(&mut state, problem);
        }
        report
    }
}

/// The folder of the runs: `$AZLIN_CI_RUNS`, else `runs` in the node folder.
pub fn runs_root() -> Result<PathBuf, String> {
    runs_root_in(&|name| std::env::var(name).ok())
}

pub fn runs_root_in(get: &dyn Fn(&str) -> Option<String>) -> Result<PathBuf, String> {
    if let Some(root) = get("AZLIN_CI_RUNS").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(root));
    }
    Ok(crate::nodehome::node_dir_in(get)?.join("runs"))
}

/// A name for a run: `$AZCI_RUN`, else the second it started and the number of this process.
pub fn new_run_id() -> Result<String, String> {
    if let Ok(name) = std::env::var("AZCI_RUN") {
        if valid_run_id(&name) {
            return Ok(name);
        }
        return Err(format!("AZCI_RUN={name:?} is no run name: letters, digits, `.`, `_` and `-`, at most 64"));
    }
    Ok(format!("r{}-{}", now_ms() / 1000, std::process::id()))
}

pub fn valid_run_id(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && !name.starts_with(['.', '-']) && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// The file of a run in the folder of the runs, for the place `here`.
pub fn here_file(run: &str) -> Result<PathBuf, String> {
    Ok(runs_root()?.join(run).join("metrics.sqlite"))
}

/// What the places of `--metrics-to` stand for. A place that is not built, or cannot be opened, is an error:
/// the run does not go on without the numbers it was told to keep.
pub fn open_places(places: &str, run: &str) -> Result<Vec<Box<dyn Sink>>, String> {
    let mut sinks: Vec<Box<dyn Sink>> = Vec::new();
    for place in places.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let file = match place {
            "here" => here_file(run)?,
            "mesh" | "github" | "pages" => return Err(format!("the place {place:?} is not built for metrics yet: here or a folder")),
            _ if place.starts_with("drive:") || place.starts_with("http://") || place.starts_with("https://") => {
                return Err(format!("the place {place:?} is not built for metrics yet: here or a folder"));
            }
            folder => PathBuf::from(folder).join(run).join("metrics.sqlite"),
        };
        sinks.push(open_file(&file, run)?);
    }
    if sinks.is_empty() {
        return Err("--metrics-to names no place".to_string());
    }
    Ok(sinks)
}

#[cfg(feature = "metrics-db")]
fn open_file(file: &std::path::Path, run: &str) -> Result<Box<dyn Sink>, String> {
    let db = crate::metrics_db::Db::open(file)?;
    db.set_meta("run", run)?;
    Ok(Box::new(db))
}

#[cfg(not(feature = "metrics-db"))]
fn open_file(file: &std::path::Path, _run: &str) -> Result<Box<dyn Sink>, String> {
    Err(format!("{}: this AzCI was built without the metrics database (feature metrics-db)", file.display()))
}

#[cfg(test)]
#[path = "metrics_flow_test.rs"]
mod tests;

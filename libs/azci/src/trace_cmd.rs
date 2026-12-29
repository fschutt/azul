//! Traces of steps, and what speculation would have made of them (compute design 12.7, measure first).
//!
//! `azci trace record <steps.txt> --out D` runs the lines of a file one after another in guests, each on the workspace the
//! earlier ones left, with Wasmer's syscall trace on. For each step it keeps the paths opened, asked about and listed, how many
//! times the step asked for the time and for random values, the files it wrote (the folder before and after), its seconds and the
//! size of the trace. With `--overhead` each step also runs once without the trace, on the same files, to tell what tracing costs.
//!
//! `azci trace replay D` takes such a record and lays out, offline, what `split --speculate` would have done with it: every
//! step starts early on the files of the start, a step stands if no earlier step wrote what it looked at, else it runs again
//! after the earlier ones. It says the seconds of each schedule, the steps that run again and why, and the minutes gained.
//! No step is run by `replay`.
//!
//! What the record holds: paths, names of calls and counts. Never what a file holds, what a program was given (its words and its
//! environment) or what it wrote. A path that looks like a secret (a key file, `.env`, a token file) is only counted. The raw
//! log of Wasmer is read once, is at most `most_trace_bytes()` and is deleted when it has been read. A step whose trace was cut is
//! not used for a schedule: the replay runs it alone and says so.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use crate::{
    clock::seconds,
    job::{Spec, Status, Store},
    runner, secrets,
    shell::Shell,
    speculate::{conflict, most_trace_bytes, Change, Reads},
    split, static_reading, stepwise, tool_use,
};

/// The format of the record. A reader refuses another number.
pub const FORMAT: u64 = 1;
/// A set longer than this is cut, and the record says so.
const MOST_PATHS: usize = 100_000;
/// More steps than this are not recorded.
const MOST_STEPS: usize = 500;
/// The file of a record.
const FILE: &str = "trace.json";

/// One step as the record has it.
#[derive(Clone, Debug, Default)]
pub struct StepTrace {
    pub n: usize,
    pub command: String,
    pub passed: bool,
    pub wall_ms: u64,
    /// The same step without the trace, on the same files, when asked for.
    pub plain_ms: Option<u64>,
    pub trace_bytes: u64,
    /// Milliseconds spent reading the trace of the step after it ended.
    pub parse_ms: u64,
    pub reads: Reads,
    pub writes: BTreeMap<String, Change>,
    /// A set was cut: the trace is then not used for a schedule.
    pub capped: bool,
    /// The raw trace was cut at the cap: it is not used for a schedule.
    pub cut: bool,
    /// Paths that look like secrets: they are in the record as a count, not as names.
    pub hidden_reads: usize,
    pub hidden_writes: usize,
}

impl StepTrace {
    /// Calls of one kind in the trace.
    pub fn calls(&self, name: &str) -> u64 {
        self.reads.calls.get(name).copied().unwrap_or(0)
    }

    /// The step asked for the time or for random values.
    pub fn reads_time_or_random(&self) -> bool {
        self.nondeterministic(0)
    }

    /// The step asked for the time, or for random values more than `over` times (python asks a few times when it starts, for the
    /// seed of its hashes). Wasmer does not log the clock calls, so in a trace of it only the random values show.
    pub fn nondeterministic(&self, over: u64) -> bool {
        self.calls("clock_time_get") > 0 || self.calls("random_get") > over
    }

    /// What the trace says of this step cannot be trusted: it was cut, a set was cut, or there is none.
    pub fn blind(&self) -> bool {
        self.cut || self.capped || self.reads.lines == 0
    }
}

// ---------------------------------------------------------------------------------------------------------------
// what a record may hold

/// Files whose names say what is in them.
const SECRET_NAMES: &[&str] = &[".netrc", ".npmrc", ".pypirc", ".git-credentials", ".pgpass", ".htpasswd", ".env"];
const SECRET_EXTENSIONS: &[&str] = &["pem", "key", "p12", "pfx", "jks", "keystore", "kdbx", "gpg", "p8", "ppk", "token"];
const SECRET_FOLDERS: &[&str] = &[".ssh", ".gnupg", ".aws", ".kube", ".docker"];
/// Words in a name that mark a secret (not in the name of a source file: `secrets.rs` is code).
const SECRET_PARTS: &[&str] = &[
    "secret", "password", "passwd", "credential", "apikey", "api_key", "api-key", "private_key", "private-key", "access_key", "id_rsa",
    "id_ed25519", "id_ecdsa", "id_dsa", "token",
];
const SOURCE_EXTENSIONS: &[&str] = &["rs", "c", "h", "cc", "cpp", "hpp", "py", "js", "ts", "go", "java", "kt", "swift", "md", "html", "css"];

/// A path that looks like it holds or leads to a secret.
pub fn looks_secret(path: &str) -> bool {
    let parts: Vec<String> = path.split('/').filter(|p| !p.is_empty()).map(str::to_ascii_lowercase).collect();
    let last = parts.len().saturating_sub(1);
    parts.iter().enumerate().any(|(at, part)| {
        let extension = part.rsplit_once('.').map(|(_, e)| e).filter(|_| !part.starts_with('.') || part.matches('.').count() > 1);
        if SECRET_FOLDERS.contains(&part.as_str()) || SECRET_NAMES.contains(&part.as_str()) || part.starts_with(".env.") {
            return true;
        }
        if at == last && extension.is_some_and(|e| SECRET_EXTENSIONS.contains(&e)) {
            return true;
        }
        let source = at == last && extension.is_some_and(|e| SOURCE_EXTENSIONS.contains(&e));
        !source && SECRET_PARTS.iter().any(|w| part.contains(w))
    })
}

/// The part of a set that may be named, and how many were left out.
fn visible(set: &BTreeSet<String>) -> (Vec<&String>, usize) {
    let shown: Vec<&String> = set.iter().filter(|p| !looks_secret(p)).collect();
    let hidden = set.len() - shown.len();
    (shown, hidden)
}

/// What the record keeps of a command: the program and the file it runs. The other words may hold values.
pub fn label_of(command: &str) -> String {
    let plain = |w: &str| !w.starts_with('-') && !w.chars().any(|c| matches!(c, '=' | '\'' | '"' | '$' | '`' | '\\' | ';' | '|' | '&' | '<' | '>'));
    let mut words = command.split_whitespace().skip_while(|w| w.contains('='));
    let mut label = words.next().filter(|w| plain(w)).unwrap_or("step").to_string();
    if let Some(next) = words.next().filter(|w| plain(w)) {
        label.push(' ');
        label.push_str(next);
    }
    if looks_secret(&label) || label.chars().count() > 80 {
        return "step".to_string();
    }
    label
}

fn change_key(change: Change) -> &'static str {
    match change {
        Change::Added => "added",
        Change::Modified => "modified",
        Change::Removed => "removed",
    }
}

fn change_of(key: &str) -> Option<Change> {
    [Change::Added, Change::Modified, Change::Removed].into_iter().find(|c| change_key(*c) == key)
}

fn list(set: &BTreeSet<String>, capped: &mut bool) -> Value {
    let (shown, _) = visible(set);
    if shown.len() > MOST_PATHS {
        *capped = true;
    }
    Value::Array(shown.into_iter().take(MOST_PATHS).map(|p| Value::String(p.clone())).collect())
}

pub fn step_json(step: &StepTrace) -> Value {
    let mut capped = step.capped;
    let reads = &step.reads;
    let paths = list(&reads.paths, &mut capped);
    let names = list(&reads.names, &mut capped);
    let listed = list(&reads.listed, &mut capped);
    let opened = list(&reads.opened, &mut capped);
    let stated = list(&reads.stated, &mut capped);
    let hidden_reads = step.hidden_reads + visible(&reads.paths).1 + visible(&reads.names).1 + visible(&reads.listed).1;
    let shown_writes: Vec<(&String, &Change)> = step.writes.iter().filter(|(p, _)| !looks_secret(p)).collect();
    let hidden_writes = step.hidden_writes + step.writes.len() - shown_writes.len();
    if shown_writes.len() > MOST_PATHS {
        capped = true;
    }
    let writes: serde_json::Map<String, Value> =
        shown_writes.into_iter().take(MOST_PATHS).map(|(p, c)| (p.clone(), Value::String(change_key(*c).to_string()))).collect();
    json!({
        "n": step.n,
        "command": label_of(&step.command),
        "passed": step.passed,
        "wall_ms": step.wall_ms,
        "plain_ms": step.plain_ms,
        "trace_lines": reads.lines,
        "trace_bytes": step.trace_bytes,
        "parse_ms": step.parse_ms,
        "calls": reads.calls,
        "paths": paths,
        "names": names,
        "listed": listed,
        "opened": opened,
        "stated": stated,
        "writes": writes,
        "hidden_reads": hidden_reads,
        "hidden_writes": hidden_writes,
        "capped": capped,
        "cut": step.cut || reads.cut,
    })
}

fn set_of(value: &Value, key: &str) -> BTreeSet<String> {
    value[key].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect()
}

pub fn step_from_json(value: &Value) -> Result<StepTrace, String> {
    let n = value["n"].as_u64().ok_or("a step has no number")? as usize;
    let mut reads = Reads {
        lines: value["trace_lines"].as_u64().unwrap_or(0),
        paths: set_of(value, "paths"),
        names: set_of(value, "names"),
        listed: set_of(value, "listed"),
        opened: set_of(value, "opened"),
        stated: set_of(value, "stated"),
        ..Reads::default()
    };
    for (name, count) in value["calls"].as_object().into_iter().flatten() {
        reads.calls.insert(name.clone(), count.as_u64().unwrap_or(0));
    }
    let mut writes = BTreeMap::new();
    for (path, change) in value["writes"].as_object().into_iter().flatten() {
        let change = change.as_str().and_then(change_of).ok_or_else(|| format!("step {n}: {path}: not a change"))?;
        writes.insert(path.clone(), change);
    }
    Ok(StepTrace {
        n,
        command: value["command"].as_str().unwrap_or("").to_string(),
        passed: value["passed"].as_bool().unwrap_or(false),
        wall_ms: value["wall_ms"].as_u64().ok_or_else(|| format!("step {n} has no seconds"))?,
        plain_ms: value["plain_ms"].as_u64(),
        trace_bytes: value["trace_bytes"].as_u64().unwrap_or(0),
        parse_ms: value["parse_ms"].as_u64().unwrap_or(0),
        reads,
        writes,
        capped: value["capped"].as_bool().unwrap_or(false),
        cut: value["cut"].as_bool().unwrap_or(false),
        hidden_reads: value["hidden_reads"].as_u64().unwrap_or(0) as usize,
        hidden_writes: value["hidden_writes"].as_u64().unwrap_or(0) as usize,
    })
}

pub fn record_json(steps: &[StepTrace]) -> Value {
    json!({ "format": FORMAT, "steps": steps.iter().map(step_json).collect::<Vec<_>>() })
}

pub fn read_record(text: &str) -> Result<Vec<StepTrace>, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| format!("not a record of traces: {e}"))?;
    match value["format"].as_u64() {
        Some(FORMAT) => {}
        other => return Err(format!("the record has format {other:?}, this AzCI reads format {FORMAT}")),
    }
    let list = value["steps"].as_array().ok_or("the record has no steps")?;
    if list.len() > MOST_STEPS {
        return Err(format!("the record has more than {MOST_STEPS} steps"));
    }
    list.iter().map(step_from_json).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// the replay

/// What the replay made of one step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum How {
    /// It ran early on the files of the start and stood.
    Once,
    /// It ran early, an earlier step wrote what it looked at, and it ran again: the path and the step that wrote it.
    Again { path: String, by: usize },
    /// It asks for the time or for random values: it was not run early.
    Alone,
    /// Its trace was cut, a set of it was cut or there is none: it is not used, and the step was not run early.
    NoTrace,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub n: usize,
    /// When the step that stands began, and when it was committed, in milliseconds from the start.
    pub start_ms: u64,
    pub commit_ms: u64,
    pub how: How,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Schedule {
    pub placed: Vec<Placed>,
    pub serial_ms: u64,
    pub wall_ms: u64,
}

impl Schedule {
    pub fn again(&self) -> usize {
        self.placed.iter().filter(|p| matches!(p.how, How::Again { .. })).count()
    }

    pub fn alone(&self) -> usize {
        self.placed.iter().filter(|p| p.how == How::Alone).count()
    }

    pub fn no_trace(&self) -> usize {
        self.placed.iter().filter(|p| p.how == How::NoTrace).count()
    }

    pub fn once(&self) -> usize {
        self.placed.iter().filter(|p| p.how == How::Once).count()
    }

    pub fn gained_ms(&self) -> i64 {
        self.serial_ms as i64 - self.wall_ms as i64
    }
}

/// How the replay lays out the steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules {
    /// Steps running together at most.
    pub slots: usize,
    /// A step may start only when the step this many places before it has been committed.
    pub ahead: usize,
    /// A step that asks for the time or for more than this many random values is not run early. `None`: all may run early.
    pub random_over: Option<u64>,
}

/// Which earlier step wrote the path, for the line of a step that runs again.
fn writer_of(steps: &[StepTrace], before: usize, path: &str) -> usize {
    steps[..before].iter().rev().find(|s| s.writes.contains_key(path)).map_or(0, |s| s.n)
}

/// What speculation would have found, offline. The steps are in the order of the file; `wall_ms` of each is what it took on
/// its own, on the files the earlier ones left. Steps that run together do not slow each other down here: the cores of a
/// machine do that, and the replay has no number for it.
pub fn replay(steps: &[StepTrace], rules: Rules) -> Schedule {
    let slots = rules.slots.max(1);
    let ahead = rules.ahead.max(1);
    let mut free_at: Vec<u64> = vec![0; slots.min(steps.len().max(1))];
    let mut commit: Vec<u64> = Vec::with_capacity(steps.len());
    let mut written: BTreeMap<String, Change> = BTreeMap::new();
    let mut placed = Vec::new();
    for (i, step) in steps.iter().enumerate() {
        let after_previous = commit.last().copied().unwrap_or(0);
        let window = if i >= ahead { commit[i - ahead] } else { 0 };
        let duration = step.wall_ms;
        if step.blind() || rules.random_over.is_some_and(|over| step.nondeterministic(over)) {
            // not run early: it starts when the step before it is committed
            let end = after_previous + duration;
            let how = if step.blind() { How::NoTrace } else { How::Alone };
            placed.push(Placed { n: step.n, start_ms: after_previous, commit_ms: end, how });
            commit.push(end);
        } else {
            // the slot that is free first
            let (slot, free) = free_at.iter().copied().enumerate().min_by_key(|(_, t)| *t).unwrap_or((0, 0));
            let start = free.max(window);
            let finished = start + duration;
            free_at[slot] = finished;
            match conflict(&step.reads, &written) {
                None => {
                    let end = after_previous.max(finished);
                    placed.push(Placed { n: step.n, start_ms: start, commit_ms: end, how: How::Once });
                    commit.push(end);
                }
                Some(path) => {
                    // it is known when the early run has ended; the run that stands begins after the steps before it
                    let again_start = after_previous.max(finished);
                    let end = again_start + duration;
                    let by = writer_of(steps, i, &path);
                    placed.push(Placed { n: step.n, start_ms: again_start, commit_ms: end, how: How::Again { path, by } });
                    commit.push(end);
                }
            }
        }
        for (path, change) in &step.writes {
            let known = written.entry(path.clone()).or_insert(*change);
            if *change != Change::Modified {
                *known = *change;
            }
        }
    }
    Schedule { serial_ms: steps.iter().map(|s| s.wall_ms).sum(), wall_ms: commit.last().copied().unwrap_or(0), placed }
}

fn short(text: &str) -> String {
    crate::textfmt::cut(&text.split_whitespace().collect::<Vec<_>>().join(" "), 70)
}

/// The steps without the paths that contain one of `ignore`: a cache a program writes and reads (`__pycache__`) is not a
/// dependency between steps. Counts how many paths were dropped.
pub fn without(steps: &[StepTrace], ignore: &[String]) -> (Vec<StepTrace>, usize) {
    let hit = |p: &str| ignore.iter().any(|i| !i.is_empty() && p.contains(i.as_str()));
    let kept = |set: &BTreeSet<String>| -> (BTreeSet<String>, usize) {
        let kept: BTreeSet<String> = set.iter().filter(|p| !hit(p)).cloned().collect();
        let dropped = set.len() - kept.len();
        (kept, dropped)
    };
    let mut dropped = 0usize;
    let mut out = Vec::with_capacity(steps.len());
    for s in steps {
        let (paths, a) = kept(&s.reads.paths);
        let (names, b) = kept(&s.reads.names);
        let (listed, c) = kept(&s.reads.listed);
        let reads = Reads {
            lines: s.reads.lines,
            paths,
            names,
            listed,
            calls: s.reads.calls.clone(),
            opened: kept(&s.reads.opened).0,
            stated: kept(&s.reads.stated).0,
            cut: s.reads.cut,
        };
        let writes: BTreeMap<String, Change> = s.writes.iter().filter(|(p, _)| !hit(p)).map(|(p, c)| (p.clone(), *c)).collect();
        dropped += a + b + c + (s.writes.len() - writes.len());
        out.push(StepTrace {
            n: s.n,
            command: s.command.clone(),
            passed: s.passed,
            wall_ms: s.wall_ms,
            plain_ms: s.plain_ms,
            trace_bytes: s.trace_bytes,
            parse_ms: s.parse_ms,
            reads,
            writes,
            capped: s.capped,
            cut: s.cut,
            hidden_reads: s.hidden_reads,
            hidden_writes: s.hidden_writes,
        });
    }
    (out, dropped)
}

/// The seconds a step counts for when no earlier timing is known.
const STATIC_MS: u64 = 1000;

/// The steps as their scripts alone say: what each reads and writes (`static_reading`), with the seconds of an earlier run by
/// place, else one second each. A step with a command that is not known has no reads to trust and runs alone.
pub fn static_steps(lines: &[String], root: &Path, times: &[u64]) -> Vec<StepTrace> {
    lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let fx = static_reading::reading(line, Shell::Bash, root);
            let mut step = StepTrace { n: i + 1, command: line.clone(), passed: true, wall_ms: times.get(i).copied().unwrap_or(STATIC_MS), ..StepTrace::default() };
            step.reads.lines = u64::from(fx.opaque.is_empty());
            // a step looks at what it writes too: two steps that write one folder do not run together
            step.reads.paths = fx.reads.union(&fx.writes).cloned().collect();
            step.writes = fx.writes.into_iter().map(|p| (p, Change::Added)).collect();
            step
        })
        .collect()
}

/// The seconds of each line of a steps file from the report of a job: the line `bash dir/job.<n>.sh` takes what step `n` took.
pub fn times_from_report(lines: &[String], report: &Value) -> Vec<u64> {
    let by_number: BTreeMap<u64, u64> =
        report["steps"].as_array().into_iter().flatten().filter_map(|s| Some((s["n"].as_u64()?, s["ms"].as_u64()?))).collect();
    lines
        .iter()
        .map(|line| {
            let number = line.rsplit('/').next().and_then(|file| file.strip_suffix(".sh")).and_then(|name| name.rsplit('.').next()).and_then(|n| n.parse::<u64>().ok());
            number.and_then(|n| by_number.get(&n).copied()).unwrap_or(STATIC_MS)
        })
        .collect()
}

/// The steps that run again under the rules, by number.
fn again_of(steps: &[StepTrace], rules: Rules) -> BTreeSet<usize> {
    replay(steps, rules).placed.iter().filter(|p| matches!(p.how, How::Again { .. })).map(|p| p.n).collect()
}

/// What the reading of the scripts finds set against what the trace found: the steps that run again in both, only in the
/// reading, only in the trace.
pub fn compare_again(read: &[StepTrace], traced: &[StepTrace], rules: Rules) -> (Vec<usize>, Vec<usize>, Vec<usize>) {
    let (a, b) = (again_of(read, rules), again_of(traced, rules));
    (a.intersection(&b).copied().collect(), a.difference(&b).copied().collect(), b.difference(&a).copied().collect())
}

/// The seconds of all steps with the trace and without it, when every step was run both ways.
pub fn overhead(steps: &[StepTrace]) -> Option<(u64, u64)> {
    if steps.is_empty() || steps.iter().any(|s| s.plain_ms.is_none()) {
        return None;
    }
    Some((steps.iter().map(|s| s.wall_ms).sum(), steps.iter().filter_map(|s| s.plain_ms).sum()))
}

/// The text of `trace replay`.
pub fn replay_text(steps: &[StepTrace], configs: &[Rules]) -> String {
    let mut out = String::new();
    let serial: u64 = steps.iter().map(|s| s.wall_ms).sum();
    let timed = steps.iter().filter(|s| s.reads_time_or_random()).count();
    let blind = steps.iter().filter(|s| s.blind()).count();
    let hidden: usize = steps.iter().map(|s| s.hidden_reads + s.hidden_writes).sum();
    out.push_str(&format!(
        "{} steps, {} serial, {} of them ask for the time or random values{}{}\n\n",
        steps.len(),
        seconds(serial),
        timed,
        if blind > 0 { format!(", {blind} with a cut or missing trace (not used: each runs alone)") } else { String::new() },
        if hidden > 0 { format!(", {hidden} paths that look like secrets are only counted (the replay cannot see a conflict through them)") } else { String::new() }
    ));
    if let Some((traced, plain)) = overhead(steps) {
        let more = if plain > 0 { (traced as f64 - plain as f64) * 100.0 / plain as f64 } else { 0.0 };
        out.push_str(&format!("the trace costs: {} with it, {} without it ({:+.1} percent), {} bytes of trace, {} to read it\n\n", seconds(traced), seconds(plain), more, steps.iter().map(|s| s.trace_bytes).sum::<u64>(), seconds(steps.iter().map(|s| s.parse_ms).sum::<u64>())));
    }
    out.push_str("step  seconds  opened  stated  listed  wrote  time  random  command\n");
    for s in steps {
        out.push_str(&format!(
            "{:>4}  {:>7}  {:>6}  {:>6}  {:>6}  {:>5}  {:>4}  {:>6}  {}\n",
            s.n,
            seconds(s.wall_ms),
            s.reads.opened.len(),
            s.reads.stated.len(),
            s.reads.listed.len(),
            s.writes.len(),
            s.calls("clock_time_get"),
            s.calls("random_get"),
            short(&s.command)
        ));
    }
    out.push('\n');
    out.push_str("slots  ahead  random      once  again  alone  no trace  wall      gained\n");
    for rules in configs {
        let plan = replay(steps, *rules);
        let gained = plan.gained_ms();
        out.push_str(&format!(
            "{:>5}  {:>5}  {:<10}  {:>4}  {:>5}  {:>5}  {:>8}  {:>8}  {}{}\n",
            rules.slots,
            rules.ahead,
            rules.random_over.map_or("ignored".to_string(), |n| format!("random>{n}")),
            plan.once(),
            plan.again(),
            plan.alone(),
            plan.no_trace(),
            seconds(plan.wall_ms),
            if gained < 0 { "-" } else { "" },
            seconds(gained.unsigned_abs())
        ));
    }
    if let Some(rules) = configs.first() {
        let plan = replay(steps, *rules);
        out.push_str(&format!("\nthe schedule of the first line (slots {}, ahead {}):\n", rules.slots, rules.ahead));
        for p in &plan.placed {
            let how = match &p.how {
                How::Once => "stands".to_string(),
                How::Again { path, by } => format!("again: step {by} wrote {path}"),
                How::Alone => "alone: it asks for the time or for many random values".to_string(),
                How::NoTrace => "alone: its trace is cut or missing, or its commands are not read".to_string(),
            };
            out.push_str(&format!("  step {:>3}: {:>7} to {:>7}  {how}\n", p.n, seconds(p.start_ms), seconds(p.commit_ms)));
        }
    }
    out
}

fn replay_json(steps: &[StepTrace], configs: &[Rules]) -> Value {
    let rows: Vec<Value> = configs
        .iter()
        .map(|rules| {
            let plan = replay(steps, *rules);
            json!({
                "slots": rules.slots,
                "ahead": rules.ahead,
                "random_over": rules.random_over,
                "once": plan.once(),
                "again": plan.again(),
                "alone": plan.alone(),
                "no_trace": plan.no_trace(),
                "serial_ms": plan.serial_ms,
                "wall_ms": plan.wall_ms,
                "gained_ms": plan.gained_ms(),
                "steps": plan.placed.iter().map(|p| json!({
                    "n": p.n,
                    "start_ms": p.start_ms,
                    "commit_ms": p.commit_ms,
                    "how": match &p.how { How::Once => "once", How::Again { .. } => "again", How::Alone => "alone", How::NoTrace => "no_trace" },
                    "path": match &p.how { How::Again { path, .. } => Value::String(path.clone()), _ => Value::Null },
                    "by": match &p.how { How::Again { by, .. } => Value::from(*by), _ => Value::Null },
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    let costs = overhead(steps).map(|(traced, plain)| json!({ "traced_ms": traced, "plain_ms": plain }));
    json!({ "steps": steps.len(), "trace_cost": costs, "configs": rows })
}

/// The schedules `replay` prints: all at once as `split --speculate` starts them, and four at a time four steps ahead as
/// the design of the mode says, each with the time rule off and on.
pub fn default_configs(steps: usize) -> Vec<Rules> {
    let all = steps.max(1);
    vec![
        Rules { slots: all, ahead: all, random_over: None },
        Rules { slots: all, ahead: all, random_over: Some(0) },
        Rules { slots: all, ahead: all, random_over: Some(8) },
        Rules { slots: 4, ahead: 4, random_over: None },
        Rules { slots: 4, ahead: 4, random_over: Some(8) },
        Rules { slots: 2, ahead: 2, random_over: None },
    ]
}

// ---------------------------------------------------------------------------------------------------------------
// the commands

const USAGE: &str = "usage: azci trace VERB (`azci trace --help` lists the verbs)";

pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    match args.split_first() {
        Some((verb, rest)) if verb == "record" => record(store, rest),
        Some((verb, rest)) if verb == "replay" => replay_command(rest),
        Some((verb, rest)) if verb == "static" => static_command(rest),
        _ => Err(USAGE.to_string()),
    }
}

fn record(store: &Store, args: &[String]) -> Result<u8, String> {
    let (mut file, mut out, mut overhead) = (None, None, false);
    let mut like = Spec::default();
    let mut tool_names = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--out" => out = Some(PathBuf::from(it.next().ok_or(USAGE)?)),
            "--overhead" => overhead = true,
            "--use" => like.packages.push(crate::package::Package::named(it.next().ok_or(USAGE)?)?),
            "--tool" => tool_names.push(it.next().ok_or(USAGE)?.clone()),
            "--engine" => like.engine = crate::job::Engine::parse(it.next().ok_or(USAGE)?)?,
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            other if file.is_none() => file = Some(other.to_string()),
            _ => return Err(USAGE.to_string()),
        }
    }
    let (Some(file), Some(out)) = (file, out) else { return Err(USAGE.to_string()) };
    let text = fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?;
    let steps = split::parse_steps(&text);
    if steps.is_empty() {
        return Err(format!("{file} has no steps"));
    }
    if steps.len() > MOST_STEPS {
        return Err(format!("{file} has more than {MOST_STEPS} steps"));
    }
    if steps.iter().any(|s| s.starts_with('@')) {
        return Err("trace record does not take lines that start with @".to_string());
    }
    // before the first step: a record that has no place to go would be lost with all its steps
    let place = || crate::step_place::named_here(&out).and_then(|()| fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))).map_err(|why| format!("--out {why}"));
    place()?;
    let wasmer = runner::announced(store)?;
    let checkout = runner::checkout_root()?;
    crate::github::add(&mut like.variables, &checkout);
    like.tools = tool_use::fetch_for_job(store, &tool_names, &mut secrets::Wanted::default())?;
    runner::warm_up(store, &*crate::engine::select_for(like.engine, &like.tools, wasmer)?, &like)?;
    steps.iter().try_for_each(|step| crate::rights::admit(crate::rights::Asked::By(crate::rights::Origin::Here), step))?;
    let work = stepwise::Workspace::new(store, &checkout, &like, "trace record")?;
    let records = record_steps(store, &work, &steps, &like, overhead)?;
    work.finish(if records.iter().all(|s| s.passed) { Status::Passed } else { Status::Failed });
    // and once more: the steps took their time
    place()?;
    let path = out.join(FILE);
    let text = serde_json::to_string(&record_json(&records)).map_err(|e| e.to_string())?;
    crate::step_place::write_to(&path, &text)?;
    crate::say(&format!("{} steps recorded in {}", records.len(), path.display()));
    Ok(0)
}

/// The steps one after another with the trace on.
fn record_steps(store: &Store, work: &stepwise::Workspace, steps: &[String], like: &Spec, overhead: bool) -> Result<Vec<StepTrace>, String> {
    // the first guest of a run is slower than the others: one that does nothing pays for it
    if overhead {
        let nothing = Spec { command: "true".to_string(), ..like.clone() };
        let job = runner::prepare(store, &nothing, crate::rights::Asked::Judged, |_| Ok(()))?;
        runner::launch(store, &job, &[])?;
        runner::wait(&job);
    }
    let mut records = Vec::new();
    for (index, command) in steps.iter().enumerate() {
        let plain_ms = if overhead { Some(work.run_step_apart(store, command, like)?.wall_ms) } else { None };
        let run = work.run_step(store, command, like, true)?;
        crate::say(&format!(
            "step {}: {} in {}, {} lines of trace ({} bytes), {} paths opened, {} written{}{}",
            index + 1,
            run.state.describe(),
            seconds(run.wall_ms),
            run.reads.lines,
            run.trace_bytes,
            run.reads.opened.len(),
            run.writes.len(),
            plain_ms.map_or(String::new(), |p| format!(", {} without the trace", seconds(p))),
            if run.reads.cut { format!(", the trace was cut at {}: it is not used for a schedule", crate::textfmt::size(most_trace_bytes())) } else { String::new() }
        ));
        records.push(StepTrace {
            n: index + 1,
            command: command.clone(),
            passed: run.passed,
            wall_ms: run.wall_ms,
            plain_ms,
            trace_bytes: run.trace_bytes,
            parse_ms: run.parse_ms,
            reads: run.reads,
            writes: run.writes,
            capped: false,
            cut: false,
            hidden_reads: 0,
            hidden_writes: 0,
        });
    }
    Ok(records)
}

/// `trace static <steps.txt> [--times <folder|trace.json>] [-j N] [--ahead N] [--ignore TEXT]... [--json]`: the replay of
/// steps that are read from their scripts, without running anything. With `--times` the seconds come from an earlier record, and
/// the reading is set against what that record's trace found.
fn static_command(args: &[String]) -> Result<u8, String> {
    const STATIC_USAGE: &str = "usage: azci trace static <steps.txt> [--times <folder|trace.json>] [-j N] [--ahead N] [--ignore TEXT]... [--json]";
    let (mut file, mut times, mut slots, mut ahead, mut as_json) = (None, None, None, None, false);
    let mut ignore: Vec<String> = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--times" => times = Some(it.next().ok_or(STATIC_USAGE)?.clone()),
            "-j" => slots = Some(it.next().and_then(|n| n.parse::<usize>().ok()).filter(|n| *n > 0).ok_or(STATIC_USAGE)?),
            "--ahead" => ahead = Some(it.next().and_then(|n| n.parse::<usize>().ok()).filter(|n| *n > 0).ok_or(STATIC_USAGE)?),
            "--ignore" => ignore.push(it.next().ok_or(STATIC_USAGE)?.clone()),
            "--json" => as_json = true,
            other if other.starts_with('-') => return Err(format!("unknown option {other}")),
            other if file.is_none() => file = Some(other.to_string()),
            _ => return Err(STATIC_USAGE.to_string()),
        }
    }
    let file = file.ok_or(STATIC_USAGE)?;
    let text = fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?;
    let lines = split::parse_steps(&text);
    if lines.is_empty() || lines.len() > MOST_STEPS {
        return Err(format!("{file} has no steps, or more than {MOST_STEPS}"));
    }
    // the seconds: from a record of traces (by place), or from the report of `azci job --json-to` (by the number in the name of
    // the script, `job.<n>.sh`)
    let (mut traced, mut seconds_of): (Option<Vec<StepTrace>>, Vec<u64>) = (None, Vec::new());
    if let Some(place) = &times {
        let path = if Path::new(place).is_dir() { Path::new(place).join(FILE) } else { PathBuf::from(place) };
        let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let value: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        if value.get("format").is_some() {
            let record = read_record(&text)?;
            seconds_of = record.iter().map(|s| s.wall_ms).collect();
            traced = Some(record);
        } else {
            seconds_of = times_from_report(&lines, &value);
        }
    }
    let root = runner::checkout_root().unwrap_or_else(|_| PathBuf::from("."));
    let mut read = static_steps(&lines, &root, &seconds_of);
    if !ignore.is_empty() {
        read = without(&read, &ignore).0;
        traced = traced.map(|t| without(&t, &ignore).0);
    }
    let opaque = read.iter().filter(|s| s.reads.lines == 0).count();
    crate::say(&format!("{} steps read from their scripts alone, nothing was run; {opaque} have a command that is not known and run alone", read.len()));
    let slots = slots.unwrap_or(read.len().max(1));
    let rules = Rules { slots, ahead: ahead.unwrap_or(slots), random_over: None };
    if as_json {
        crate::say(&serde_json::to_string_pretty(&replay_json(&read, &[rules])).map_err(|e| e.to_string())?);
    } else {
        crate::say(replay_text(&read, &[rules]).trim_end());
    }
    if let Some(traced) = &traced {
        let (both, only_read, only_trace) = compare_again(&read, traced, rules);
        let list = |v: &[usize]| if v.is_empty() { "none".to_string() } else { v.iter().map(usize::to_string).collect::<Vec<_>>().join(", ") };
        crate::say(&format!(
            "\nsteps that run again, the scripts against the trace: both find {} ({}); only the scripts {} ({}); only the trace {} ({})",
            both.len(),
            list(&both),
            only_read.len(),
            list(&only_read),
            only_trace.len(),
            list(&only_trace)
        ));
        let (a, b) = (replay(&read, rules), replay(traced, rules));
        crate::say(&format!("wall of the schedule: {} from the scripts, {} from the trace", seconds(a.wall_ms), seconds(b.wall_ms)));
    }
    Ok(0)
}

fn replay_command(args: &[String]) -> Result<u8, String> {
    let (mut place, mut slots, mut ahead, mut as_json) = (None, None, None, false);
    let mut ignore: Vec<String> = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-j" => slots = Some(it.next().and_then(|n| n.parse::<usize>().ok()).filter(|n| *n > 0).ok_or(USAGE)?),
            "--ahead" => ahead = Some(it.next().and_then(|n| n.parse::<usize>().ok()).filter(|n| *n > 0).ok_or(USAGE)?),
            "--json" => as_json = true,
            "--ignore" => ignore.push(it.next().ok_or(USAGE)?.clone()),
            other if other.starts_with('-') => return Err(format!("unknown option {other}")),
            other if place.is_none() => place = Some(other.to_string()),
            _ => return Err(USAGE.to_string()),
        }
    }
    let place = place.ok_or(USAGE)?;
    let path = if Path::new(&place).is_dir() { Path::new(&place).join(FILE) } else { PathBuf::from(&place) };
    let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let steps = read_record(&text)?;
    let (steps, dropped) = if ignore.is_empty() { (steps, 0) } else { without(&steps, &ignore) };
    if !ignore.is_empty() {
        crate::say(&format!("ignoring the paths that contain {}: {dropped} dropped from the reads and writes", ignore.join(" or ")));
    }
    let configs = match (slots, ahead) {
        (None, None) => default_configs(steps.len()),
        (s, a) => {
            let slots = s.unwrap_or(steps.len().max(1));
            let ahead = a.unwrap_or(slots);
            vec![Rules { slots, ahead, random_over: None }, Rules { slots, ahead, random_over: Some(0) }, Rules { slots, ahead, random_over: Some(8) }]
        }
    };
    if as_json {
        crate::say(&serde_json::to_string_pretty(&replay_json(&steps, &configs)).map_err(|e| e.to_string())?);
    } else {
        crate::say(replay_text(&steps, &configs).trim_end());
    }
    Ok(0)
}

#[cfg(test)]
#[path = "trace_cmd_test.rs"]
mod tests;

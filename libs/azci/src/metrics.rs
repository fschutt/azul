//! What a node reports of its steps: numbers and ids, about once a second for each running step, and
//! events at the start, the end and the waits of a step. The supervisor of a job runs a sampler; the
//! records go into a ring file in the job's folder, each with a number, and the machine that started the
//! run asks for the ones after the last number it has (`azci metrics`).
//!
//! A record holds no command line, no environment and no path of the user's files: the numbers of the
//! process, the node and job it belongs to, and the name of the program the step starts. Every record
//! goes past the secret scan before it is written, and one that matches a secret is dropped.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, PoisonError,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use serde_json::{json, Value};

use crate::{clock::now_ms, metrics_proc::Reader, secrets};

/// What one node may send, bytes a second, for all its steps together.
pub const BUDGET_BYTES_PER_S: usize = 2048;
/// The time between two samples of a step.
pub const DEFAULT_INTERVAL_MS: u64 = 1000;
pub const LEAST_INTERVAL_MS: u64 = 250;
pub const MOST_INTERVAL_MS: u64 = 60_000;
/// The size of the ring of one job.
pub const DEFAULT_RING_BYTES: u64 = 512 * 1024;
pub const LEAST_RING_BYTES: u64 = 16 * 1024;
pub const MOST_RING_BYTES: u64 = 64 * 1024 * 1024;
/// How often the machine that started a run asks its nodes, in seconds.
pub const DEFAULT_PULL_S: u64 = 5;

/// The numbers of one sample, in the order they are written.
pub static FIELDS: [&str; 23] = [
    "t_ms",
    "wall_ms",
    "cpu_user_ms",
    "cpu_sys_ms",
    "procs",
    "threads",
    "runnable",
    "rss_kb",
    "rss_peak_kb",
    "wasm_kb",
    "minflt",
    "majflt",
    "rd_bytes",
    "wr_bytes",
    "rchar",
    "wchar",
    "open_fds",
    "inodes_used",
    "inodes_free",
    "disk_free_kb",
    "net_in",
    "net_out",
    "sampler_cpu_ms",
];

/// One sample of a step. The counters are totals since the step began; `wasm_kb` and the numbers of the
/// disk are `None` where they cannot be read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sample {
    pub t_ms: u64,
    pub wall_ms: u64,
    pub cpu_user_ms: u64,
    pub cpu_sys_ms: u64,
    pub procs: u32,
    pub threads: u32,
    pub runnable: u32,
    pub rss_kb: u64,
    pub rss_peak_kb: u64,
    /// The resident part of the mappings that hold the linear memory of the instances.
    pub wasm_kb: Option<u64>,
    pub minflt: u64,
    pub majflt: u64,
    /// The bytes that came from and went to the storage.
    pub rd_bytes: u64,
    pub wr_bytes: u64,
    /// The bytes of the read and write calls, also those served by the page cache.
    pub rchar: u64,
    pub wchar: u64,
    pub open_fds: u32,
    pub inodes_used: Option<u64>,
    pub inodes_free: Option<u64>,
    pub disk_free_kb: Option<u64>,
    /// The bytes of the whole machine, since the first sample.
    pub net_in: u64,
    pub net_out: u64,
    /// What the sampler's own process used.
    pub sampler_cpu_ms: u64,
}

impl Sample {
    pub fn to_array(&self) -> [i64; 23] {
        let number = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
        let option = |n: Option<u64>| n.map_or(-1, number);
        [
            number(self.t_ms),
            number(self.wall_ms),
            number(self.cpu_user_ms),
            number(self.cpu_sys_ms),
            i64::from(self.procs),
            i64::from(self.threads),
            i64::from(self.runnable),
            number(self.rss_kb),
            number(self.rss_peak_kb),
            option(self.wasm_kb),
            number(self.minflt),
            number(self.majflt),
            number(self.rd_bytes),
            number(self.wr_bytes),
            number(self.rchar),
            number(self.wchar),
            i64::from(self.open_fds),
            option(self.inodes_used),
            option(self.inodes_free),
            option(self.disk_free_kb),
            number(self.net_in),
            number(self.net_out),
            number(self.sampler_cpu_ms),
        ]
    }

    pub fn from_array(values: &[i64]) -> Option<Sample> {
        if values.len() != FIELDS.len() {
            return None;
        }
        let number = |i: usize| u64::try_from(values[i]).unwrap_or(0);
        let small = |i: usize| u32::try_from(values[i].max(0)).unwrap_or(u32::MAX);
        let option = |i: usize| u64::try_from(values[i]).ok();
        Some(Sample {
            t_ms: number(0),
            wall_ms: number(1),
            cpu_user_ms: number(2),
            cpu_sys_ms: number(3),
            procs: small(4),
            threads: small(5),
            runnable: small(6),
            rss_kb: number(7),
            rss_peak_kb: number(8),
            wasm_kb: option(9),
            minflt: number(10),
            majflt: number(11),
            rd_bytes: number(12),
            wr_bytes: number(13),
            rchar: number(14),
            wchar: number(15),
            open_fds: small(16),
            inodes_used: option(17),
            inodes_free: option(18),
            disk_free_kb: option(19),
            net_in: number(20),
            net_out: number(21),
            sampler_cpu_ms: number(22),
        })
    }
}

/// What happened to a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The step was handed in.
    Queued,
    /// A node took it.
    Chosen,
    ToolStart,
    ToolEnd,
    /// A compile was served by the cache (`value`: the milliseconds the lookup took).
    CacheHit,
    CacheMiss,
    /// The step waits for a job it needs.
    NeedsStart,
    NeedsEnd,
    Start,
    End,
    /// The exit code is the value.
    Exit,
    /// A workaround the step ran with: its id is the program field, the value 0 for a same one, 1 for an
    /// approximate one, 2 for one that matched and is not available yet.
    Workaround,
}

impl Kind {
    pub const ALL: [Kind; 12] = [
        Kind::Queued,
        Kind::Chosen,
        Kind::ToolStart,
        Kind::ToolEnd,
        Kind::CacheHit,
        Kind::CacheMiss,
        Kind::NeedsStart,
        Kind::NeedsEnd,
        Kind::Start,
        Kind::End,
        Kind::Exit,
        Kind::Workaround,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Queued => "queued",
            Kind::Chosen => "chosen",
            Kind::ToolStart => "tool_start",
            Kind::ToolEnd => "tool_end",
            Kind::CacheHit => "cache_hit",
            Kind::CacheMiss => "cache_miss",
            Kind::NeedsStart => "needs_start",
            Kind::NeedsEnd => "needs_end",
            Kind::Start => "start",
            Kind::End => "end",
            Kind::Exit => "exit",
            Kind::Workaround => "workaround",
        }
    }

    pub fn parse(name: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.name() == name)
    }
}

/// A moment in the life of a step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub t_ms: u64,
    pub kind: Kind,
    pub value: i64,
    /// The name of the program the step starts (`cargo`, `node`), on the start only; the id of the workaround, on
    /// a workaround event.
    pub program: String,
}

impl Event {
    pub fn new(kind: Kind, t_ms: u64) -> Event {
        Event { t_ms, kind, value: 0, program: String::new() }
    }
}

/// A line of a ring.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Record {
    Sample(Sample),
    Event(Event),
    /// The ring turned over: these numbers are gone.
    Gap { from: u64, to: u64 },
}

/// The line of record number `n`.
pub fn record_line(n: u64, record: &Record) -> String {
    match record {
        Record::Sample(sample) => json!({ "n": n, "s": sample.to_array().to_vec() }).to_string(),
        Record::Event(event) => {
            let mut line = json!({ "n": n, "e": event.kind.name(), "t": event.t_ms, "v": event.value });
            if !event.program.is_empty() {
                line["p"] = Value::from(event.program.as_str());
            }
            line.to_string()
        }
        Record::Gap { from, to } => json!({ "n": n, "gap": [from, to] }).to_string(),
    }
}

/// The number and the record of a line, `None` for a line that is none.
pub fn parse_line(line: &str) -> Option<(u64, Record)> {
    let value: Value = serde_json::from_str(line).ok()?;
    let n = value.get("n")?.as_u64()?;
    if let Some(numbers) = value.get("s").and_then(Value::as_array) {
        let numbers: Option<Vec<i64>> = numbers.iter().map(Value::as_i64).collect();
        return Some((n, Record::Sample(Sample::from_array(&numbers?)?)));
    }
    if let Some(name) = value.get("e").and_then(Value::as_str) {
        let event = Event {
            t_ms: value.get("t")?.as_u64()?,
            kind: Kind::parse(name)?,
            value: value.get("v").and_then(Value::as_i64).unwrap_or(0),
            program: value.get("p").and_then(Value::as_str).unwrap_or("").to_string(),
        };
        return Some((n, Record::Event(event)));
    }
    let gap = value.get("gap")?.as_array()?;
    Some((n, Record::Gap { from: gap.first()?.as_u64()?, to: gap.get(1)?.as_u64()? }))
}

/// The ring of one job: a file of numbered lines that keeps the newest ones when it is full.
pub struct Ring {
    path: PathBuf,
    cap: u64,
    next: u64,
    size: u64,
    hidden: Vec<String>,
    /// Records that were not written because they matched a secret.
    pub dropped: u64,
}

impl Ring {
    /// The ring at `path`; the numbering goes on after what is in the file.
    pub fn open(path: &Path, cap: u64, hidden: Vec<String>) -> Ring {
        let text = fs::read_to_string(path).unwrap_or_default();
        let next = text.lines().rev().find_map(|l| parse_line(l).map(|(n, _)| n)).map_or(1, |n| n + 1);
        Ring {
            path: path.to_path_buf(),
            cap: cap.clamp(LEAST_RING_BYTES, MOST_RING_BYTES),
            next,
            size: text.len() as u64,
            hidden,
            dropped: 0,
        }
    }

    /// The number the next record gets.
    #[cfg(test)]
    pub fn next_number(&self) -> u64 {
        self.next
    }

    /// Writes a record and returns its number. A record that holds a secret is not written.
    pub fn push(&mut self, record: &Record) -> Result<u64, String> {
        let n = self.next;
        let line = record_line(n, record);
        if !self.hidden.is_empty() && secrets::mask(line.as_bytes(), &self.hidden) != line.as_bytes() {
            self.dropped += 1;
            return Err("the record matches a secret and is dropped".to_string());
        }
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(|e| format!("{}: {e}", self.path.display()))?;
        file.write_all(format!("{line}\n").as_bytes()).map_err(|e| format!("{}: {e}", self.path.display()))?;
        self.next += 1;
        self.size += line.len() as u64 + 1;
        if self.size > self.cap {
            self.compact();
        }
        Ok(n)
    }

    /// Keeps the newer half of the lines.
    fn compact(&mut self) {
        let Ok(text) = fs::read_to_string(&self.path) else { return };
        let lines: Vec<&str> = text.lines().collect();
        let keep = &lines[lines.len() / 2..];
        let mut kept = keep.join("\n");
        kept.push('\n');
        if crate::fsio::write_whole(&self.path, &kept).is_ok() {
            self.size = kept.len() as u64;
        }
    }
}

/// What a node answers to a request for the records after a number.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    /// The lines, each as it is in the ring.
    pub lines: Vec<String>,
    /// The number the next request asks from.
    pub last: u64,
    /// There is more than was sent.
    pub more: bool,
    /// The newest number in the ring.
    pub head: u64,
}

/// The records of the ring at `path` after number `since`. Every `every`-th sample is sent and all events;
/// the counters in a sample are totals, so a sample that is left out loses no count. At most `max_bytes`
/// are sent: the rest waits for the next request. Numbers that the ring no longer has are told as a gap.
pub fn read_since(path: &Path, since: u64, every: u32, max_bytes: usize) -> Answer {
    let text = fs::read_to_string(path).unwrap_or_default();
    let mut parsed: Vec<(u64, Record, &str)> = text
        .lines()
        .filter_map(|line| parse_line(line).map(|(n, record)| (n, record, line)))
        .filter(|(n, _, _)| *n > since)
        .collect();
    parsed.sort_by_key(|(n, _, _)| *n);
    let last_sample = parsed.iter().rev().find(|(_, r, _)| matches!(r, Record::Sample(_))).map(|(n, _, _)| *n);
    let head = text.lines().filter_map(|l| parse_line(l).map(|(n, _)| n)).max().unwrap_or(0);
    let mut answer = Answer { last: since, head, ..Answer::default() };
    let mut bytes = 0usize;
    if let Some((first, _, _)) = parsed.first() {
        if *first > since + 1 {
            let gap = record_line(0, &Record::Gap { from: since + 1, to: *first - 1 });
            bytes += gap.len() + 1;
            answer.lines.push(gap);
            // told once: the next request goes on from the first number that is there
            answer.last = *first - 1;
        }
    }
    let every = u64::from(every.max(1));
    for (n, record, line) in &parsed {
        let wanted = match record {
            Record::Sample(_) => n % every == 0 || Some(*n) == last_sample,
            _ => true,
        };
        if wanted {
            if bytes + line.len() + 1 > max_bytes && !answer.lines.is_empty() {
                answer.more = true;
                return answer;
            }
            bytes += line.len() + 1;
            answer.lines.push((*line).to_string());
        }
        answer.last = *n;
    }
    answer
}

/// What AzCI prints for `azci metrics`: the lines, then one line that says where to go on.
pub fn answer_text(answer: &Answer) -> String {
    let mut text = String::new();
    for line in &answer.lines {
        text.push_str(line);
        text.push('\n');
    }
    text.push_str(&end_line(answer));
    text.push('\n');
    text
}

fn end_line(answer: &Answer) -> String {
    json!({ "end": answer.last, "more": answer.more, "head": answer.head }).to_string()
}

/// The end line of an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct End {
    pub last: u64,
    pub more: bool,
    pub head: u64,
}

pub fn parse_end(line: &str) -> Option<End> {
    let value: Value = serde_json::from_str(line).ok()?;
    Some(End {
        last: value.get("end")?.as_u64()?,
        more: value.get("more")?.as_bool()?,
        head: value.get("head").and_then(Value::as_u64).unwrap_or(0),
    })
}

/// One request: the job, the number to go on from, every how-manieth sample and the most bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ask {
    pub job: u64,
    pub since: u64,
    pub every: u32,
    pub max_bytes: usize,
}

impl Ask {
    /// `<job>:<since>:<every>:<max bytes>`
    pub fn to_text(self) -> String {
        format!("{}:{}:{}:{}", self.job, self.since, self.every, self.max_bytes)
    }

    pub fn parse(text: &str) -> Option<Ask> {
        let mut parts = text.split(':');
        let ask = Ask {
            job: parts.next()?.parse().ok()?,
            since: parts.next()?.parse().ok()?,
            every: parts.next()?.parse::<u32>().ok()?.max(1),
            max_bytes: parts.next()?.parse::<usize>().ok()?.clamp(256, 1 << 20),
        };
        parts.next().is_none().then_some(ask)
    }
}

/// The most requests of one call.
pub const MOST_ASKS: usize = 256;

/// Answers a call `azci metrics --jobs <ask>...`: each job's lines are put after its number and a tab,
/// each job's end line too.
pub fn serve(store_root: &Path, asks: &[Ask]) -> String {
    let mut text = String::new();
    for ask in asks.iter().take(MOST_ASKS) {
        let Some(code) = crate::job::code_of(ask.job) else { continue };
        let path = store_root.join("jobs").join(code.text()).join("metrics");
        let answer = read_since(&path, ask.since, ask.every, ask.max_bytes);
        for line in &answer.lines {
            text.push_str(&format!("{}\t{line}\n", ask.job));
        }
        text.push_str(&format!("{}\t{}\n", ask.job, end_line(&answer)));
    }
    text
}

/// What the owner of a machine says about the sampler.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub off: bool,
    pub interval_ms: u64,
    pub ring_bytes: u64,
    pub pull_s: u64,
}

impl Default for Config {
    fn default() -> Config {
        Config { off: false, interval_ms: DEFAULT_INTERVAL_MS, ring_bytes: DEFAULT_RING_BYTES, pull_s: DEFAULT_PULL_S }
    }
}

impl Config {
    /// Applies the `[metrics]` table of a file over what is set. A value out of range is brought into it and
    /// told on stderr; a file that is no TOML is told and left alone.
    pub fn apply(&mut self, text: &str, name: &str) {
        let table: toml::Table = match text.parse() {
            Ok(table) => table,
            Err(why) => {
                eprintln!("AzCI: {name}: {why}");
                return;
            }
        };
        let Some(metrics) = table.get("metrics").and_then(toml::Value::as_table) else { return };
        if let Some(off) = metrics.get("off").and_then(toml::Value::as_bool) {
            self.off = off;
        }
        let number = |key: &str, least: u64, most: u64, into: &mut u64| {
            let Some(value) = metrics.get(key).and_then(toml::Value::as_integer) else { return };
            let wanted = u64::try_from(value).unwrap_or(0);
            let capped = wanted.clamp(least, most);
            if capped != wanted {
                eprintln!("AzCI: {name}: [metrics] {key} = {value} is out of range, using {capped}");
            }
            *into = capped;
        };
        number("interval_ms", LEAST_INTERVAL_MS, MOST_INTERVAL_MS, &mut self.interval_ms);
        number("ring_bytes", LEAST_RING_BYTES, MOST_RING_BYTES, &mut self.ring_bytes);
        number("pull_s", 1, 3600, &mut self.pull_s);
    }

    /// The strongest first: the variable `AZCI_METRICS` (`off`, `on`), the file `.azlin/ci.toml` of the
    /// repository (`work` is a copy of it), the file `ci.toml` of the machine's AzCI folder.
    pub fn load(root: &Path, work: Option<&Path>, flag: Option<&str>) -> Config {
        let mut config = Config::default();
        match crate::mesh::settings::text_in(root) {
            Ok(None) => {}
            Ok(Some(text)) => config.apply(&text, "ci.toml"),
            Err(why) => {
                eprintln!("AzCI: {why}: nothing is measured until this file can be read");
                config.off = true;
            }
        }
        if let Some(work) = work {
            let text = if crate::step_place::link_on_the_way(work, ".azlin/ci.toml").is_none() { fs::read_to_string(work.join(".azlin/ci.toml")).ok() } else { None };
            if let Some(text) = text {
                config.apply(&text, ".azlin/ci.toml");
            }
        }
        match flag {
            Some("off" | "0" | "false") => config.off = true,
            Some("on" | "1" | "true") => config.off = false,
            _ => {}
        }
        config
    }
}

/// The name of the program a step starts: the first word of its command that is no assignment, without
/// its folder, of plain characters only. Nothing else of the command is kept.
pub fn program_name(command: &str, hidden: &[String]) -> String {
    let first = command.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).unwrap_or("");
    let word = first
        .split_whitespace()
        .find(|w| !w.contains('=') && !matches!(*w, "exec" | "env" | "time" | "sudo" | "nice"))
        .unwrap_or("");
    let name = crate::shell::program_base(word);
    let plain_word = word.chars().all(|c| c.is_ascii_alphanumeric() || "._+-/".contains(c));
    let plain = plain_word && !name.is_empty() && name.len() <= 40 && !name.starts_with('-');
    if plain && !hidden.iter().any(|h| h == name) {
        name.to_string()
    } else {
        String::new()
    }
}

/// The ring and a place to say what happens, shared by the supervisor and its sampler.
#[derive(Clone)]
pub struct Channel {
    ring: Arc<Mutex<Ring>>,
}

impl Channel {
    pub fn new(ring: Ring) -> Channel {
        Channel { ring: Arc::new(Mutex::new(ring)) }
    }

    pub fn push(&self, record: &Record) {
        let mut ring = self.ring.lock().unwrap_or_else(PoisonError::into_inner);
        if let Err(why) = ring.push(record) {
            // a record that was dropped for a secret is counted, not repeated
            if ring.dropped <= 1 {
                eprintln!("AzCI: metrics: {why}");
            }
        }
    }

    pub fn event(&self, kind: Kind, value: i64) {
        self.push(&Record::Event(Event { t_ms: now_ms(), kind, value, program: String::new() }));
    }

    pub fn event_at(&self, event: Event) {
        self.push(&Record::Event(event));
    }
}

/// The sampler of one step: a thread that reads the process once in every interval.
pub struct Sampler {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Sampler {
    pub fn start(pid: u32, work: &Path, interval: Duration, channel: Channel) -> Sampler {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let work = work.to_path_buf();
        let thread = thread::spawn(move || {
            let mut reader = Reader::new(pid, &work, now_ms());
            let slice = Duration::from_millis(50);
            loop {
                if let Some(sample) = reader.read(now_ms()) {
                    channel.push(&Record::Sample(sample));
                }
                let mut waited = Duration::ZERO;
                while waited < interval {
                    if flag.load(Ordering::SeqCst) {
                        return;
                    }
                    thread::sleep(slice);
                    waited += slice;
                }
                if flag.load(Ordering::SeqCst) {
                    return;
                }
            }
        });
        Sampler { stop, thread: Some(thread) }
    }

    /// Stops the thread and waits for it.
    pub fn finish(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
#[path = "metrics_test.rs"]
mod tests;

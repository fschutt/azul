//! What the compile cache measured, kept as rows, and what is read from the rows.
//!
//! Each compile and each hit adds one row to the file of the day, `<cache dir>/v<FORMAT>/meta/<scope>/<YYYY-MM-DD>.jsonl`.
//! A row holds the crate name and version, the key, the times that were measured on this machine (the compile in
//! milliseconds, the hit in milliseconds), sizes, the compiler line, the target, the profile as the arguments give it and
//! the class of the machine. It holds no host name, no user name and no path. The rows are what `azci cache stats`, the
//! expected compile time of `azci run ci:push --dry` and the summary line of a build are made from.
//!
//! A crate that is as quick to compile as to read from the cache is not kept, but its compile is measured and written as a
//! row all the same: it is a sample, so a plan can say what the crate costs.

use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use crate::cache::{Entry, Meta};

/// The longest row, in bytes. A longer one is cut short of its text fields.
pub const MOST_ROW_BYTES: usize = 3500;
/// A file of one day stops growing at this size.
pub const MOST_DAY_FILE_BYTES: u64 = 64 << 20;
/// Rows older than this many days are not read, and `cache gc` deletes their files.
pub const KEEP_DAYS: u64 = 90;
/// Files read at once.
const MOST_FILES: usize = 200;
/// Bytes of rows read at once.
const MOST_READ_BYTES: u64 = 256 << 20;
/// Crates listed in one answer.
pub const MOST_CRATES: usize = 5000;
/// Packages of one Cargo.lock that are read.
const MOST_PACKAGES: usize = 20_000;
/// A Cargo.lock this big is not read.
const MOST_LOCK_BYTES: u64 = 8 << 20;
/// Longest text field of a row.
const MOST_TEXT: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A compile that ran: kept as an entry, or too quick to keep.
    Compile,
    /// An entry that was used instead of a compile.
    Hit,
}

impl Event {
    fn word(self) -> &'static str {
        match self {
            Event::Compile => "compile",
            Event::Hit => "hit",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub event: Event,
    pub at_s: u64,
    pub crate_name: String,
    pub version: String,
    pub key: String,
    /// Compile rows: the compile became an entry.
    pub kept: bool,
    /// Wall clock of the compile on the machine that made the entry.
    pub compile_ms: u64,
    /// Hit rows: what the hit took here, and where the entry came from (`local`, `peer`, `pool`).
    pub hit_ms: u64,
    pub from: String,
    pub out_bytes: u64,
    pub stderr_bytes: u64,
    pub rustc: String,
    pub target: String,
    pub azci: String,
    pub meta: Meta,
}

fn short(text: &str) -> String {
    text.chars().take(MOST_TEXT).collect()
}

impl Row {
    pub fn to_json(&self) -> String {
        let mut value = json!({
            "event": self.event.word(),
            "t": self.at_s,
            "crate": short(&self.crate_name),
            "version": short(&self.version),
            "key": self.key,
            "kept": self.kept,
            "compile_ms": self.compile_ms,
            "hit_ms": self.hit_ms,
            "from": short(&self.from),
            "out_bytes": self.out_bytes,
            "stderr_bytes": self.stderr_bytes,
            "rustc": short(&self.rustc),
            "target": short(&self.target),
            "azci": short(&self.azci),
            "meta": self.meta.to_value(),
        })
        .to_string();
        if value.len() > MOST_ROW_BYTES {
            value = json!({ "event": self.event.word(), "t": self.at_s, "crate": short(&self.crate_name), "key": self.key }).to_string();
        }
        value
    }

    pub fn parse(line: &str) -> Option<Row> {
        let v: Value = serde_json::from_str(line).ok()?;
        let event = match v["event"].as_str()? {
            "compile" => Event::Compile,
            "hit" => Event::Hit,
            _ => return None,
        };
        let text = |name: &str| v[name].as_str().map(short).unwrap_or_default();
        let number = |name: &str| v[name].as_u64().unwrap_or(0);
        Some(Row {
            event,
            at_s: number("t"),
            crate_name: text("crate"),
            version: text("version"),
            key: text("key"),
            kept: v["kept"].as_bool().unwrap_or(false),
            compile_ms: number("compile_ms"),
            hit_ms: number("hit_ms"),
            from: text("from"),
            out_bytes: number("out_bytes"),
            stderr_bytes: number("stderr_bytes"),
            rustc: text("rustc"),
            target: text("target"),
            azci: text("azci"),
            meta: Meta::from_value(&v["meta"]).ok()?,
        })
    }
}

/// Days since 1970 as `(year, month, day)`.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = u32::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let month = u32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// The day of a time in seconds, `2026-12-16`, by UTC.
pub fn day_of(at_s: u64) -> String {
    let (y, m, d) = civil(i64::try_from(at_s / 86_400).unwrap_or(0));
    format!("{y:04}-{m:02}-{d:02}")
}

/// A folder name that is one word of letters, digits, dots, dashes and underscores; any other becomes `other`.
fn folder_word(scope: &str) -> &str {
    let ok = !scope.is_empty() && scope.len() <= 64 && !scope.starts_with('.') && scope.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    if ok {
        scope
    } else {
        "other"
    }
}

/// The rows of one namespace on this machine.
#[derive(Clone, Debug)]
pub struct MetaLog {
    dir: PathBuf,
}

impl MetaLog {
    /// `<cache dir>/v<FORMAT>/meta/<scope>`; no folder is made until a row is written.
    pub fn open(cache_dir: &Path, scope: &str) -> MetaLog {
        MetaLog { dir: cache_dir.join(format!("v{}", crate::cache::FORMAT)).join("meta").join(folder_word(scope)) }
    }

    fn file_of(&self, at_s: u64) -> PathBuf {
        self.dir.join(format!("{}.jsonl", day_of(at_s)))
    }

    /// Adds a row to the file of its day. One write of one line: rows of processes that run side by side do not mix.
    /// `Ok(false)` when the file of the day is at its limit.
    pub fn append(&self, row: &Row) -> Result<bool, String> {
        fs::create_dir_all(&self.dir).map_err(|e| format!("{}: {e}", self.dir.display()))?;
        let path = self.file_of(row.at_s);
        if fs::metadata(&path).is_ok_and(|m| m.len() >= MOST_DAY_FILE_BYTES) {
            return Ok(false);
        }
        let mut line = row.to_json();
        line.push('\n');
        let mut file = fs::OpenOptions::new().create(true).append(true).open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        file.write_all(line.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(true)
    }

    #[cfg(test)]
    pub fn read_file_for_test(&self, at_s: u64) -> PathBuf {
        self.file_of(at_s)
    }

    /// The files of the last [`KEEP_DAYS`] days, oldest first.
    fn files(&self, now_s: u64) -> Vec<PathBuf> {
        let oldest = day_of(now_s.saturating_sub(KEEP_DAYS * 86_400));
        let mut names: Vec<String> = fs::read_dir(&self.dir)
            .map(|d| d.flatten().filter_map(|f| f.file_name().to_str().map(str::to_string)).collect())
            .unwrap_or_default();
        names.retain(|n| n.strip_suffix(".jsonl").is_some_and(|day| day.len() == 10 && day >= oldest.as_str()));
        names.sort();
        let skip = names.len().saturating_sub(MOST_FILES);
        names.into_iter().skip(skip).map(|n| self.dir.join(n)).collect()
    }

    /// The rows of the last [`KEEP_DAYS`] days. A line that is no row is left out.
    pub fn read(&self, now_s: u64) -> Vec<Row> {
        let mut rows = Vec::new();
        let mut budget = MOST_READ_BYTES;
        for path in self.files(now_s) {
            let Ok(file) = fs::File::open(&path) else { continue };
            let mut text = String::new();
            if file.take(budget).read_to_string(&mut text).is_err() {
                continue;
            }
            budget = budget.saturating_sub(text.len() as u64);
            rows.extend(text.lines().filter_map(Row::parse));
            if budget == 0 {
                break;
            }
        }
        rows
    }

    /// The rows of the last [`KEEP_DAYS`] days, each with its line as it is kept and the day of its file.
    pub fn day_lines(&self, now_s: u64) -> Vec<(String, String, Row)> {
        let mut found = Vec::new();
        let mut budget = MOST_READ_BYTES;
        for path in self.files(now_s) {
            let day = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
            let Ok(file) = fs::File::open(&path) else { continue };
            let mut text = String::new();
            if file.take(budget).read_to_string(&mut text).is_err() {
                continue;
            }
            budget = budget.saturating_sub(text.len() as u64);
            found.extend(text.lines().filter_map(|line| Some((day.clone(), line.to_string(), Row::parse(line)?))));
            if budget == 0 {
                break;
            }
        }
        found
    }

    /// Deletes the files older than [`KEEP_DAYS`] days. Returns how many went.
    pub fn prune(&self, now_s: u64) -> usize {
        let oldest = day_of(now_s.saturating_sub(KEEP_DAYS * 86_400));
        let Ok(listing) = fs::read_dir(&self.dir) else { return 0 };
        let mut gone = 0;
        for file in listing.flatten() {
            let name = file.file_name().to_string_lossy().to_string();
            let old = name.strip_suffix(".jsonl").is_some_and(|day| day.len() == 10 && day < oldest.as_str());
            if old && fs::remove_file(file.path()).is_ok() {
                gone += 1;
            }
        }
        gone
    }
}

/// The class of a size of memory: a bucket, never the exact size.
pub fn memory_class(bytes: Option<u64>) -> String {
    let gib = bytes.map_or(0, |b| b >> 30);
    match gib {
        0 => "unknown".to_string(),
        1..=3 => "under 4 GiB".to_string(),
        4..=7 => "4-8 GiB".to_string(),
        8..=15 => "8-16 GiB".to_string(),
        16..=31 => "16-32 GiB".to_string(),
        32..=63 => "32-64 GiB".to_string(),
        _ => "64 GiB and more".to_string(),
    }
}

/// The class of the CPU of this machine: the best baseline the tool store knows that it runs, else its architecture.
pub fn cpu_class() -> String {
    let arch = std::env::consts::ARCH;
    match crate::artifact::Machine::here() {
        Some(machine) => machine.baselines.first().map_or_else(|| format!("{arch}-below-baseline"), |b| (*b).to_string()),
        None => arch.to_string(),
    }
}

/// What this machine is, as an entry says it: cores, memory bucket, CPU class.
pub fn machine() -> (u32, String, String) {
    let cores = std::thread::available_parallelism().map_or(1, |n| u32::try_from(n.get()).unwrap_or(u32::MAX));
    (cores, memory_class(crate::system::memory_bytes()), cpu_class())
}

/// The profile and the explicit CPU and edition of a call, from its flags (`-C opt-level=3`, `--edition 2021`, ...).
pub fn profile_of(flags: &[(String, String)]) -> (String, String, String) {
    let mut found: BTreeMap<&str, String> = BTreeMap::new();
    let (mut target_cpu, mut edition) = (String::new(), String::new());
    for (flag, value) in flags {
        match flag.as_str() {
            "-C" | "--codegen" => {
                if let Some((name, v)) = value.split_once('=') {
                    match name {
                        "opt-level" | "debug-assertions" | "lto" | "panic" => {
                            found.insert(name, short(v));
                        }
                        "target-cpu" => target_cpu = short(v),
                        _ => {}
                    }
                }
            }
            "--edition" => edition = short(value),
            _ => {}
        }
    }
    let part = |name: &str| format!("{name}={}", found.get(name).map_or("-", String::as_str));
    let profile = ["opt-level", "debug-assertions", "lto", "panic"].iter().map(|n| part(n)).collect::<Vec<_>>().join(",");
    (profile, target_cpu, edition)
}

/// Whether a source path is in the registry folder of crates.io under `cargo_home`: `registry/src/index.crates.io-<hash>/` (the
/// sparse index) or the folder of the git index of crates.io.
pub fn registry_source(source: &Path, cargo_home: &Path) -> bool {
    let Ok(rest) = source.strip_prefix(cargo_home.join("registry").join("src")) else { return false };
    let Some(index) = rest.components().next().and_then(|c| c.as_os_str().to_str()) else { return false };
    index.starts_with("index.crates.io-") || index == "github.com-1ecc6299db9ec823"
}

/// What was measured of one crate, by version.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CrateStats {
    pub name: String,
    pub version: String,
    /// Compile times in milliseconds, by the CPU class of the machine that measured them.
    pub by_cpu: BTreeMap<String, Vec<u64>>,
    pub hits: u64,
    /// The compile time of the entry minus the time of the hit, summed over the hits (milliseconds).
    pub saved_ms: i128,
    /// The crate is not from crates.io: its rows stay on this machine.
    pub private: bool,
}

/// The value at percent `pct` of sorted numbers, by the nearest rank.
fn rank(sorted: &[u64], pct: usize) -> Option<u64> {
    if sorted.is_empty() {
        return None;
    }
    let index = (pct * sorted.len()).div_ceil(100).saturating_sub(1).min(sorted.len() - 1);
    Some(sorted[index])
}

impl CrateStats {
    pub fn samples(&self) -> usize {
        self.by_cpu.values().map(Vec::len).sum()
    }

    fn sorted(&self, cpu: Option<&str>) -> Vec<u64> {
        let mut all: Vec<u64> = match cpu {
            Some(class) => self.by_cpu.get(class).cloned().unwrap_or_default(),
            None => self.by_cpu.values().flatten().copied().collect(),
        };
        all.sort_unstable();
        all
    }

    /// Median compile time in milliseconds for one CPU class, or over all of them.
    pub fn median(&self, cpu: Option<&str>) -> Option<u64> {
        rank(&self.sorted(cpu), 50)
    }

    pub fn p90(&self, cpu: Option<&str>) -> Option<u64> {
        rank(&self.sorted(cpu), 90)
    }
}

fn slot_of<'a>(stats: &'a mut BTreeMap<(String, String), CrateStats>, name: &str, version: &str) -> &'a mut CrateStats {
    let slot = stats.entry((name.to_string(), version.to_string())).or_default();
    slot.name = name.to_string();
    slot.version = version.to_string();
    slot
}

/// The crates of the rows and of the entries kept here. An entry whose compile has a row is counted once.
pub fn aggregate(rows: &[Row], entries: &[Entry]) -> BTreeMap<(String, String), CrateStats> {
    let mut stats: BTreeMap<(String, String), CrateStats> = BTreeMap::new();
    let mut seen: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    for row in rows {
        let slot = slot_of(&mut stats, &row.crate_name, &row.version);
        slot.private |= !row.meta.registry;
        match row.event {
            Event::Compile => {
                slot.by_cpu.entry(row.meta.cpu.clone()).or_default().push(row.compile_ms);
                seen.insert(row.key.as_str());
            }
            Event::Hit => {
                slot.hits += 1;
                slot.saved_ms += i128::from(row.compile_ms) - i128::from(row.hit_ms);
            }
        }
    }
    for entry in entries {
        if seen.contains(entry.key.as_str()) {
            continue;
        }
        let slot = slot_of(&mut stats, &entry.crate_name, &entry.version);
        slot.private |= !entry.meta.registry;
        slot.by_cpu.entry(entry.meta.cpu.clone()).or_default().push(entry.compile_ms);
    }
    stats
}

/// The crates by their slowest median, slowest first: the order of the listing.
fn by_cost(stats: &BTreeMap<(String, String), CrateStats>) -> Vec<&CrateStats> {
    let mut list: Vec<&CrateStats> = stats.values().collect();
    list.sort_by(|a, b| b.median(None).cmp(&a.median(None)).then_with(|| a.name.cmp(&b.name)).then_with(|| a.version.cmp(&b.version)));
    list
}

/// One line for each of the `limit` slowest crates: samples, median and p90 for each CPU class, hits, seconds saved.
pub fn crate_lines(stats: &BTreeMap<(String, String), CrateStats>, limit: usize) -> Vec<String> {
    by_cost(stats)
        .into_iter()
        .take(limit)
        .map(|c| {
            let classes: Vec<String> = c
                .by_cpu
                .keys()
                .map(|cpu| {
                    let label = if cpu.is_empty() { "unknown class" } else { cpu.as_str() };
                    format!("{label} median {} p90 {}", seconds(c.median(Some(cpu)).unwrap_or(0)), seconds(c.p90(Some(cpu)).unwrap_or(0)))
                })
                .collect();
            let private = if c.private { " [kept on this machine: private crate]" } else { "" };
            format!(
                "  {} {}: {} samples ({}); {} hits, {:.1} s saved{private}",
                c.name,
                c.version,
                c.samples(),
                classes.join("; "),
                c.hits,
                c.saved_ms as f64 / 1000.0
            )
        })
        .collect()
}

/// The same as JSON, for `azci cache stats --json`.
pub fn crates_json(stats: &BTreeMap<(String, String), CrateStats>) -> Value {
    let list: Vec<Value> = by_cost(stats)
        .into_iter()
        .take(MOST_CRATES)
        .map(|c| {
            let classes: serde_json::Map<String, Value> = c
                .by_cpu
                .keys()
                .map(|cpu| (cpu.clone(), json!({ "samples": c.by_cpu[cpu].len(), "median_ms": c.median(Some(cpu)), "p90_ms": c.p90(Some(cpu)) })))
                .collect();
            json!({
                "crate": c.name, "version": c.version, "samples": c.samples(), "by_cpu": classes,
                "hits": c.hits, "saved_ms": i64::try_from(c.saved_ms).unwrap_or(i64::MAX), "private": c.private,
            })
        })
        .collect();
    Value::Array(list)
}

/// What a build is expected to compile, from the rows, for the packages of a Cargo.lock.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Expected {
    pub packages: usize,
    /// Packages with at least one sample, and the samples they have.
    pub measured: usize,
    pub samples: usize,
    pub unknown: usize,
    /// The sum of the medians: for the CPU class asked for where it has samples, else over every class.
    pub total_ms: u64,
    /// The slowest few: name, version, median in milliseconds, samples.
    pub slowest: Vec<(String, String, u64, usize)>,
}

/// The packages of a Cargo.lock: name and version of each.
pub fn lock_packages(text: &str) -> Result<Vec<(String, String)>, String> {
    let table: toml::Table = text.parse().map_err(|e| format!("Cargo.lock is not TOML: {e}"))?;
    let packages = table.get("package").and_then(|p| p.as_array()).ok_or("Cargo.lock lists no packages")?;
    Ok(packages
        .iter()
        .take(MOST_PACKAGES)
        .filter_map(|p| Some((p.get("name")?.as_str()?.to_string(), p.get("version")?.as_str()?.to_string())))
        .collect())
}

/// The file `Cargo.lock` at `root`, read up to its limit.
pub fn read_lock(root: &Path) -> Option<String> {
    let path = root.join("Cargo.lock");
    if fs::metadata(&path).ok()?.len() > MOST_LOCK_BYTES {
        return None;
    }
    fs::read_to_string(path).ok()
}

pub fn expected_compile(packages: &[(String, String)], stats: &BTreeMap<(String, String), CrateStats>, cpu: &str) -> Expected {
    let mut out = Expected { packages: packages.len(), ..Expected::default() };
    for (name, version) in packages {
        let Some(found) = stats.get(&(name.clone(), version.clone())) else {
            out.unknown += 1;
            continue;
        };
        let (median, count) = match found.median(Some(cpu)) {
            Some(m) => (m, found.by_cpu.get(cpu).map_or(0, Vec::len)),
            None => match found.median(None) {
                Some(m) => (m, found.samples()),
                None => {
                    out.unknown += 1;
                    continue;
                }
            },
        };
        out.measured += 1;
        out.samples += count;
        out.total_ms = out.total_ms.saturating_add(median);
        out.slowest.push((name.clone(), version.clone(), median, count));
    }
    out.slowest.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    out.slowest.truncate(3);
    out
}

impl Expected {
    /// The same as JSON, for `azci run ci:push --dry --json`. `source` says what the numbers are.
    pub fn to_json(&self, cpu: &str) -> Value {
        let slowest: Vec<Value> =
            self.slowest.iter().map(|(n, v, ms, c)| json!({ "crate": n, "version": v, "median_ms": ms, "samples": c })).collect();
        json!({
            "source": if self.measured == 0 { "no sample yet" } else { "measured" },
            "cpu_class": cpu, "packages": self.packages, "measured_crates": self.measured, "samples": self.samples,
            "crates_without_sample": self.unknown, "total_ms": self.total_ms, "slowest": slowest,
        })
    }
}

fn seconds(ms: u64) -> String {
    format!("{:.1} s", ms as f64 / 1000.0)
}

/// The words of a plan: the expected compile time of the packages of a Cargo.lock, from measured compiles.
pub fn expected_text(e: &Expected, cpu: &str) -> String {
    if e.measured == 0 {
        return format!("expected compile time of {} crates: no sample yet", e.packages);
    }
    let mut text = format!(
        "expected compile time of {} crates: {} (measured, {} samples for {} crates on {cpu} or the nearest class); {} crates have no sample yet",
        e.packages,
        seconds(e.total_ms),
        e.samples,
        e.measured,
        e.unknown
    );
    if !e.slowest.is_empty() {
        let parts: Vec<String> = e.slowest.iter().map(|(n, v, ms, c)| format!("{n} {v} {} ({c} samples)", seconds(*ms))).collect();
        text.push_str(&format!("; slowest: {}", parts.join(", ")));
    }
    text
}

/// What happened in a build, from the rows since `since_s`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub hits: u64,
    pub from_pool: u64,
    pub from_peers: u64,
    pub compiled: u64,
    pub kept: u64,
    /// Compiles that ran because the entry of the shared cache took longer to fetch than it took to compile.
    pub slow_fetches: u64,
    pub saved_ms: i128,
}

pub fn summarize(rows: &[Row], since_s: u64) -> Summary {
    let mut s = Summary::default();
    for row in rows.iter().filter(|r| r.at_s >= since_s) {
        match row.event {
            Event::Hit => {
                s.hits += 1;
                match row.from.as_str() {
                    "pool" => s.from_pool += 1,
                    "peer" => s.from_peers += 1,
                    _ => {}
                }
                s.saved_ms += i128::from(row.compile_ms) - i128::from(row.hit_ms);
            }
            Event::Compile => {
                s.compiled += 1;
                s.kept += u64::from(row.kept);
                s.slow_fetches += u64::from(row.from == "slow");
            }
        }
    }
    s
}

/// The one line that says what the cache did in a build; `None` when it did no compile and no hit.
pub fn summary_line(s: &Summary) -> Option<String> {
    if s.hits + s.compiled == 0 {
        return None;
    }
    let saved = s.saved_ms as f64 / 1000.0;
    let slow = if s.slow_fetches == 0 {
        String::new()
    } else {
        format!(", {} skipped, slower to fetch than to compile", s.slow_fetches)
    };
    Some(format!(
        "AzCI compile cache: {} hits (of them {} from cache.azlin.io, {} from nodes of this network), {} crates compiled{slow}, {saved:.1} s saved (measured: the compile time of each entry minus the time of its hit)",
        s.hits, s.from_pool, s.from_peers, s.compiled
    ))
}

#[cfg(test)]
#[path = "cache_meta_test.rs"]
mod tests;
